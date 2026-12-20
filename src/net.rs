//! Transport-agnostic cozy multiplayer for UpaAOD (zero external crates).
//!
//! Phase 1 implements zero-config LAN UDP auto-discovery (multicast + broadcast)
//! and direct peer-to-peer UDP playdates across Denial OS, desktop Linux, and
//! Android. The wire protocol (`UPA1`) and `NetEvent` API are transport-agnostic
//! so Phase 2 can drop in an Internet room-code relay without touching game logic.
//!
//! Battery rule: sockets stay closed at 0% CPU until multiplayer is explicitly
//! enabled from the interactive app, and shut down whenever the window closes
//! (returning to AOD) or the Android activity pauses.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs, UdpSocket};
use std::sync::mpsc;

pub const MAGIC: [u8; 4] = *b"UPA1";
pub const RELAY_MAGIC: [u8; 4] = *b"RLY1";
pub const LAN_PORT: u16 = 41825;
pub const RELAY_PORT: u16 = 41826;
pub const DEFAULT_RELAY_ENDPOINT: &str = "relay.denialwm.org:41826";
pub const MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(239, 77, 85, 80);

const RLY_OP_HELLO: u8 = 1;
const RLY_OP_DATA: u8 = 2;
const RLY_OP_LEAVE: u8 = 3;
const RLY_OP_ACK: u8 = 4;
const RLY_OP_CHALLENGE: u8 = 5;
const RELAY_HDR_LEN: usize = 12;
const RELAY_COOKIE_LEN: usize = 8;
const RELAY_HELLO_COOKIE_LEN: usize = RELAY_HDR_LEN + RELAY_COOKIE_LEN;

const MAX_PEERS: usize = 32;
const PACKET_HDR_LEN: usize = 14;

const BEACON_INTERVAL_MS: u64 = 1_100;
const PEER_TIMEOUT_MS: u64 = 5_500;
const INVITE_TIMEOUT_MS: u64 = 12_000;
const SESSION_TIMEOUT_MS: u64 = 6_500;
const PING_INTERVAL_MS: u64 = 2_000;
const STATE_SYNC_INTERVAL_MS: u64 = 66; // ~15 Hz

const KIND_BEACON: u8 = 1;
const KIND_INVITE: u8 = 2;
const KIND_ACCEPT: u8 = 3;
const KIND_BYE: u8 = 4;
const KIND_STATE: u8 = 5;
const KIND_PET_FRIEND: u8 = 6;
const KIND_GIFT_TREAT: u8 = 7;
const KIND_POSTCARD: u8 = 8;
const KIND_WAVE: u8 = 9;
const KIND_PING: u8 = 10;
const KIND_PONG: u8 = 11;
const KIND_BALL_PASS: u8 = 12;
const KIND_MUSIC_JAM: u8 = 13;

const MAX_PACKET: usize = 96;
const MAX_RELAY_PACKET: usize = RELAY_HDR_LEN + MAX_PACKET;

#[derive(Clone, Copy)]
pub struct PostcardSpec {
    pub short: &'static str,
    pub toast: &'static str,
    pub diary: &'static str,
    pub emote: u8,
}

pub const POSTCARDS: [PostcardSpec; 6] = [
    PostcardSpec { short: "SO COZY!", toast: "SO COZY HERE!", diary: "SENT COZY WISH", emote: 0 },
    PostcardSpec { short: "BEST PALS^", toast: "BEST PALS FOREVER!", diary: "SAID BEST PALS!", emote: 0 },
    PostcardSpec { short: "SNACK TIME", toast: "LET'S SHARE SNACKS!", diary: "SHARED SNACK NOTE", emote: 1 },
    PostcardSpec { short: "YOU ROCK*", toast: "YOU ARE A STAR!", diary: "SENT A STAR NOTE", emote: 1 },
    PostcardSpec { short: "SWEET ZZZ", toast: "SWEET DREAMS PAL!", diary: "WISHED SWEET DREAMS", emote: 4 },
    PostcardSpec { short: "PLAY SOON!", toast: "PLAY AGAIN SOON!", diary: "WROTE PLAY SOON", emote: 0 },
];

/// Transport selection (Phase 1 = LAN UDP; Phase 2 adds Internet room-code relay).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportMode {
    Lan,
    #[allow(dead_code)]
    Relay { endpoint: String, room_code: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalProfile {
    pub species: u8,
    pub hat: u8,
    pub theme: u8,
    pub bond_level: u16,
    pub name: String,
}

/// Compact pose & expression snapshot synced at ~15 Hz during a live playdate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetSync {
    pub cx: i16,
    pub feet: i16,
    pub lift: i16,
    pub frame: u8,
    pub flip: bool,
    pub squash: i8,
    pub species: u8,
    pub hat: u8,
    pub asleep: bool,
    pub petted: bool,
    /// `0` = none, `1..=5` = `Emote` index + 1.
    pub emote: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    pub node_id: u32,
    pub addr: SocketAddr,
    pub species: u8,
    pub hat: u8,
    pub theme: u8,
    pub bond_level: u16,
    pub busy: bool,
    pub name: String,
    pub last_seen_ms: u64,
    pub via_relay: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingInvite {
    pub peer: PeerInfo,
    pub received_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisconnectReason {
    Left,
    Declined,
    Busy,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetEvent {
    InviteReceived(PeerInfo),
    Connected { peer: PeerInfo, is_host: bool },
    Disconnected { name: String, reason: DisconnectReason },
    RemoteState(PetSync),
    FriendPettedMe { from_name: String },
    GiftReceived { from_name: String, treat_idx: usize, card_idx: usize },
    PostcardReceived { from_name: String, card_idx: usize },
    WaveReceived { from_name: String, emote: u8 },
    BallPassed { from_name: String, x: i16, y: i16, vx: i16, vy: i16, rally: u16 },
    MusicJamReceived { from_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Packet {
    Beacon {
        unicast_port: u16,
        species: u8,
        hat: u8,
        theme: u8,
        bond_level: u16,
        busy: bool,
        name: String,
    },
    Invite {
        unicast_port: u16,
        species: u8,
        hat: u8,
        theme: u8,
        bond_level: u16,
        name: String,
    },
    Accept {
        unicast_port: u16,
        species: u8,
        hat: u8,
        theme: u8,
        bond_level: u16,
        name: String,
    },
    Bye {
        reason: u8,
    },
    StateSync(PetSync),
    PetFriend,
    GiftTreat {
        treat_idx: u8,
        card_idx: u8,
    },
    Postcard {
        card_idx: u8,
    },
    Wave {
        emote: u8,
    },
    Ping {
        seq: u32,
    },
    Pong {
        seq: u32,
    },
    BallPass {
        x: i16,
        y: i16,
        vx: i16,
        vy: i16,
        rally: u16,
    },
    MusicJam,
}

fn sanitize_name(name: &str) -> ([u8; 12], u8) {
    let mut out = [0u8; 12];
    let mut len = 0usize;
    for ch in name.chars() {
        if len >= 12 {
            break;
        }
        if ch.is_ascii() && !ch.is_ascii_control() {
            out[len] = ch.to_ascii_uppercase() as u8;
            len += 1;
        }
    }
    (out, len as u8)
}

fn decode_name(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len());
    for &b in bytes {
        if b.is_ascii() && !b.is_ascii_control() {
            s.push((b as char).to_ascii_uppercase());
        }
    }
    if s.is_empty() { "PAL".to_owned() } else { s }
}

impl Packet {
    pub fn encode(&self, sender_id: u32, flags: u8, buf: &mut [u8; MAX_PACKET]) -> usize {
        self.encode_with_token(sender_id, flags, 0, buf)
    }

    pub fn encode_with_token(
        &self,
        sender_id: u32,
        flags: u8,
        session_token: u32,
        buf: &mut [u8; MAX_PACKET],
    ) -> usize {
        buf[0..4].copy_from_slice(&MAGIC);
        buf[5] = flags;
        buf[6..10].copy_from_slice(&sender_id.to_be_bytes());
        buf[10..14].copy_from_slice(&session_token.to_be_bytes());
        let mut n = PACKET_HDR_LEN;
        match self {
            Packet::Beacon { unicast_port, species, hat, theme, bond_level, busy, name } => {
                buf[4] = KIND_BEACON;
                buf[n..n + 2].copy_from_slice(&unicast_port.to_be_bytes());
                n += 2;
                buf[n] = *species;
                buf[n + 1] = *hat;
                buf[n + 2] = *theme;
                buf[n + 3..n + 5].copy_from_slice(&bond_level.to_be_bytes());
                buf[n + 5] = u8::from(*busy);
                let (raw, len) = sanitize_name(name);
                buf[n + 6] = len;
                buf[n + 7..n + 7 + len as usize].copy_from_slice(&raw[..len as usize]);
                n += 7 + len as usize;
            }
            Packet::Invite { unicast_port, species, hat, theme, bond_level, name }
            | Packet::Accept { unicast_port, species, hat, theme, bond_level, name } => {
                buf[4] = if matches!(self, Packet::Invite { .. }) { KIND_INVITE } else { KIND_ACCEPT };
                buf[n..n + 2].copy_from_slice(&unicast_port.to_be_bytes());
                n += 2;
                buf[n] = *species;
                buf[n + 1] = *hat;
                buf[n + 2] = *theme;
                buf[n + 3..n + 5].copy_from_slice(&bond_level.to_be_bytes());
                let (raw, len) = sanitize_name(name);
                buf[n + 5] = len;
                buf[n + 6..n + 6 + len as usize].copy_from_slice(&raw[..len as usize]);
                n += 6 + len as usize;
            }
            Packet::Bye { reason } => {
                buf[4] = KIND_BYE;
                buf[n] = *reason;
                n += 1;
            }
            Packet::StateSync(s) => {
                buf[4] = KIND_STATE;
                buf[n..n + 2].copy_from_slice(&s.cx.to_be_bytes());
                buf[n + 2..n + 4].copy_from_slice(&s.feet.to_be_bytes());
                buf[n + 4..n + 6].copy_from_slice(&s.lift.to_be_bytes());
                buf[n + 6] = s.frame;
                buf[n + 7] = (u8::from(s.flip)) | (u8::from(s.asleep) << 1) | (u8::from(s.petted) << 2);
                buf[n + 8] = s.squash as u8;
                buf[n + 9] = s.species;
                buf[n + 10] = s.hat;
                buf[n + 11] = s.emote;
                n += 12;
            }
            Packet::PetFriend => {
                buf[4] = KIND_PET_FRIEND;
            }
            Packet::GiftTreat { treat_idx, card_idx } => {
                buf[4] = KIND_GIFT_TREAT;
                buf[n] = *treat_idx;
                buf[n + 1] = *card_idx;
                n += 2;
            }
            Packet::Postcard { card_idx } => {
                buf[4] = KIND_POSTCARD;
                buf[n] = *card_idx;
                n += 1;
            }
            Packet::Wave { emote } => {
                buf[4] = KIND_WAVE;
                buf[n] = *emote;
                n += 1;
            }
            Packet::Ping { seq } => {
                buf[4] = KIND_PING;
                buf[n..n + 4].copy_from_slice(&seq.to_be_bytes());
                n += 4;
            }
            Packet::Pong { seq } => {
                buf[4] = KIND_PONG;
                buf[n..n + 4].copy_from_slice(&seq.to_be_bytes());
                n += 4;
            }
            Packet::BallPass { x, y, vx, vy, rally } => {
                buf[4] = KIND_BALL_PASS;
                buf[n..n + 2].copy_from_slice(&x.to_be_bytes());
                buf[n + 2..n + 4].copy_from_slice(&y.to_be_bytes());
                buf[n + 4..n + 6].copy_from_slice(&vx.to_be_bytes());
                buf[n + 6..n + 8].copy_from_slice(&vy.to_be_bytes());
                buf[n + 8..n + 10].copy_from_slice(&rally.to_be_bytes());
                n += 10;
            }
            Packet::MusicJam => {
                buf[4] = KIND_MUSIC_JAM;
            }
        }
        n
    }

    pub fn decode(data: &[u8]) -> Option<(u32, u8, Packet)> {
        Self::decode_with_token(data).map(|(sid, flags, _, pkt)| (sid, flags, pkt))
    }

    pub fn decode_with_token(data: &[u8]) -> Option<(u32, u8, u32, Packet)> {
        if data.len() < PACKET_HDR_LEN || data[0..4] != MAGIC {
            return None;
        }
        let kind = data[4];
        let flags = data[5];
        let sender_id = u32::from_be_bytes([data[6], data[7], data[8], data[9]]);
        let session_token = u32::from_be_bytes([data[10], data[11], data[12], data[13]]);
        let p = &data[PACKET_HDR_LEN..];
        let pkt = match kind {
            KIND_BEACON => {
                if p.len() < 9 {
                    return None;
                }
                let unicast_port = u16::from_be_bytes([p[0], p[1]]);
                let species = p[2];
                let hat = p[3];
                let theme = p[4];
                let bond_level = u16::from_be_bytes([p[5], p[6]]);
                let busy = p[7] != 0;
                let name_len = (p[8] as usize).min(12);
                if p.len() < 9 + name_len {
                    return None;
                }
                let name = decode_name(&p[9..9 + name_len]);
                Packet::Beacon { unicast_port, species, hat, theme, bond_level, busy, name }
            }
            KIND_INVITE | KIND_ACCEPT => {
                if p.len() < 8 {
                    return None;
                }
                let unicast_port = u16::from_be_bytes([p[0], p[1]]);
                let species = p[2];
                let hat = p[3];
                let theme = p[4];
                let bond_level = u16::from_be_bytes([p[5], p[6]]);
                let name_len = (p[7] as usize).min(12);
                if p.len() < 8 + name_len {
                    return None;
                }
                let name = decode_name(&p[8..8 + name_len]);
                if kind == KIND_INVITE {
                    Packet::Invite { unicast_port, species, hat, theme, bond_level, name }
                } else {
                    Packet::Accept { unicast_port, species, hat, theme, bond_level, name }
                }
            }
            KIND_BYE => {
                if p.is_empty() {
                    return None;
                }
                Packet::Bye { reason: p[0] }
            }
            KIND_STATE => {
                if p.len() < 12 {
                    return None;
                }
                let cx = i16::from_be_bytes([p[0], p[1]]);
                let feet = i16::from_be_bytes([p[2], p[3]]);
                let lift = i16::from_be_bytes([p[4], p[5]]);
                let frame = p[6];
                let bits = p[7];
                let squash = p[8] as i8;
                let species = p[9];
                let hat = p[10];
                let emote = p[11];
                Packet::StateSync(PetSync {
                    cx,
                    feet,
                    lift,
                    frame,
                    flip: (bits & 1) != 0,
                    asleep: (bits & 2) != 0,
                    petted: (bits & 4) != 0,
                    squash,
                    species,
                    hat,
                    emote,
                })
            }
            KIND_PET_FRIEND => Packet::PetFriend,
            KIND_GIFT_TREAT => {
                if p.len() < 2 {
                    return None;
                }
                Packet::GiftTreat { treat_idx: p[0], card_idx: p[1] }
            }
            KIND_POSTCARD => {
                if p.is_empty() {
                    return None;
                }
                Packet::Postcard { card_idx: p[0] }
            }
            KIND_WAVE => {
                if p.is_empty() {
                    return None;
                }
                Packet::Wave { emote: p[0] }
            }
            KIND_PING => {
                if p.len() < 4 {
                    return None;
                }
                Packet::Ping { seq: u32::from_be_bytes([p[0], p[1], p[2], p[3]]) }
            }
            KIND_PONG => {
                if p.len() < 4 {
                    return None;
                }
                Packet::Pong { seq: u32::from_be_bytes([p[0], p[1], p[2], p[3]]) }
            }
            KIND_BALL_PASS => {
                if p.len() < 10 {
                    return None;
                }
                Packet::BallPass {
                    x: i16::from_be_bytes([p[0], p[1]]),
                    y: i16::from_be_bytes([p[2], p[3]]),
                    vx: i16::from_be_bytes([p[4], p[5]]),
                    vy: i16::from_be_bytes([p[6], p[7]]),
                    rally: u16::from_be_bytes([p[8], p[9]]),
                }
            }
            KIND_MUSIC_JAM => Packet::MusicJam,
            _ => return None,
        };
        Some((sender_id, flags, session_token, pkt))
    }
}

/// Fill `out` with random bytes from OS entropy (`/dev/urandom`), falling back
/// to a SplitMix64 stream seeded from wall-clock time, PID, an atomic counter,
/// and caller salt on platforms where `/dev/urandom` is unavailable.
fn fill_random_bytes(out: &mut [u8], fallback_salt: u64) {
    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom")
            && f.read_exact(out).is_ok()
        {
            return;
        }
    }
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_nanos() as u64) ^ ((d.as_nanos() >> 64) as u64))
        .unwrap_or(0);
    let pid = std::process::id() as u64;
    let seq = COUNTER.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
    let mut state = nanos ^ pid.rotate_left(21) ^ seq ^ fallback_salt.rotate_left(7);
    let mut i = 0;
    while i < out.len() {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        let bytes = z.to_le_bytes();
        let take = (out.len() - i).min(8);
        out[i..i + take].copy_from_slice(&bytes[..take]);
        i += take;
    }
}

fn random_nonzero_u32(salt: u64) -> u32 {
    let mut bytes = [0u8; 4];
    fill_random_bytes(&mut bytes, salt);
    let v = u32::from_be_bytes(bytes);
    if v == 0 { 0x5550_4131 } else { v }
}

/// Bind a UDP socket on `0.0.0.0:port` with `SO_REUSEADDR` (+ `SO_REUSEPORT`)
/// so multiple UpaAOD instances on the same LAN or even the same workstation
/// can all receive multicast & broadcast discovery beacons.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn bind_reusable_udp(port: u16) -> io::Result<UdpSocket> {
    use std::os::fd::FromRawFd;

    const AF_INET: i32 = 2;
    const SOCK_DGRAM: i32 = 2;
    const SOCK_CLOEXEC: i32 = 0x80000;
    const SOL_SOCKET: i32 = 1;
    const SO_REUSEADDR: i32 = 2;
    const SO_REUSEPORT: i32 = 15;

    #[repr(C)]
    struct SockAddrIn {
        sin_family: u16,
        sin_port: u16,
        sin_addr: u32,
        sin_zero: [u8; 8],
    }

    unsafe extern "C" {
        fn socket(domain: i32, ty: i32, proto: i32) -> i32;
        fn setsockopt(fd: i32, level: i32, optname: i32, optval: *const core::ffi::c_void, optlen: u32) -> i32;
        fn bind(fd: i32, addr: *const SockAddrIn, addrlen: u32) -> i32;
        fn close(fd: i32) -> i32;
    }

    unsafe {
        let fd = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let one: i32 = 1;
        let _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, (&raw const one).cast(), 4);
        let _ = setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, (&raw const one).cast(), 4);

        let addr = SockAddrIn {
            sin_family: AF_INET as u16,
            sin_port: port.to_be(),
            sin_addr: 0,
            sin_zero: [0; 8],
        };
        if bind(fd, &raw const addr, core::mem::size_of::<SockAddrIn>() as u32) != 0 {
            let err = io::Error::last_os_error();
            close(fd);
            return Err(err);
        }
        Ok(UdpSocket::from_raw_fd(fd))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn bind_reusable_udp(port: u16) -> io::Result<UdpSocket> {
    UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn set_multicast_if_loopback(sock: &UdpSocket) {
    use std::os::fd::AsRawFd;
    const IPPROTO_IP: i32 = 0;
    const IP_MULTICAST_IF: i32 = 32;
    unsafe extern "C" {
        fn setsockopt(fd: i32, level: i32, optname: i32, optval: *const core::ffi::c_void, optlen: u32) -> i32;
    }
    let lo = Ipv4Addr::LOCALHOST.octets();
    unsafe {
        let _ = setsockopt(sock.as_raw_fd(), IPPROTO_IP, IP_MULTICAST_IF, lo.as_ptr().cast(), 4);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn set_multicast_if_loopback(_sock: &UdpSocket) {}

#[derive(Clone, Debug)]
struct OutgoingInvite {
    node_id: u32,
    addr: SocketAddr,
    name: String,
    sent_ms: u64,
    token: u32,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub peer: PeerInfo,
    pub is_host: bool,
    pub last_rx_ms: u64,
    pub last_ping_ms: u64,
    pub ping_seq: u32,
    pub ping_sent_ms: u64,
    pub rtt_ms: Option<u16>,
    token: u32,
}

impl Session {
    fn matches_sender(&self, sid: u32, token: u32, src: SocketAddr, via_relay: bool) -> bool {
        if self.peer.node_id != sid || self.token == 0 || self.token != token {
            return false;
        }
        if self.peer.via_relay {
            via_relay
        } else {
            !via_relay && src.ip() == self.peer.addr.ip()
        }
    }
}

pub struct NetManager {
    node_id: u32,
    room_code: String,
    active_code: String,
    mode: TransportMode,
    active: bool,
    unicast: Option<UdpSocket>,
    discovery: Option<UdpSocket>,
    loopback_tx: Option<UdpSocket>,
    relay_addr: Option<SocketAddr>,
    relay_resolve_rx: Option<mpsc::Receiver<Result<SocketAddr, String>>>,
    relay_code_bytes: [u8; 6],
    relay_cookie: Option<[u8; RELAY_COOKIE_LEN]>,
    relay_acked: bool,
    auto_invite_relay: bool,
    unicast_port: u16,
    peers: Vec<PeerInfo>,
    incoming_invite: Option<PendingInvite>,
    incoming_invite_token: u32,
    outgoing_invite: Option<OutgoingInvite>,
    session: Option<Session>,
    last_beacon_ms: u64,
    last_sync_ms: u64,
    last_error: Option<String>,
}

const CODE_CHARS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub fn sanitize_room_code(raw: &str) -> String {
    let mut out = String::with_capacity(6);
    for ch in raw.chars() {
        let up = ch.to_ascii_uppercase();
        if up.is_ascii_alphanumeric() {
            out.push(up);
            if out.len() >= 6 {
                break;
            }
        }
    }
    out
}

fn code_to_bytes(code: &str) -> [u8; 6] {
    let mut out = *b"000000";
    for (i, b) in code.bytes().take(6).enumerate() {
        out[i] = b.to_ascii_uppercase();
    }
    out
}

fn make_random_room_code(bytes: &[u8; 6]) -> String {
    let mut out = String::with_capacity(6);
    for &b in bytes {
        out.push(CODE_CHARS[(b as usize) & 31] as char);
    }
    out
}

fn validate_endpoint_format(ep: &str) -> bool {
    let Some((host, port_str)) = ep.rsplit_once(':') else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty()
        || host.len() > 255
        || host.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return false;
    }
    matches!(port_str.parse::<u16>(), Ok(p) if p != 0)
}

impl NetManager {
    pub fn new(seed: u32) -> Self {
        let mut rnd = [0u8; 16];
        fill_random_bytes(&mut rnd, seed as u64);
        let mut id = u32::from_be_bytes([rnd[0], rnd[1], rnd[2], rnd[3]]);
        if id == 0 {
            id = 0x5550_4131;
        }
        let code_rnd = [rnd[4], rnd[5], rnd[6], rnd[7], rnd[8], rnd[9]];
        let code = make_random_room_code(&code_rnd);
        let code_bytes = code_to_bytes(&code);
        NetManager {
            node_id: id,
            room_code: code.clone(),
            active_code: code,
            mode: TransportMode::Lan,
            active: false,
            unicast: None,
            discovery: None,
            loopback_tx: None,
            relay_addr: None,
            relay_resolve_rx: None,
            relay_code_bytes: code_bytes,
            relay_cookie: None,
            relay_acked: false,
            auto_invite_relay: false,
            unicast_port: 0,
            peers: Vec::new(),
            incoming_invite: None,
            incoming_invite_token: 0,
            outgoing_invite: None,
            session: None,
            last_beacon_ms: 0,
            last_sync_ms: 0,
            last_error: None,
        }
    }

    pub fn node_id(&self) -> u32 {
        self.node_id
    }

    /// Short 6-char room code (either our own host code or the joined relay room code).
    pub fn room_code(&self) -> &str {
        if self.is_relay() {
            &self.active_code
        } else {
            &self.room_code
        }
    }

    pub fn own_room_code(&self) -> &str {
        &self.room_code
    }

    pub fn mode(&self) -> &TransportMode {
        &self.mode
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_relay(&self) -> bool {
        self.active && matches!(self.mode, TransportMode::Relay { .. })
    }

    pub fn relay_status(&self) -> Option<&'static str> {
        if !self.is_relay() {
            return None;
        }
        if self.relay_resolve_rx.is_some() && self.relay_addr.is_none() {
            Some("RESOLVING...")
        } else if self.session.is_some() {
            Some("RELAY LIVE")
        } else if self.relay_acked {
            if self.auto_invite_relay { Some("JOINING ROOM") } else { Some("RELAY READY") }
        } else {
            Some("CONNECTING...")
        }
    }

    pub fn peers(&self) -> &[PeerInfo] {
        &self.peers
    }

    pub fn incoming_invite(&self) -> Option<&PendingInvite> {
        self.incoming_invite.as_ref()
    }

    pub fn outgoing_invite_name(&self) -> Option<&str> {
        self.outgoing_invite.as_ref().map(|inv| inv.name.as_str())
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Start non-blocking LAN UDP discovery and peer-to-peer sockets.
    pub fn start_lan(&mut self) -> Result<(), String> {
        if self.active && matches!(self.mode, TransportMode::Lan) && self.unicast.is_some() {
            return Ok(());
        }
        self.stop();
        self.mode = TransportMode::Lan;
        self.last_error = None;

        let uni = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0))
            .map_err(|e| format!("UDP BIND FAILED: {e}"))?;
        let _ = uni.set_nonblocking(true);
        let _ = uni.set_broadcast(true);
        let _ = uni.set_multicast_loop_v4(true);
        let _ = uni.set_multicast_ttl_v4(1);
        let port = uni.local_addr().map(|a| a.port()).unwrap_or(0);

        let disc = match bind_reusable_udp(LAN_PORT) {
            Ok(sock) => {
                let _ = sock.set_nonblocking(true);
                let _ = sock.set_broadcast(true);
                let _ = sock.set_multicast_loop_v4(true);
                let _ = sock.join_multicast_v4(&MULTICAST_ADDR, &Ipv4Addr::UNSPECIFIED);
                let _ = sock.join_multicast_v4(&MULTICAST_ADDR, &Ipv4Addr::LOCALHOST);
                Some(sock)
            }
            Err(e) => {
                self.last_error = Some(format!("SCAN PORT BUSY ({e})"));
                None
            }
        };

        let loopback_tx = UdpSocket::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).ok().inspect(|s| {
            let _ = s.set_nonblocking(true);
            let _ = s.set_multicast_loop_v4(true);
            let _ = s.set_multicast_ttl_v4(1);
            set_multicast_if_loopback(s);
        });

        self.unicast = Some(uni);
        self.discovery = disc;
        self.loopback_tx = loopback_tx;
        self.relay_addr = None;
        self.relay_resolve_rx = None;
        self.relay_cookie = None;
        self.relay_acked = false;
        self.auto_invite_relay = false;
        self.unicast_port = port;
        self.active = true;
        self.last_beacon_ms = 0;
        Ok(())
    }

    fn bind_relay_socket(&mut self, addr: SocketAddr) -> Result<(), String> {
        let bind_addr = if addr.is_ipv4() {
            SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))
        } else {
            SocketAddr::from(([0u16; 8], 0))
        };
        let sock = UdpSocket::bind(bind_addr).map_err(|e| format!("UDP BIND FAILED: {e}"))?;
        let _ = sock.set_nonblocking(true);
        let port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
        self.relay_addr = Some(addr);
        self.relay_cookie = None;
        self.relay_acked = false;
        self.unicast = Some(sock);
        self.unicast_port = port;
        Ok(())
    }

    /// Start non-blocking Internet room-code relay mode over a single UDP socket.
    /// IP literals bind immediately; hostnames resolve on a background thread so
    /// the UI thread never blocks on DNS.
    pub fn start_relay(&mut self, endpoint: &str, room_code: &str, auto_invite: bool) -> Result<(), String> {
        let code = sanitize_room_code(room_code);
        if code.len() < 4 {
            let err = "ENTER 4-6 CHAR CODE".to_owned();
            self.last_error = Some(err.clone());
            return Err(err);
        }
        let ep = if endpoint.trim().is_empty() {
            std::env::var("UPAAOD_RELAY").unwrap_or_else(|_| DEFAULT_RELAY_ENDPOINT.to_owned())
        } else {
            endpoint.trim().to_owned()
        };

        if let Ok(addr) = ep.parse::<SocketAddr>() {
            self.stop();
            if let Err(err) = self.bind_relay_socket(addr) {
                self.last_error = Some(err.clone());
                return Err(err);
            }
            self.mode = TransportMode::Relay { endpoint: ep, room_code: code.clone() };
            self.active_code = code.clone();
            self.relay_code_bytes = code_to_bytes(&code);
            self.relay_resolve_rx = None;
            self.auto_invite_relay = auto_invite;
            self.discovery = None;
            self.loopback_tx = None;
            self.active = true;
            self.last_beacon_ms = 0;
            self.last_error = None;
            self.send_relay_hello();
            return Ok(());
        }

        if !validate_endpoint_format(&ep) {
            let msg = "RELAY HOST UNREACHABLE".to_owned();
            self.last_error = Some(msg.clone());
            return Err(msg);
        }

        self.stop();
        let (tx, rx) = mpsc::channel();
        let ep_bg = ep.clone();
        if std::thread::Builder::new()
            .name("upaaod-dns".into())
            .spawn(move || {
                let res = match ep_bg.to_socket_addrs() {
                    Ok(addrs) => {
                        let mut first = None;
                        let mut ipv4 = None;
                        for a in addrs {
                            if first.is_none() {
                                first = Some(a);
                            }
                            if a.is_ipv4() {
                                ipv4 = Some(a);
                                break;
                            }
                        }
                        ipv4.or(first).ok_or_else(|| "RELAY HOST UNREACHABLE".to_owned())
                    }
                    Err(_) => Err("RELAY HOST UNREACHABLE".to_owned()),
                };
                let _ = tx.send(res);
            })
            .is_err()
        {
            let msg = "DNS THREAD FAILED".to_owned();
            self.last_error = Some(msg.clone());
            return Err(msg);
        }

        self.mode = TransportMode::Relay { endpoint: ep, room_code: code.clone() };
        self.active_code = code.clone();
        self.relay_code_bytes = code_to_bytes(&code);
        self.relay_addr = None;
        self.relay_resolve_rx = Some(rx);
        self.relay_cookie = None;
        self.relay_acked = false;
        self.auto_invite_relay = auto_invite;
        self.unicast = None;
        self.discovery = None;
        self.loopback_tx = None;
        self.unicast_port = 0;
        self.active = true;
        self.last_beacon_ms = 0;
        self.last_error = None;
        Ok(())
    }

    /// Cleanly disconnect any active session and drop all sockets (0% CPU for AOD).
    pub fn stop(&mut self) {
        if let Some(sess) = self.session.take() {
            self.send_to(sess.peer.addr, sess.token, &Packet::Bye { reason: 0 });
        }
        if self.relay_addr.is_some() {
            self.send_relay_ctrl(RLY_OP_LEAVE);
        }
        self.active = false;
        self.unicast = None;
        self.discovery = None;
        self.loopback_tx = None;
        self.relay_addr = None;
        self.relay_resolve_rx = None;
        self.relay_cookie = None;
        self.relay_acked = false;
        self.auto_invite_relay = false;
        self.unicast_port = 0;
        self.peers.clear();
        self.incoming_invite = None;
        self.incoming_invite_token = 0;
        self.outgoing_invite = None;
    }

    pub fn invite_peer(&mut self, node_id: u32, now_ms: u64, profile: &LocalProfile) -> Option<String> {
        if !self.active || self.session.is_some() {
            return None;
        }
        let peer = self.peers.iter().find(|p| p.node_id == node_id)?.clone();
        let token = random_nonzero_u32(now_ms ^ (node_id as u64));
        let pkt = Packet::Invite {
            unicast_port: self.unicast_port,
            species: profile.species,
            hat: profile.hat,
            theme: profile.theme,
            bond_level: profile.bond_level,
            name: profile.name.clone(),
        };
        self.send_to(peer.addr, token, &pkt);
        self.outgoing_invite = Some(OutgoingInvite {
            node_id: peer.node_id,
            addr: peer.addr,
            name: peer.name.clone(),
            sent_ms: now_ms,
            token,
        });
        Some(peer.name)
    }

    pub fn accept_invite(&mut self, now_ms: u64, profile: &LocalProfile) -> Option<PeerInfo> {
        let inv = self.incoming_invite.take()?;
        let token = self.incoming_invite_token;
        self.incoming_invite_token = 0;
        let pkt = Packet::Accept {
            unicast_port: self.unicast_port,
            species: profile.species,
            hat: profile.hat,
            theme: profile.theme,
            bond_level: profile.bond_level,
            name: profile.name.clone(),
        };
        self.send_to(inv.peer.addr, token, &pkt);
        let peer = inv.peer;
        self.outgoing_invite = None;
        self.session = Some(Session {
            peer: peer.clone(),
            is_host: false,
            last_rx_ms: now_ms,
            last_ping_ms: now_ms,
            ping_seq: 0,
            ping_sent_ms: now_ms,
            rtt_ms: None,
            token,
        });
        Some(peer)
    }

    pub fn decline_invite(&mut self) -> Option<String> {
        let inv = self.incoming_invite.take()?;
        let token = self.incoming_invite_token;
        self.incoming_invite_token = 0;
        self.send_to(inv.peer.addr, token, &Packet::Bye { reason: 2 });
        Some(inv.peer.name)
    }

    pub fn leave_session(&mut self) -> Option<String> {
        let sess = self.session.take()?;
        self.send_to(sess.peer.addr, sess.token, &Packet::Bye { reason: 0 });
        Some(sess.peer.name)
    }

    pub fn send_state_if_due(&mut self, now_ms: u64, sync: PetSync) {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return };
        if self.last_sync_ms != 0 && now_ms.saturating_sub(self.last_sync_ms) < STATE_SYNC_INTERVAL_MS {
            return;
        }
        self.last_sync_ms = now_ms;
        self.send_to(addr, token, &Packet::StateSync(sync));
    }

    pub fn send_pet_friend(&self) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::PetFriend);
        true
    }

    pub fn send_gift_treat(&self, treat_idx: u8, card_idx: u8) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::GiftTreat { treat_idx, card_idx });
        true
    }

    pub fn send_postcard(&self, card_idx: u8) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::Postcard { card_idx });
        true
    }

    pub fn send_wave(&self, emote: u8) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::Wave { emote });
        true
    }

    pub fn send_ball_pass(&self, x: i16, y: i16, vx: i16, vy: i16, rally: u16) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::BallPass { x, y, vx, vy, rally });
        true
    }

    pub fn send_music_jam(&self) -> bool {
        let Some((addr, token)) = self.session.as_ref().map(|s| (s.peer.addr, s.token)) else { return false };
        self.send_to(addr, token, &Packet::MusicJam);
        true
    }

    fn send_relay_ctrl(&self, op: u8) {
        let (Some(sock), Some(raddr)) = (self.unicast.as_ref(), self.relay_addr) else { return };
        let mut hdr = [0u8; RELAY_HDR_LEN];
        hdr[0..4].copy_from_slice(&RELAY_MAGIC);
        hdr[4] = op;
        hdr[5] = 0;
        hdr[6..12].copy_from_slice(&self.relay_code_bytes);
        let _ = sock.send_to(&hdr, raddr);
    }

    fn send_relay_hello(&self) {
        let (Some(sock), Some(raddr)) = (self.unicast.as_ref(), self.relay_addr) else { return };
        if let Some(cookie) = self.relay_cookie {
            let mut pkt = [0u8; RELAY_HELLO_COOKIE_LEN];
            pkt[0..4].copy_from_slice(&RELAY_MAGIC);
            pkt[4] = RLY_OP_HELLO;
            pkt[5] = 0;
            pkt[6..12].copy_from_slice(&self.relay_code_bytes);
            pkt[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN].copy_from_slice(&cookie);
            let _ = sock.send_to(&pkt, raddr);
        } else {
            self.send_relay_ctrl(RLY_OP_HELLO);
        }
    }

    fn send_to(&self, addr: SocketAddr, token: u32, pkt: &Packet) {
        let Some(sock) = self.unicast.as_ref() else { return };
        if let Some(raddr) = self.relay_addr {
            let mut inner = [0u8; MAX_PACKET];
            let len = pkt.encode_with_token(self.node_id, 1, token, &mut inner);
            let mut framed = [0u8; MAX_RELAY_PACKET];
            framed[0..4].copy_from_slice(&RELAY_MAGIC);
            framed[4] = RLY_OP_DATA;
            framed[5] = 0;
            framed[6..12].copy_from_slice(&self.relay_code_bytes);
            framed[RELAY_HDR_LEN..RELAY_HDR_LEN + len].copy_from_slice(&inner[..len]);
            let _ = sock.send_to(&framed[..RELAY_HDR_LEN + len], raddr);
            return;
        }
        let mut buf = [0u8; MAX_PACKET];
        let len = pkt.encode_with_token(self.node_id, 0, token, &mut buf);
        let _ = sock.send_to(&buf[..len], addr);
    }

    fn build_beacon(&self, profile: &LocalProfile) -> Packet {
        Packet::Beacon {
            unicast_port: self.unicast_port,
            species: profile.species,
            hat: profile.hat,
            theme: profile.theme,
            bond_level: profile.bond_level,
            busy: self.session.is_some(),
            name: profile.name.clone(),
        }
    }

    fn send_beacon(&self, profile: &LocalProfile) {
        let Some(sock) = self.unicast.as_ref() else { return };
        let pkt = self.build_beacon(profile);
        if let Some(raddr) = self.relay_addr {
            self.send_relay_hello();
            if self.relay_acked {
                self.send_to(raddr, 0, &pkt);
            }
            return;
        }
        let mut buf = [0u8; MAX_PACKET];
        let len = pkt.encode_with_token(self.node_id, 0, 0, &mut buf);
        let _ = sock.send_to(&buf[..len], SocketAddrV4::new(MULTICAST_ADDR, LAN_PORT));
        let _ = sock.send_to(&buf[..len], SocketAddrV4::new(Ipv4Addr::BROADCAST, LAN_PORT));
        if let Some(lo) = self.loopback_tx.as_ref() {
            let _ = lo.send_to(&buf[..len], SocketAddrV4::new(MULTICAST_ADDR, LAN_PORT));
        }
    }

    /// Non-blocking poll of LAN sockets, beacons, keepalives, and timeouts.
    pub fn poll(&mut self, now_ms: u64, profile: &LocalProfile) -> Vec<NetEvent> {
        let mut events = Vec::new();
        if !self.active {
            return events;
        }

        // 0. Drain pending async relay DNS resolution (if any)
        if let Some(rx) = self.relay_resolve_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(addr)) => {
                    self.relay_resolve_rx = None;
                    match self.bind_relay_socket(addr) {
                        Ok(()) => {
                            self.last_beacon_ms = now_ms;
                            self.send_relay_hello();
                        }
                        Err(msg) => {
                            self.last_error = Some(msg);
                            self.stop();
                            return events;
                        }
                    }
                }
                Ok(Err(msg)) => {
                    self.relay_resolve_rx = None;
                    self.last_error = Some(msg);
                    self.stop();
                    return events;
                }
                Err(mpsc::TryRecvError::Empty) => return events,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.relay_resolve_rx = None;
                    self.last_error = Some("RELAY HOST UNREACHABLE".to_owned());
                    self.stop();
                    return events;
                }
            }
        }

        // 1. Periodic discovery beacon / relay keepalive
        if self.last_beacon_ms == 0 || now_ms.saturating_sub(self.last_beacon_ms) >= BEACON_INTERVAL_MS {
            self.last_beacon_ms = now_ms;
            self.send_beacon(profile);
        }

        // 2. Drain incoming datagrams from both discovery and unicast sockets
        let mut rx_batch: Vec<(SocketAddr, u32, u8, u32, Packet)> = Vec::new();
        let mut buf = [0u8; MAX_RELAY_PACKET];
        if let Some(disc) = self.discovery.as_ref() {
            for _ in 0..32 {
                match disc.recv_from(&mut buf) {
                    Ok((len, src)) => {
                        if let Some((sid, flags, token, pkt)) = Packet::decode_with_token(&buf[..len])
                            && sid != self.node_id
                        {
                            // Discovery socket is strictly LAN; never allow spoofed relay bit.
                            rx_batch.push((src, sid, flags & !1, token, pkt));
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        let mut got_relay_ack = false;
        let mut new_challenge: Option<[u8; RELAY_COOKIE_LEN]> = None;
        if let Some(uni) = self.unicast.as_ref() {
            for _ in 0..48 {
                match uni.recv_from(&mut buf) {
                    Ok((len, src)) => {
                        if len >= RELAY_HDR_LEN && buf[0..4] == RELAY_MAGIC {
                            if self.relay_addr == Some(src) && buf[6..12] == self.relay_code_bytes {
                                let op = buf[4];
                                if op == RLY_OP_CHALLENGE && len >= RELAY_HELLO_COOKIE_LEN {
                                    let mut cookie = [0u8; RELAY_COOKIE_LEN];
                                    cookie.copy_from_slice(&buf[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN]);
                                    new_challenge = Some(cookie);
                                } else if op == RLY_OP_ACK {
                                    got_relay_ack = true;
                                } else if op == RLY_OP_DATA {
                                    got_relay_ack = true;
                                    if let Some((sid, flags, token, pkt)) =
                                        Packet::decode_with_token(&buf[RELAY_HDR_LEN..len])
                                        && sid != self.node_id
                                    {
                                        rx_batch.push((src, sid, flags | 1, token, pkt));
                                    }
                                }
                            }
                        } else if self.relay_addr.is_none()
                            && let Some((sid, flags, token, pkt)) = Packet::decode_with_token(&buf[..len])
                            && sid != self.node_id
                        {
                            // Direct unicast socket in LAN mode; strip spoofed relay flag.
                            rx_batch.push((src, sid, flags & !1, token, pkt));
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
        if let Some(cookie) = new_challenge {
            self.relay_cookie = Some(cookie);
            self.send_relay_hello();
        }
        if got_relay_ack {
            let first_ack = !self.relay_acked;
            self.relay_acked = true;
            if first_ack && let Some(raddr) = self.relay_addr {
                let pkt = self.build_beacon(profile);
                self.send_to(raddr, 0, &pkt);
            }
        }

        for (src, sid, flags, token, pkt) in rx_batch {
            self.handle_packet(now_ms, src, sid, flags, token, pkt, &mut events);
        }

        // In relay join mode, automatically send an invite once we see the room host's beacon!
        if self.auto_invite_relay
            && self.session.is_none()
            && self.outgoing_invite.is_none()
            && self.incoming_invite.is_none()
            && let Some(peer_id) = self.peers.iter().find(|p| p.via_relay && !p.busy).map(|p| p.node_id)
        {
            self.invite_peer(peer_id, now_ms, profile);
        }

        // 3. Session keepalive & timeout
        let mut timed_out_name = None;
        if let Some(sess) = self.session.as_mut() {
            if now_ms.saturating_sub(sess.last_rx_ms) >= SESSION_TIMEOUT_MS {
                timed_out_name = Some(sess.peer.name.clone());
            } else if now_ms.saturating_sub(sess.last_ping_ms) >= PING_INTERVAL_MS {
                sess.last_ping_ms = now_ms;
                sess.ping_seq = sess.ping_seq.wrapping_add(1);
                sess.ping_sent_ms = now_ms;
                let addr = sess.peer.addr;
                let seq = sess.ping_seq;
                let token = sess.token;
                self.send_to(addr, token, &Packet::Ping { seq });
            }
        }
        if let Some(name) = timed_out_name {
            self.session = None;
            events.push(NetEvent::Disconnected { name, reason: DisconnectReason::TimedOut });
        }

        // 4. Expire stale invites and distant peers
        if let Some(inv) = &self.incoming_invite
            && now_ms.saturating_sub(inv.received_ms) >= INVITE_TIMEOUT_MS
        {
            self.incoming_invite = None;
            self.incoming_invite_token = 0;
        }
        if let Some(out) = &self.outgoing_invite
            && now_ms.saturating_sub(out.sent_ms) >= INVITE_TIMEOUT_MS
        {
            let name = out.name.clone();
            self.outgoing_invite = None;
            events.push(NetEvent::Disconnected { name, reason: DisconnectReason::TimedOut });
        }
        self.peers.retain(|p| now_ms.saturating_sub(p.last_seen_ms) < PEER_TIMEOUT_MS);

        events
    }

    fn upsert_peer(&mut self, peer: PeerInfo) {
        if let Some(existing) = self.peers.iter_mut().find(|p| p.node_id == peer.node_id) {
            *existing = peer;
        } else if self.peers.len() < MAX_PEERS {
            self.peers.push(peer);
            self.peers.sort_by(|a, b| a.name.cmp(&b.name).then(a.node_id.cmp(&b.node_id)));
        }
    }

    fn peer_addr(src: SocketAddr, unicast_port: u16) -> SocketAddr {
        if unicast_port != 0 {
            SocketAddr::new(src.ip(), unicast_port)
        } else {
            src
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_packet(
        &mut self,
        now_ms: u64,
        src: SocketAddr,
        sid: u32,
        flags: u8,
        token: u32,
        pkt: Packet,
        events: &mut Vec<NetEvent>,
    ) {
        let via_relay = (flags & 1) != 0;
        match pkt {
            Packet::Beacon { unicast_port, species, hat, theme, bond_level, busy, name } => {
                let addr = if via_relay { src } else { Self::peer_addr(src, unicast_port) };
                self.upsert_peer(PeerInfo {
                    node_id: sid,
                    addr,
                    species,
                    hat,
                    theme,
                    bond_level,
                    busy,
                    name,
                    last_seen_ms: now_ms,
                    via_relay,
                });
            }
            Packet::Invite { unicast_port, species, hat, theme, bond_level, name } => {
                if token == 0 {
                    return;
                }
                let addr = if via_relay { src } else { Self::peer_addr(src, unicast_port) };
                let peer = PeerInfo {
                    node_id: sid,
                    addr,
                    species,
                    hat,
                    theme,
                    bond_level,
                    busy: false,
                    name,
                    last_seen_ms: now_ms,
                    via_relay,
                };
                self.upsert_peer(peer.clone());
                if self.session.is_some() {
                    self.send_to(addr, token, &Packet::Bye { reason: 1 });
                    return;
                }
                let is_new = self.incoming_invite.as_ref().is_none_or(|i| i.peer.node_id != sid);
                self.incoming_invite = Some(PendingInvite { peer: peer.clone(), received_ms: now_ms });
                self.incoming_invite_token = token;
                if is_new {
                    events.push(NetEvent::InviteReceived(peer));
                }
            }
            Packet::Accept { unicast_port, species, hat, theme, bond_level, name } => {
                let addr = if via_relay { src } else { Self::peer_addr(src, unicast_port) };
                let matches_outgoing = self.outgoing_invite.as_ref().is_some_and(|out| {
                    out.node_id == sid
                        && out.token != 0
                        && out.token == token
                        && (via_relay || src.ip() == out.addr.ip())
                });
                if matches_outgoing && self.session.is_none() {
                    let out = self.outgoing_invite.take().unwrap();
                    self.incoming_invite = None;
                    self.incoming_invite_token = 0;
                    let peer = PeerInfo {
                        node_id: sid,
                        addr,
                        species,
                        hat,
                        theme,
                        bond_level,
                        busy: true,
                        name,
                        last_seen_ms: now_ms,
                        via_relay,
                    };
                    self.upsert_peer(peer.clone());
                    self.session = Some(Session {
                        peer: peer.clone(),
                        is_host: true,
                        last_rx_ms: now_ms,
                        last_ping_ms: now_ms,
                        ping_seq: 0,
                        ping_sent_ms: now_ms,
                        rtt_ms: None,
                        token: out.token,
                    });
                    events.push(NetEvent::Connected { peer, is_host: true });
                }
            }
            Packet::Bye { reason } => {
                if self.session.as_ref().is_some_and(|s| s.matches_sender(sid, token, src, via_relay)) {
                    let sess = self.session.take().unwrap();
                    let r = match reason {
                        1 => DisconnectReason::Busy,
                        2 => DisconnectReason::Declined,
                        _ => DisconnectReason::Left,
                    };
                    events.push(NetEvent::Disconnected { name: sess.peer.name, reason: r });
                } else if self.outgoing_invite.as_ref().is_some_and(|out| {
                    out.node_id == sid
                        && out.token != 0
                        && out.token == token
                        && (via_relay || src.ip() == out.addr.ip())
                }) {
                    let out = self.outgoing_invite.take().unwrap();
                    let r = if reason == 1 { DisconnectReason::Busy } else { DisconnectReason::Declined };
                    events.push(NetEvent::Disconnected { name: out.name, reason: r });
                } else if self.incoming_invite.as_ref().is_some_and(|i| {
                    i.peer.node_id == sid
                        && self.incoming_invite_token != 0
                        && self.incoming_invite_token == token
                        && (via_relay || i.peer.via_relay || src.ip() == i.peer.addr.ip())
                }) {
                    self.incoming_invite = None;
                    self.incoming_invite_token = 0;
                }
            }
            Packet::StateSync(sync) => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    sess.peer.species = sync.species;
                    sess.peer.hat = sync.hat;
                    events.push(NetEvent::RemoteState(sync));
                }
            }
            Packet::PetFriend => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::FriendPettedMe { from_name: sess.peer.name.clone() });
                }
            }
            Packet::GiftTreat { treat_idx, card_idx } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::GiftReceived {
                        from_name: sess.peer.name.clone(),
                        treat_idx: treat_idx as usize,
                        card_idx: card_idx as usize,
                    });
                }
            }
            Packet::Postcard { card_idx } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::PostcardReceived {
                        from_name: sess.peer.name.clone(),
                        card_idx: card_idx as usize,
                    });
                }
            }
            Packet::Wave { emote } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::WaveReceived { from_name: sess.peer.name.clone(), emote });
                }
            }
            Packet::Ping { seq } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    let addr = sess.peer.addr;
                    let tok = sess.token;
                    self.send_to(addr, tok, &Packet::Pong { seq });
                }
            }
            Packet::Pong { seq } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    if seq == sess.ping_seq {
                        sess.rtt_ms = Some(now_ms.saturating_sub(sess.ping_sent_ms).min(u16::MAX as u64) as u16);
                    }
                }
            }
            Packet::BallPass { x, y, vx, vy, rally } => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::BallPassed {
                        from_name: sess.peer.name.clone(),
                        x,
                        y,
                        vx,
                        vy,
                        rally,
                    });
                }
            }
            Packet::MusicJam => {
                if let Some(sess) = self.session.as_mut()
                    && sess.matches_sender(sid, token, src, via_relay)
                {
                    sess.last_rx_ms = now_ms;
                    events.push(NetEvent::MusicJamReceived { from_name: sess.peer.name.clone() });
                }
            }
        }
    }
}

// ---- Phase 2 Zero-Dependency UDP Room-Code Relay Server ---------------------

const RELAY_ROOM_TTL_MS: u64 = 30_000;
const RELAY_MAX_ROOMS: usize = 4_096;
const RELAY_MAX_PEERS_PER_ROOM: usize = 4;
const RELAY_COOKIE_BUCKET_MS: u64 = 30_000;
const RELAY_PRUNE_INTERVAL_MS: u64 = 1_000;
const RELAY_MAX_TRACKED_IPS: usize = 8_192;
const RELAY_IP_TTL_MS: u64 = 60_000;
const RELAY_RATE_PER_SEC: u64 = 60;
const RELAY_BURST: u64 = 120;
const RELAY_MAX_ROOMS_PER_IP: usize = 4;

fn siphash24(k0: u64, k1: u64, data: &[u8]) -> u64 {
    let mut v0 = 0x736f_6d65_7073_6575u64 ^ k0;
    let mut v1 = 0x646f_7261_6e64_6f6du64 ^ k1;
    let mut v2 = 0x6c79_6765_6e65_7261u64 ^ k0;
    let mut v3 = 0x7465_6462_7974_6573u64 ^ k1;

    macro_rules! sipround {
        () => {
            v0 = v0.wrapping_add(v1);
            v1 = v1.rotate_left(13);
            v1 ^= v0;
            v0 = v0.rotate_left(32);
            v2 = v2.wrapping_add(v3);
            v3 = v3.rotate_left(16);
            v3 ^= v2;
            v0 = v0.wrapping_add(v3);
            v3 = v3.rotate_left(21);
            v3 ^= v0;
            v2 = v2.wrapping_add(v1);
            v1 = v1.rotate_left(17);
            v1 ^= v2;
            v2 = v2.rotate_left(32);
        };
    }

    let len = data.len();
    let full_blocks = len / 8;
    for i in 0..full_blocks {
        let base = i * 8;
        let m = u64::from_le_bytes([
            data[base],
            data[base + 1],
            data[base + 2],
            data[base + 3],
            data[base + 4],
            data[base + 5],
            data[base + 6],
            data[base + 7],
        ]);
        v3 ^= m;
        sipround!();
        sipround!();
        v0 ^= m;
    }

    let mut b = ((len as u64) & 0xff) << 56;
    let rem = &data[full_blocks * 8..];
    for (idx, &byte) in rem.iter().enumerate() {
        b |= (byte as u64) << (idx * 8);
    }
    v3 ^= b;
    sipround!();
    sipround!();
    v0 ^= b;

    v2 ^= 0xff;
    sipround!();
    sipround!();
    sipround!();
    sipround!();
    v0 ^ v1 ^ v2 ^ v3
}

fn ct_eq_8(a: &[u8; 8], b: &[u8; 8]) -> bool {
    let mut diff = 0u8;
    for i in 0..8 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

struct IpRateBucket {
    milli_tokens: u64,
    last_ms: u64,
}

/// Lightweight non-blocking UDP room-code relay server for Internet playdates.
/// Pairs peers sharing a 6-character `RLY1` room code, forwards `UPA1` packets,
/// enforces stateless 1-RTT challenge cookies, per-IP rate & room quotas,
/// and expires inactive rooms automatically.
pub struct RelayServer {
    sock: UdpSocket,
    secret: (u64, u64),
    rooms: HashMap<[u8; 6], Vec<(SocketAddr, u64)>>,
    ip_rates: HashMap<IpAddr, IpRateBucket>,
    last_prune_ms: Option<u64>,
}

impl RelayServer {
    pub fn bind(addr: &str) -> io::Result<Self> {
        let sock = UdpSocket::bind(addr)?;
        sock.set_nonblocking(true)?;
        let mut key_bytes = [0u8; 16];
        fill_random_bytes(&mut key_bytes, 0x524C_5931_5345_4352);
        let k0 = u64::from_le_bytes(key_bytes[0..8].try_into().unwrap());
        let k1 = u64::from_le_bytes(key_bytes[8..16].try_into().unwrap());
        Ok(RelayServer {
            sock,
            secret: (k0, k1),
            rooms: HashMap::new(),
            ip_rates: HashMap::new(),
            last_prune_ms: None,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.sock.local_addr()
    }

    pub fn active_rooms(&self) -> usize {
        self.rooms.len()
    }

    /// Sleep until the relay UDP socket becomes readable or `timeout_ms` elapses.
    /// Returns `Ok(true)` if readable, `Ok(false)` on timeout or `EINTR`.
    #[cfg(unix)]
    pub fn wait_readable(&self, timeout_ms: i32) -> io::Result<bool> {
        use std::os::fd::AsRawFd;

        #[repr(C)]
        struct PollFd {
            fd: i32,
            events: i16,
            revents: i16,
        }
        #[cfg(target_os = "macos")]
        type NfdsT = u32;
        #[cfg(not(target_os = "macos"))]
        type NfdsT = usize;

        const POLLIN: i16 = 0x0001;
        unsafe extern "C" {
            fn poll(fds: *mut PollFd, nfds: NfdsT, timeout: i32) -> i32;
        }

        let mut pfd = PollFd { fd: self.sock.as_raw_fd(), events: POLLIN, revents: 0 };
        let rc = unsafe { poll(&raw mut pfd, 1, timeout_ms.max(0)) };
        if rc > 0 {
            Ok((pfd.revents & POLLIN) != 0)
        } else if rc == 0 {
            Ok(false)
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted { Ok(false) } else { Err(err) }
        }
    }

    #[cfg(not(unix))]
    pub fn wait_readable(&self, timeout_ms: i32) -> io::Result<bool> {
        std::thread::sleep(std::time::Duration::from_millis(timeout_ms.clamp(0, 250) as u64));
        Ok(false)
    }

    fn compute_cookie(&self, src: SocketAddr, code: &[u8; 6], bucket: u64) -> [u8; RELAY_COOKIE_LEN] {
        // Max size: 1 (family) + 16 (ipv6) + 2 (port) + 6 (code) + 8 (bucket) = 33 bytes
        let mut msg = [0u8; 33];
        let mut n = 0usize;
        match src.ip() {
            IpAddr::V4(v4) => {
                msg[n] = 4;
                n += 1;
                msg[n..n + 4].copy_from_slice(&v4.octets());
                n += 4;
            }
            IpAddr::V6(v6) => {
                msg[n] = 6;
                n += 1;
                msg[n..n + 16].copy_from_slice(&v6.octets());
                n += 16;
            }
        }
        msg[n..n + 2].copy_from_slice(&src.port().to_be_bytes());
        n += 2;
        msg[n..n + 6].copy_from_slice(code);
        n += 6;
        msg[n..n + 8].copy_from_slice(&bucket.to_be_bytes());
        n += 8;
        siphash24(self.secret.0, self.secret.1, &msg[..n]).to_le_bytes()
    }

    fn verify_cookie(&self, src: SocketAddr, code: &[u8; 6], now_ms: u64, cookie: &[u8; RELAY_COOKIE_LEN]) -> bool {
        let bucket = now_ms / RELAY_COOKIE_BUCKET_MS;
        let cur = self.compute_cookie(src, code, bucket);
        if ct_eq_8(&cur, cookie) {
            return true;
        }
        if bucket > 0 {
            let prev = self.compute_cookie(src, code, bucket - 1);
            if ct_eq_8(&prev, cookie) {
                return true;
            }
        }
        false
    }

    fn allow_packet(&mut self, ip: IpAddr, now_ms: u64) -> bool {
        let max_mt = RELAY_BURST * 1_000;
        if let Some(st) = self.ip_rates.get_mut(&ip) {
            let elapsed = now_ms.saturating_sub(st.last_ms);
            st.last_ms = now_ms;
            let add = elapsed.saturating_mul(RELAY_RATE_PER_SEC);
            st.milli_tokens = st.milli_tokens.saturating_add(add).min(max_mt);
            if st.milli_tokens >= 1_000 {
                st.milli_tokens -= 1_000;
                return true;
            }
            return false;
        }
        if self.ip_rates.len() >= RELAY_MAX_TRACKED_IPS {
            if self.last_prune_ms.is_none_or(|p| now_ms.saturating_sub(p) >= RELAY_PRUNE_INTERVAL_MS) {
                self.prune(now_ms);
            }
            if self.ip_rates.len() >= RELAY_MAX_TRACKED_IPS {
                return false;
            }
        }
        self.ip_rates.insert(ip, IpRateBucket { milli_tokens: (RELAY_BURST - 1) * 1_000, last_ms: now_ms });
        true
    }

    fn count_rooms_for_ip(&self, ip: IpAddr) -> usize {
        self.rooms.values().filter(|members| members.iter().any(|(a, _)| a.ip() == ip)).count()
    }

    fn prune(&mut self, now_ms: u64) {
        self.last_prune_ms = Some(now_ms);
        self.rooms.retain(|_, members| {
            members.retain(|(_, ts)| now_ms.saturating_sub(*ts) < RELAY_ROOM_TTL_MS);
            !members.is_empty()
        });
        self.ip_rates.retain(|_, st| now_ms.saturating_sub(st.last_ms) < RELAY_IP_TTL_MS);
    }

    /// Process up to `max_packets` pending UDP datagrams and periodically prune expired state.
    pub fn poll(&mut self, now_ms: u64, max_packets: usize) -> usize {
        let mut buf = [0u8; MAX_RELAY_PACKET];
        let mut handled = 0usize;
        for _ in 0..max_packets {
            match self.sock.recv_from(&mut buf) {
                Ok((len, src)) => {
                    handled += 1;
                    if !self.allow_packet(src.ip(), now_ms) {
                        continue;
                    }
                    if len < RELAY_HDR_LEN || buf[0..4] != RELAY_MAGIC {
                        continue;
                    }
                    let op = buf[4];
                    let mut code = [0u8; 6];
                    code.copy_from_slice(&buf[6..12]);
                    match op {
                        RLY_OP_HELLO => {
                            let valid_cookie = if len >= RELAY_HELLO_COOKIE_LEN {
                                let mut cookie = [0u8; RELAY_COOKIE_LEN];
                                cookie.copy_from_slice(&buf[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN]);
                                self.verify_cookie(src, &code, now_ms, &cookie)
                            } else {
                                false
                            };
                            if !valid_cookie {
                                let cookie = self.compute_cookie(src, &code, now_ms / RELAY_COOKIE_BUCKET_MS);
                                let mut ch = [0u8; RELAY_HELLO_COOKIE_LEN];
                                ch[0..4].copy_from_slice(&RELAY_MAGIC);
                                ch[4] = RLY_OP_CHALLENGE;
                                ch[5] = 0;
                                ch[6..12].copy_from_slice(&code);
                                ch[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN].copy_from_slice(&cookie);
                                let _ = self.sock.send_to(&ch, src);
                                continue;
                            }

                            let already_in_room = self
                                .rooms
                                .get(&code)
                                .is_some_and(|members| members.iter().any(|(a, _)| *a == src));
                            if !already_in_room {
                                if !self.rooms.contains_key(&code) && self.rooms.len() >= RELAY_MAX_ROOMS {
                                    continue;
                                }
                                let ip_already_in_code = self
                                    .rooms
                                    .get(&code)
                                    .is_some_and(|members| members.iter().any(|(a, _)| a.ip() == src.ip()));
                                if !ip_already_in_code && self.count_rooms_for_ip(src.ip()) >= RELAY_MAX_ROOMS_PER_IP {
                                    continue;
                                }
                                if self.rooms.get(&code).is_some_and(|m| m.len() >= RELAY_MAX_PEERS_PER_ROOM) {
                                    continue;
                                }
                            }

                            let members = self.rooms.entry(code).or_default();
                            if let Some((_, ts)) = members.iter_mut().find(|(a, _)| *a == src) {
                                *ts = now_ms;
                            } else if members.len() < RELAY_MAX_PEERS_PER_ROOM {
                                members.push((src, now_ms));
                            } else {
                                continue;
                            }
                            let mut ack = [0u8; RELAY_HDR_LEN];
                            ack[0..4].copy_from_slice(&RELAY_MAGIC);
                            ack[4] = RLY_OP_ACK;
                            ack[5] = members.len() as u8;
                            ack[6..12].copy_from_slice(&code);
                            let _ = self.sock.send_to(&ack, src);
                        }
                        RLY_OP_DATA => {
                            let inner_len = len - RELAY_HDR_LEN;
                            if !(4..=MAX_PACKET).contains(&inner_len)
                                || buf[RELAY_HDR_LEN..RELAY_HDR_LEN + 4] != MAGIC
                            {
                                continue;
                            }
                            if let Some(members) = self.rooms.get_mut(&code)
                                && let Some((_, ts)) = members.iter_mut().find(|(a, _)| *a == src)
                            {
                                *ts = now_ms;
                                for &(dst, _) in members.iter() {
                                    if dst != src {
                                        let _ = self.sock.send_to(&buf[..len], dst);
                                    }
                                }
                            }
                        }
                        RLY_OP_LEAVE => {
                            if let Some(members) = self.rooms.get_mut(&code) {
                                members.retain(|(a, _)| *a != src);
                                if members.is_empty() {
                                    self.rooms.remove(&code);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
        if self.last_prune_ms.is_none_or(|p| now_ms.saturating_sub(p) >= RELAY_PRUNE_INTERVAL_MS) {
            self.prune(now_ms);
        }
        handled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_roundtrip_all_variants() {
        let cases = vec![
            Packet::Beacon {
                unicast_port: 51234,
                species: 15,
                hat: 9,
                theme: 3,
                bond_level: 7,
                busy: true,
                name: "KITSUNE".into(),
            },
            Packet::Invite {
                unicast_port: 44001,
                species: 7,
                hat: 2,
                theme: 1,
                bond_level: 3,
                name: "MOCHI".into(),
            },
            Packet::Accept {
                unicast_port: 44002,
                species: 14,
                hat: 4,
                theme: 0,
                bond_level: 5,
                name: "CAPYBARA".into(),
            },
            Packet::Bye { reason: 2 },
            Packet::StateSync(PetSync {
                cx: 132,
                feet: 362,
                lift: 14,
                frame: 6,
                flip: true,
                squash: -2,
                species: 11,
                hat: 10,
                asleep: false,
                petted: true,
                emote: 1,
            }),
            Packet::PetFriend,
            Packet::GiftTreat { treat_idx: 5, card_idx: 2 },
            Packet::Postcard { card_idx: 4 },
            Packet::Wave { emote: 1 },
            Packet::Ping { seq: 42 },
            Packet::Pong { seq: 42 },
            Packet::BallPass { x: 180, y: 260, vx: 32, vy: -45, rally: 5 },
            Packet::MusicJam,
        ];
        let mut buf = [0u8; MAX_PACKET];
        for (i, pkt) in cases.iter().enumerate() {
            let sid = 0x1000 + i as u32;
            let len = pkt.encode(sid, 0, &mut buf);
            let (got_sid, got_flags, got_pkt) = Packet::decode(&buf[..len]).expect("decode");
            assert_eq!(got_sid, sid);
            assert_eq!(got_flags, 0);
            assert_eq!(&got_pkt, pkt);

            let tok = 0xDEAD_0001 + i as u32;
            let len2 = pkt.encode_with_token(sid, 1, tok, &mut buf);
            let (got_sid2, got_flags2, got_tok2, got_pkt2) =
                Packet::decode_with_token(&buf[..len2]).expect("decode_with_token");
            assert_eq!(got_sid2, sid);
            assert_eq!(got_flags2, 1);
            assert_eq!(got_tok2, tok);
            assert_eq!(&got_pkt2, pkt);
        }
    }

    static LAN_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn two_lan_managers_discover_connect_pet_and_gift() {
        let _guard = LAN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut a = NetManager::new(101);
        let mut b = NetManager::new(202);
        a.start_lan().expect("a start_lan");
        b.start_lan().expect("b start_lan");
        assert!(a.discovery.is_some(), "a disc err: {:?}", a.last_error());
        assert!(b.discovery.is_some(), "b disc err: {:?}", b.last_error());

        let prof_a = LocalProfile { species: 7, hat: 2, theme: 0, bond_level: 3, name: "MOCHI".into() };
        let prof_b = LocalProfile { species: 15, hat: 10, theme: 3, bond_level: 5, name: "KITSUNE".into() };

        // Poll until both discover each other over local LAN multicast/broadcast
        let mut t = 1_000u64;
        for _ in 0..20 {
            a.poll(t, &prof_a);
            b.poll(t, &prof_b);
            if a.peers().iter().any(|p| p.node_id == b.node_id())
                && b.peers().iter().any(|p| p.node_id == a.node_id())
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            t += 150;
        }
        assert!(a.peers().iter().any(|p| p.node_id == b.node_id()), "A should discover B");
        assert!(b.peers().iter().any(|p| p.node_id == a.node_id()), "B should discover A");

        // A invites B
        assert_eq!(a.invite_peer(b.node_id(), t, &prof_a).as_deref(), Some("KITSUNE"));
        let mut got_invite = false;
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            for ev in b.poll(t, &prof_b) {
                if matches!(ev, NetEvent::InviteReceived(p) if p.node_id == a.node_id()) {
                    got_invite = true;
                }
            }
            if got_invite {
                break;
            }
        }
        assert!(got_invite, "B should receive A's invite");

        // B accepts -> A receives Connected
        assert!(b.accept_invite(t, &prof_b).is_some());
        let mut a_connected = false;
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            for ev in a.poll(t, &prof_a) {
                if matches!(ev, NetEvent::Connected { is_host: true, .. }) {
                    a_connected = true;
                }
            }
            if a_connected {
                break;
            }
        }
        assert!(a_connected, "A should be connected as host");

        // Sync state, pet, gift, postcard
        let sync = PetSync {
            cx: 150,
            feet: 362,
            lift: 4,
            frame: 2,
            flip: false,
            squash: 1,
            species: 7,
            hat: 2,
            asleep: false,
            petted: false,
            emote: 1,
        };
        a.send_state_if_due(t + 100, sync);
        assert!(a.send_pet_friend());
        assert!(a.send_gift_treat(3, 1));
        assert!(a.send_postcard(4));

        let mut got_state = false;
        let mut got_pet = false;
        let mut got_gift = false;
        let mut got_card = false;
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            for ev in b.poll(t, &prof_b) {
                match ev {
                    NetEvent::RemoteState(s) if s == sync => got_state = true,
                    NetEvent::FriendPettedMe { .. } => got_pet = true,
                    NetEvent::GiftReceived { treat_idx: 3, card_idx: 1, .. } => got_gift = true,
                    NetEvent::PostcardReceived { card_idx: 4, .. } => got_card = true,
                    _ => {}
                }
            }
            if got_state && got_pet && got_gift && got_card {
                break;
            }
        }
        assert!(got_state && got_pet && got_gift && got_card);

        // Leave session cleanly
        a.leave_session();
        let mut got_bye = false;
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            for ev in b.poll(t, &prof_b) {
                if matches!(ev, NetEvent::Disconnected { reason: DisconnectReason::Left, .. }) {
                    got_bye = true;
                }
            }
            if got_bye {
                break;
            }
        }
        assert!(got_bye);
        a.stop();
        b.stop();
    }

    #[test]
    fn two_clients_playdate_ball_pass_and_jam_over_room_code_relay() {
        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let ep = relay.local_addr().unwrap().to_string();

        let mut host = NetManager::new(0x1111_2222);
        let mut guest = NetManager::new(0x3333_4444);
        let code = host.own_room_code().to_owned();

        host.start_relay(&ep, &code, false).expect("host start relay");
        guest.start_relay(&ep, &code, true).expect("guest start relay");

        let prof_host = LocalProfile { species: 4, hat: 1, theme: 0, bond_level: 4, name: "MUSH".into() };
        let prof_guest = LocalProfile { species: 15, hat: 10, theme: 3, bond_level: 6, name: "KITS".into() };

        let mut connected_host = false;
        let mut connected_guest = false;
        let mut got_ball = false;
        let mut got_jam = false;

        for step in 0..80u64 {
            let now_ms = 1_000 + step * 50;
            relay.poll(now_ms, 64);

            for ev in host.poll(now_ms, &prof_host) {
                match ev {
                    NetEvent::InviteReceived(_) if host.accept_invite(now_ms, &prof_host).is_some() => {
                        connected_host = true;
                    }
                    NetEvent::BallPassed { rally: 3, .. } => got_ball = true,
                    NetEvent::MusicJamReceived { .. } => got_jam = true,
                    _ => {}
                }
            }
            relay.poll(now_ms, 64);

            for ev in guest.poll(now_ms, &prof_guest) {
                if let NetEvent::Connected { peer, .. } = ev {
                    assert!(peer.via_relay);
                    connected_guest = true;
                }
            }

            if connected_host && connected_guest && !got_ball {
                guest.send_ball_pass(200, 290, 28, -40, 3);
                guest.send_music_jam();
            }
            if connected_host && connected_guest && got_ball && got_jam {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        assert!(connected_host && connected_guest, "relay room-code handshake should connect");
        assert!(got_ball, "guest ball pass should arrive at host through relay");
        assert!(got_jam, "guest music jam should arrive at host through relay");

        host.stop();
        guest.stop();
    }

    #[test]
    fn siphash24_matches_reference_vector() {
        let k0 = 0x0706_0504_0302_0100u64;
        let k1 = 0x0f0e_0d0c_0b0a_0908u64;
        let input: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14];
        assert_eq!(siphash24(k0, k1, &input), 0xa129_ca61_49be_45e5u64);
    }

    fn send_raw_relay_ctrl(sock: &UdpSocket, dst: SocketAddr, op: u8, code: &[u8; 6], extra: &[u8]) {
        let mut pkt = Vec::with_capacity(RELAY_HDR_LEN + extra.len());
        pkt.extend_from_slice(&RELAY_MAGIC);
        pkt.push(op);
        pkt.push(0);
        pkt.extend_from_slice(code);
        pkt.extend_from_slice(extra);
        sock.send_to(&pkt, dst).expect("send relay ctrl");
    }

    fn admit_raw_client(relay: &mut RelayServer, sock: &UdpSocket, code: &[u8; 6], now_ms: u64) -> bool {
        let raddr = relay.local_addr().unwrap();
        send_raw_relay_ctrl(sock, raddr, RLY_OP_HELLO, code, &[]);
        relay.poll(now_ms, 32);

        let mut buf = [0u8; MAX_RELAY_PACKET];
        let Ok((len, _)) = sock.recv_from(&mut buf) else {
            return false;
        };
        if len != RELAY_HELLO_COOKIE_LEN || buf[4] != RLY_OP_CHALLENGE {
            return false;
        }
        let cookie = &buf[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN];
        send_raw_relay_ctrl(sock, raddr, RLY_OP_HELLO, code, cookie);
        relay.poll(now_ms, 32);

        match sock.recv_from(&mut buf) {
            Ok((len2, _)) => len2 >= RELAY_HDR_LEN && buf[4] == RLY_OP_ACK,
            Err(_) => false,
        }
    }

    #[test]
    fn relay_unauthenticated_hello_challenges_without_allocating_room() {
        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let raddr = relay.local_addr().unwrap();

        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.set_read_timeout(Some(std::time::Duration::from_millis(200))).unwrap();

        let code = *b"ABCD23";
        send_raw_relay_ctrl(&client, raddr, RLY_OP_HELLO, &code, &[]);
        relay.poll(1_000, 16);

        let mut buf = [0u8; MAX_RELAY_PACKET];
        let (len, _) = client.recv_from(&mut buf).expect("should receive challenge");
        assert_eq!(len, RELAY_HELLO_COOKIE_LEN);
        assert_eq!(&buf[0..4], &RELAY_MAGIC);
        assert_eq!(buf[4], RLY_OP_CHALLENGE);
        assert_eq!(&buf[6..12], &code);
        assert_eq!(relay.active_rooms(), 0, "unauthenticated HELLO must not allocate a room");

        // Bogus cookie must also fail and not allocate a room
        send_raw_relay_ctrl(&client, raddr, RLY_OP_HELLO, &code, &[0xFF; 8]);
        relay.poll(1_000, 16);
        let (len2, _) = client.recv_from(&mut buf).expect("bad cookie gets re-challenged");
        assert_eq!(len2, RELAY_HELLO_COOKIE_LEN);
        assert_eq!(buf[4], RLY_OP_CHALLENGE);
        assert_eq!(relay.active_rooms(), 0, "bad cookie must not allocate a room");
    }

    #[test]
    fn relay_unauthenticated_data_is_dropped_without_reflection() {
        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let raddr = relay.local_addr().unwrap();

        let victim = UdpSocket::bind("127.0.0.1:0").unwrap();
        victim.set_read_timeout(Some(std::time::Duration::from_millis(80))).unwrap();
        let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
        attacker.set_read_timeout(Some(std::time::Duration::from_millis(80))).unwrap();

        let code = *b"ROOM77";
        assert!(admit_raw_client(&mut relay, &victim, &code, 1_000));
        assert_eq!(relay.active_rooms(), 1);

        // Attacker never completed challenge, sends valid UPA1 DATA to victim's room
        let mut inner = [0u8; MAX_PACKET];
        let ilen = Packet::Wave { emote: 1 }.encode_with_token(0xBEEF, 1, 0x1234, &mut inner);
        send_raw_relay_ctrl(&attacker, raddr, RLY_OP_DATA, &code, &inner[..ilen]);
        relay.poll(1_010, 16);

        let mut buf = [0u8; MAX_RELAY_PACKET];
        assert!(
            victim.recv_from(&mut buf).is_err(),
            "unauthenticated DATA must not be forwarded to room members"
        );
        // Also ensure attacker was NOT auto-joined to the room
        assert_eq!(relay.rooms.get(&code).map(|m| m.len()), Some(1));

        // Even an admitted client cannot reflect non-UPA1 garbage payloads
        let peer2 = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer2.set_read_timeout(Some(std::time::Duration::from_millis(80))).unwrap();
        assert!(admit_raw_client(&mut relay, &peer2, &code, 1_020));
        send_raw_relay_ctrl(&peer2, raddr, RLY_OP_DATA, &code, b"NOT_UPA1_GARBAGE");
        relay.poll(1_030, 16);
        assert!(
            victim.recv_from(&mut buf).is_err(),
            "non-UPA1 DATA payload must be rejected"
        );
    }

    #[test]
    fn relay_per_ip_room_quota_and_rate_limit_block_floods() {
        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");

        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        sock.set_read_timeout(Some(std::time::Duration::from_millis(80))).unwrap();

        let room_codes: [[u8; 6]; 5] = [*b"RM0001", *b"RM0002", *b"RM0003", *b"RM0004", *b"RM0005"];
        for code in &room_codes[..RELAY_MAX_ROOMS_PER_IP] {
            assert!(admit_raw_client(&mut relay, &sock, code, 2_000), "room should be admitted within quota");
        }
        assert_eq!(relay.active_rooms(), RELAY_MAX_ROOMS_PER_IP);

        // 5th distinct room from same IP must be rejected even with a valid cookie
        assert!(
            !admit_raw_client(&mut relay, &sock, &room_codes[4], 2_000),
            "exceeding per-IP room quota must be rejected"
        );
        assert_eq!(relay.active_rooms(), RELAY_MAX_ROOMS_PER_IP);

        // Rate-limit flood test on a fresh RelayServer: burst of 150 packets at same timestamp
        let mut relay2 = RelayServer::bind("127.0.0.1:0").expect("bind relay2");
        let raddr2 = relay2.local_addr().unwrap();
        let flooder = UdpSocket::bind("127.0.0.1:0").unwrap();
        flooder.set_nonblocking(true).unwrap();

        let code = *b"FLOOD1";
        let total_sent = (RELAY_BURST as usize) + 30;
        for _ in 0..total_sent {
            send_raw_relay_ctrl(&flooder, raddr2, RLY_OP_HELLO, &code, &[]);
        }
        relay2.poll(5_000, 256);

        let mut replies = 0usize;
        let mut buf = [0u8; MAX_RELAY_PACKET];
        while flooder.recv_from(&mut buf).is_ok() {
            replies += 1;
        }
        assert!(
            replies <= RELAY_BURST as usize,
            "rate limiter must cap replies to burst ({RELAY_BURST}), got {replies}"
        );
        assert_eq!(relay2.active_rooms(), 0);
    }

    #[test]
    fn peer_list_caps_at_max_peers() {
        let mut nm = NetManager::new(42);
        let mut events = Vec::new();
        for i in 1..=(MAX_PEERS as u32 + 25) {
            let src = SocketAddr::from((Ipv4Addr::new(192, 168, 1, (i % 250 + 1) as u8), 40000 + (i as u16)));
            nm.handle_packet(
                1_000,
                src,
                i + 10_000,
                0,
                0,
                Packet::Beacon {
                    unicast_port: 40000 + (i as u16),
                    species: 0,
                    hat: 0,
                    theme: 0,
                    bond_level: 1,
                    busy: false,
                    name: format!("P{i}"),
                },
                &mut events,
            );
        }
        assert_eq!(nm.peers().len(), MAX_PEERS, "peer list must be capped at MAX_PEERS");
    }

    #[test]
    fn spoofed_bye_and_gift_with_wrong_token_are_ignored() {
        let _guard = LAN_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut a = NetManager::new(701);
        let mut b = NetManager::new(702);
        a.start_lan().expect("a start_lan");
        b.start_lan().expect("b start_lan");

        let prof_a = LocalProfile { species: 7, hat: 2, theme: 0, bond_level: 3, name: "MOCHI".into() };
        let prof_b = LocalProfile { species: 15, hat: 10, theme: 3, bond_level: 5, name: "KITSUNE".into() };

        // Establish a real LAN session between A and B
        let mut t = 1_000u64;
        for _ in 0..20 {
            a.poll(t, &prof_a);
            b.poll(t, &prof_b);
            if a.peers().iter().any(|p| p.node_id == b.node_id()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
            t += 150;
        }
        assert!(a.invite_peer(b.node_id(), t, &prof_a).is_some());
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            b.poll(t, &prof_b);
            if b.incoming_invite().is_some() {
                break;
            }
        }
        assert!(b.accept_invite(t, &prof_b).is_some());
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            a.poll(t, &prof_a);
            if a.session().is_some() {
                break;
            }
        }
        assert!(a.session().is_some() && b.session().is_some());
        let real_token = b.session().unwrap().token;
        assert_ne!(real_token, 0);
        assert_eq!(a.session().unwrap().token, real_token);

        // Attacker spoofs A's node_id over UDP to B's unicast port with wrong session tokens
        let b_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, b.unicast_port));
        let attacker = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut buf = [0u8; MAX_PACKET];
        for bad_token in [0u32, real_token.wrapping_add(1), !real_token] {
            let len1 = Packet::Bye { reason: 0 }.encode_with_token(a.node_id(), 0, bad_token, &mut buf);
            attacker.send_to(&buf[..len1], b_addr).unwrap();
            let len2 = Packet::GiftTreat { treat_idx: 2, card_idx: 1 }
                .encode_with_token(a.node_id(), 1, bad_token, &mut buf);
            attacker.send_to(&buf[..len2], b_addr).unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        t += 30;
        let evs = b.poll(t, &prof_b);
        assert!(
            !evs.iter().any(|e| matches!(e, NetEvent::Disconnected { .. } | NetEvent::GiftReceived { .. })),
            "spoofed Bye/GiftTreat with wrong session token must be ignored: {evs:?}"
        );
        assert!(b.session().is_some(), "session must remain alive after spoofed Bye");

        // Spoofed source IP check (even with the right token, another LAN host IP must be rejected)
        let mut fake_events = Vec::new();
        b.handle_packet(
            t + 10,
            SocketAddr::from((Ipv4Addr::new(10, 99, 99, 99), 55555)),
            a.node_id(),
            0,
            real_token,
            Packet::Bye { reason: 0 },
            &mut fake_events,
        );
        assert!(b.session().is_some(), "LAN session must reject Bye from mismatched source IP");
        assert!(fake_events.is_empty());

        // Real GiftTreat from A still works
        assert!(a.send_gift_treat(4, 2));
        let mut got_real_gift = false;
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            t += 20;
            if b.poll(t, &prof_b)
                .iter()
                .any(|e| matches!(e, NetEvent::GiftReceived { treat_idx: 4, card_idx: 2, .. }))
            {
                got_real_gift = true;
                break;
            }
        }
        assert!(got_real_gift, "authenticated GiftTreat from real peer should succeed");

        a.stop();
        b.stop();
    }

    #[test]
    fn own_room_code_is_independent_of_node_id() {
        let a = NetManager::new(12345);
        let b = NetManager::new(12345);
        assert_eq!(a.own_room_code().len(), 6);
        assert_eq!(b.own_room_code().len(), 6);
        assert!(a.own_room_code().bytes().all(|c| CODE_CHARS.contains(&c)));
        // With OS entropy, identical seeds must still produce distinct independent identities/codes
        assert_ne!(a.own_room_code(), b.own_room_code());
        assert_ne!(a.node_id(), b.node_id());
    }

    #[test]
    fn relay_async_dns_and_short_code_error() {
        let mut nm = NetManager::new(999);
        let err = nm.start_relay("127.0.0.1:41826", "AB", false).unwrap_err();
        assert_eq!(err, "ENTER 4-6 CHAR CODE");

        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let port = relay.local_addr().unwrap().port();
        let ep = format!("localhost:{port}");

        let code = nm.own_room_code().to_owned();
        nm.start_relay(&ep, &code, false).expect("async hostname start_relay");
        assert_eq!(nm.relay_status(), Some("RESOLVING..."));

        let prof = LocalProfile { species: 1, hat: 0, theme: 0, bond_level: 1, name: "PAL".into() };
        let mut reached_ready = false;
        for step in 0..80u64 {
            let now_ms = 1_000 + step * 50;
            nm.poll(now_ms, &prof);
            relay.poll(now_ms, 32);
            if nm.relay_status() == Some("RELAY READY") {
                reached_ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(reached_ready, "async DNS resolution should complete and reach RELAY READY");
        nm.stop();

        // Invalid endpoint format fails immediately without spawning DNS
        assert!(nm.start_relay("missing-port", "ABCD", false).is_err());

        // Async DNS error cleanly records last_error and stops relay mode
        let (tx, rx) = mpsc::channel();
        nm.mode = TransportMode::Relay { endpoint: "bad.invalid:41826".into(), room_code: "ABCD".into() };
        nm.active = true;
        nm.relay_addr = None;
        nm.relay_resolve_rx = Some(rx);
        assert_eq!(nm.relay_status(), Some("RESOLVING..."));
        tx.send(Err("RELAY HOST UNREACHABLE".to_owned())).unwrap();
        nm.poll(1_000, &prof);
        assert!(!nm.is_active());
        assert_eq!(nm.last_error(), Some("RELAY HOST UNREACHABLE"));
    }

    #[test]
    fn relay_cookie_accepts_previous_bucket_and_renews() {
        let mut relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let raddr = relay.local_addr().unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.set_read_timeout(Some(std::time::Duration::from_millis(150))).unwrap();

        let code = *b"RENEW1";
        let mut buf = [0u8; MAX_RELAY_PACKET];

        // Bucket 0 (t = 1_000): get challenge cookie
        send_raw_relay_ctrl(&client, raddr, RLY_OP_HELLO, &code, &[]);
        relay.poll(1_000, 16);
        let (len, _) = client.recv_from(&mut buf).unwrap();
        assert_eq!(len, RELAY_HELLO_COOKIE_LEN);
        assert_eq!(buf[4], RLY_OP_CHALLENGE);
        let mut cookie0 = [0u8; RELAY_COOKIE_LEN];
        cookie0.copy_from_slice(&buf[RELAY_HDR_LEN..RELAY_HELLO_COOKIE_LEN]);

        // Bucket 1 (t = 31_000): previous bucket's cookie0 must still be accepted
        send_raw_relay_ctrl(&client, raddr, RLY_OP_HELLO, &code, &cookie0);
        relay.poll(31_000, 16);
        let (len, _) = client.recv_from(&mut buf).unwrap();
        assert_eq!(len, RELAY_HDR_LEN);
        assert_eq!(buf[4], RLY_OP_ACK);
        assert_eq!(relay.active_rooms(), 1);

        // Bucket 2 (t = 61_000): bucket 0 cookie is now too old -> server issues fresh challenge
        send_raw_relay_ctrl(&client, raddr, RLY_OP_HELLO, &code, &cookie0);
        relay.poll(61_000, 16);
        let (len, _) = client.recv_from(&mut buf).unwrap();
        assert_eq!(len, RELAY_HELLO_COOKIE_LEN);
        assert_eq!(buf[4], RLY_OP_CHALLENGE);
    }

    #[test]
    fn relay_wait_readable_timeouts_and_wakes_on_packet() {
        let relay = RelayServer::bind("127.0.0.1:0").expect("bind relay");
        let raddr = relay.local_addr().unwrap();
        assert!(!relay.wait_readable(10).expect("wait idle"));

        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender.send_to(b"ping", raddr).unwrap();
        assert!(relay.wait_readable(100).expect("wait readable"));
    }
}
