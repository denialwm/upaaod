//! UpaAOD: cozy virtual pet for Denial OS and its always-on display.
//!
//! Modes:
//!   upaaod                  Open the interactive app (signals a running daemon
//!                           over `$XDG_RUNTIME_DIR/upaaod.sock`, or launches
//!                           standalone if no daemon is running).
//!   upaaod --daemon         Persistent background service: holds the `240x240`
//!                           `denial_ambient_v1` AOD surface at 0% CPU between
//!                           ticks and opens the fullscreen interactive window
//!                           instantly whenever `upaaod` is launched.
//!   upaaod --window         Force a standalone interactive window directly.
//!   upaaod --screenshot OUT [preview flags...]
//!                           Render a headless PNG screenshot for visual checks.

mod wayland;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use upaaod::assets::CORE_SIZE;
use upaaod::audio::linux::{LinuxAudio, LinuxHaptics};
use upaaod::game::Game;
use upaaod::hud::{FriendsTab, Overlay, PetsTab, PurchaseItem, TextInputKind, Viewport, WardrobeTab};
use upaaod::save;
use upaaod::scene::{Room, Weather};
use wayland::{Client, Event};

const FPS: u64 = 60;
const DEFAULT_WIN_W: usize = 480;
const DEFAULT_WIN_H: usize = 960;

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: i64,
    zone: *const u8,
}

unsafe extern "C" {
    fn clock_gettime(clock: i32, ts: *mut Timespec) -> i32;
    fn tzset();
    fn localtime_r(time: *const i64, tm: *mut Tm) -> *mut Tm;
}

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_shutdown_signal(_sig: i32) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_handlers() {
    const SIGHUP: i32 = 1;
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;

    // Userspace POSIX `struct sigaction` layout shared by Linux glibc and musl on x86_64/aarch64.
    #[repr(C)]
    struct SigAction {
        sa_handler: extern "C" fn(i32),
        sa_mask: [usize; 128 / std::mem::size_of::<usize>()],
        sa_flags: i32,
        sa_restorer: Option<extern "C" fn()>,
    }

    unsafe extern "C" {
        fn sigaction(signum: i32, act: *const SigAction, oldact: *mut SigAction) -> i32;
    }

    let act = SigAction {
        sa_handler: handle_shutdown_signal,
        sa_mask: [0; 128 / std::mem::size_of::<usize>()],
        sa_flags: 0,
        sa_restorer: None,
    };
    for sig in [SIGTERM, SIGINT, SIGHUP] {
        unsafe {
            sigaction(sig, &act, std::ptr::null_mut());
        }
    }
}

#[cfg(not(unix))]
fn install_signal_handlers() {}

fn refresh_timezone_if_due() {
    static LAST_TZSET: Mutex<Option<Instant>> = Mutex::new(None);
    if let Ok(mut guard) = LAST_TZSET.lock()
        && guard.is_none_or(|t| t.elapsed() >= Duration::from_secs(60))
    {
        unsafe {
            tzset();
        }
        *guard = Some(Instant::now());
    }
}

fn local_seconds(t: u64) -> u32 {
    refresh_timezone_if_due();
    let mut tm = Tm {
        sec: 0,
        min: 0,
        hour: 0,
        mday: 0,
        mon: 0,
        year: 0,
        wday: 0,
        yday: 0,
        isdst: 0,
        gmtoff: 0,
        zone: std::ptr::null(),
    };
    let t = t as i64;
    unsafe {
        localtime_r(&t, &mut tm);
    }
    (tm.hour * 3600 + tm.min * 60 + tm.sec) as u32
}

fn boot_micros() -> u64 {
    const CLOCK_BOOTTIME: i32 = 7;
    let mut ts = Timespec { sec: 0, nsec: 0 };
    unsafe { clock_gettime(CLOCK_BOOTTIME, &mut ts) };
    ts.sec as u64 * 1_000_000 + ts.nsec as u64 / 1_000
}

fn make_seed() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.subsec_nanos()) ^ std::process::id()
}

struct World {
    game: Game,
    start: u64,
    frame: u64,
    pace: u64,
    aod_buf: Vec<u32>,
    aod_sent: Vec<u32>,
    win_buf: Vec<u32>,
}

impl World {
    fn new(first_pet: u32, pace: u64) -> Self {
        let local = local_seconds(save::unix_now());
        let game = Game::new(first_pet, local, make_seed());
        let aod_len = (CORE_SIZE * CORE_SIZE) as usize;
        World {
            game,
            start: boot_micros(),
            frame: 0,
            pace,
            aod_buf: vec![0u32; aod_len],
            aod_sent: Vec::new(),
            win_buf: Vec::new(),
        }
    }

    fn catch_up(&mut self, at: u64, interactive: bool) -> u64 {
        self.catch_up_with_local(at, local_seconds(save::unix_now()), interactive)
    }

    fn catch_up_with_local(&mut self, at: u64, local_secs: u32, interactive: bool) -> u64 {
        const MINUTE_US: u64 = 60_000_000;
        const AWAY_GAP_US: u64 = 2 * MINUTE_US;

        let pace = self.pace.max(1);
        let fps_pace = u128::from(FPS).saturating_mul(u128::from(pace));
        let frame_at = |f: u64| -> u64 {
            ((u128::from(f) * 1_000_000) / fps_pace).min(u64::MAX as u128) as u64
        };
        let frame_for = |us: u64| -> u64 {
            ((u128::from(us) * fps_pace) / 1_000_000).min(u64::MAX as u128) as u64
        };

        let mut now = at.saturating_sub(self.start);
        let mut target_frame = frame_for(now);
        let threshold_secs = if interactive { 90 } else { 5 };
        let threshold = FPS.saturating_mul(threshold_secs).saturating_mul(pace);

        if target_frame > self.frame.saturating_add(threshold) {
            let prev_now = frame_at(self.frame);
            let elapsed_us = now.saturating_sub(prev_now);
            if elapsed_us >= AWAY_GAP_US {
                // Anchor `local_secs` at `prev_now` (which equals `self.game.now`) so
                // `Game::away()` rewinds from the true current wall-clock time without
                // double-subtracting `elapsed_us`.
                self.game.set_time_of_day(prev_now, local_secs);
                let away_mins_u64 = elapsed_us / MINUTE_US;
                let away_mins = away_mins_u64.min(u32::MAX as u64) as u32;
                self.game.away(away_mins, make_seed());
                // Shift `start` forward by the exact whole minutes handled by `away()` so
                // `game.tick()` does not double-count them while preserving sub-minute remainders.
                self.start = self.start.saturating_add(away_mins_u64.saturating_mul(MINUTE_US));
                now = at.saturating_sub(self.start);
                target_frame = frame_for(now);
            }
            self.frame = self.frame.max(target_frame.saturating_sub(4));
        }

        self.game.set_time_of_day(now, local_secs);
        let mut ticks = 0u64;
        while frame_at(self.frame + 1) <= now {
            self.frame += 1;
            self.game.tick(frame_at(self.frame));
            ticks += 1;
        }
        ticks
    }

    fn present_aod(&mut self, client: &mut Client, at: u64, base_hint_ms: u32) -> std::io::Result<()> {
        self.catch_up(at, client.has_window());
        let hint = self.game.recommended_aod_hint_ms().max(base_hint_ms);
        let _ = client.set_ambient_hint(hint);
        self.game.render_aod(&mut self.aod_buf);
        if self.aod_buf == self.aod_sent {
            return Ok(());
        }
        client.present_ambient(&self.aod_buf)?;
        self.aod_sent.clear();
        self.aod_sent.extend_from_slice(&self.aod_buf);
        Ok(())
    }

    fn present_window(&mut self, client: &mut Client, at: u64) -> std::io::Result<()> {
        self.catch_up(at, true);
        let (w, h) = client.window_size();
        let vp = Viewport::compute(w, h);
        let needed = (vp.win_w * vp.win_h) as usize;
        if self.win_buf.len() != needed {
            self.win_buf.resize(needed, 0);
        }
        self.game.render_app(vp, &mut self.win_buf);
        client.present_window(&self.win_buf)
    }
}

fn usage() -> ! {
    eprintln!(
        "usage: upaaod [--daemon | --window] [--fullscreen] [--hint SECONDS] [--pace N] [--pet N]\n       upaaod --screenshot FILE [--aod] [--day|--sunset|--night|--dark] [--rain|--snow] [--theme 0..5] [--hat 0..11] [--prop 0..4] [--prop-right 0..4] [--wall-decor 0..4] [--treats|--treats2|--games|--toys|--care|--wardrobe|--hats2|--rooms|--rooms2|--decor|--decor-wall|--confirm-buy KIND:IDX|--diary|--quests|--rename|--join-code|--catch|--melody|--battle|--friends|--playdate|--shooting-star]"
    );
    std::process::exit(2);
}

fn main() {
    let mut daemon = false;
    let mut force_window = false;
    let mut fullscreen = false;
    let mut hint = Duration::from_secs(1);
    let mut pace = 1u64;
    let mut first_pet = 4u32;
    let mut screenshot: Option<String> = None;
    let mut shot_aod = false;
    let mut shot_room: Option<Room> = None;
    let mut shot_sunset = false;
    let mut shot_weather: Option<Weather> = None;
    let mut shot_theme: Option<u8> = None;
    let mut shot_hat: Option<u8> = None;
    let mut shot_prop: Option<u8> = None;
    let mut shot_prop_right: Option<u8> = None;
    let mut shot_wall_decor: Option<u8> = None;
    let mut shot_bite: Option<(usize, u8)> = None;
    let mut shot_overlay: Option<Overlay> = None;
    let mut shot_text: Option<(TextInputKind, String)> = None;
    let mut shot_game: Option<u8> = None;
    let mut shot_playdate = false;
    let mut shot_shooting_star = false;
    let mut shot_toy: Option<usize> = None;
    let mut shot_confirm_buy: Option<PurchaseItem> = None;

    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| usage());
        match a.as_str() {
            "--daemon" => daemon = true,
            "--window" => force_window = true,
            "--fullscreen" => fullscreen = true,
            "--hint" => {
                let s: f64 = val().parse().ok().filter(|v| *v >= 0.0).unwrap_or_else(|| usage());
                hint = Duration::from_secs_f64(s);
            }
            "--pace" => pace = val().parse().ok().filter(|v| *v > 0).unwrap_or_else(|| usage()),
            "--pet" => first_pet = val().parse().unwrap_or_else(|_| usage()),
            "--screenshot" => screenshot = Some(val()),
            "--aod" => shot_aod = true,
            "--day" => shot_room = Some(Room::Day),
            "--sunset" => {
                shot_room = Some(Room::Day);
                shot_sunset = true;
            }
            "--night" => shot_room = Some(Room::Evening),
            "--dark" => shot_room = Some(Room::Dark),
            "--rain" => shot_weather = Some(Weather::Rain),
            "--snow" => shot_weather = Some(Weather::Snow),
            "--theme" => shot_theme = Some(val().parse().unwrap_or_else(|_| usage())),
            "--hat" => shot_hat = Some(val().parse().unwrap_or_else(|_| usage())),
            "--prop" => shot_prop = Some(val().parse().unwrap_or_else(|_| usage())),
            "--prop-right" => shot_prop_right = Some(val().parse().unwrap_or_else(|_| usage())),
            "--wall-decor" => shot_wall_decor = Some(val().parse().unwrap_or_else(|_| usage())),
            "--bite" => {
                let spec = val();
                let (t, b) = spec.split_once(':').unwrap_or_else(|| usage());
                shot_bite = Some((t.parse().unwrap_or_else(|_| usage()), b.parse().unwrap_or_else(|_| usage())));
            }
            "--adopt" => shot_overlay = Some(Overlay::Pets { browsing: first_pet as usize, first_time: false, tab: PetsTab::Pets, page: 0 }),
            "--diary" => shot_overlay = Some(Overlay::Pets { browsing: first_pet as usize, first_time: false, tab: PetsTab::Diary, page: 0 }),
            "--quests" => shot_overlay = Some(Overlay::Pets { browsing: first_pet as usize, first_time: false, tab: PetsTab::Quests, page: 0 }),
            "--vote" => shot_overlay = Some(Overlay::Pets { browsing: first_pet as usize, first_time: false, tab: PetsTab::Vote, page: 0 }),
            "--treats" => shot_overlay = Some(Overlay::Treats { page: 0 }),
            "--treats2" => shot_overlay = Some(Overlay::Treats { page: 1 }),
            "--games" => shot_overlay = Some(Overlay::Games),
            "--toys" => shot_overlay = Some(Overlay::Toys),
            "--toy-play" => shot_toy = Some(val().parse().unwrap_or_else(|_| usage())),
            "--care" => shot_overlay = Some(Overlay::Care),
            "--wardrobe" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 }),
            "--hats2" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 1 }),
            "--rooms" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: 0 }),
            "--rooms2" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: 1 }),
            "--decor" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 0 }),
            "--decor-wall" => shot_overlay = Some(Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 2 }),
            "--rename" => shot_text = Some((TextInputKind::RenamePet, "MOCHI".to_owned())),
            "--join-code" => shot_text = Some((TextInputKind::JoinRoomCode, "U3DU".to_owned())),
            "--catch" => shot_game = Some(1),
            "--melody" => shot_game = Some(2),
            "--battle" => shot_game = Some(3),
            "--friends" => shot_overlay = Some(Overlay::Friends { tab: FriendsTab::Nearby, page: 0 }),
            "--friends-gift" => {
                shot_overlay = Some(Overlay::Friends { tab: FriendsTab::Gift, page: 0 });
                shot_playdate = true;
            }
            "--friends-cards" => {
                shot_overlay = Some(Overlay::Friends { tab: FriendsTab::Card, page: 0 });
                shot_playdate = true;
            }
            "--playdate" => shot_playdate = true,
            "--shooting-star" => shot_shooting_star = true,
            "--confirm-buy" => {
                let spec = val();
                let (kind, idx_s) = spec.split_once(':').unwrap_or_else(|| usage());
                let idx: usize = idx_s.parse().unwrap_or_else(|_| usage());
                shot_confirm_buy = Some(match kind {
                    "hat" => PurchaseItem::Hat(idx),
                    "room" => PurchaseItem::Room(idx),
                    "prop-left" => PurchaseItem::Prop { idx, right: false },
                    "prop-right" => PurchaseItem::Prop { idx, right: true },
                    "wall" => PurchaseItem::WallDecor(idx),
                    "toy" => PurchaseItem::Toy(idx),
                    _ => usage(),
                });
            }
            "-h" | "--help" => usage(),
            _ => usage(),
        }
    }

    if let Some(path) = screenshot {
        render_screenshot(
            &path,
            first_pet,
            shot_aod,
            shot_room,
            shot_sunset,
            shot_weather,
            shot_theme,
            shot_hat,
            shot_prop,
            shot_prop_right,
            shot_wall_decor,
            shot_bite,
            shot_overlay,
            shot_text,
            shot_game,
            shot_playdate,
            shot_shooting_star,
            shot_toy,
            shot_confirm_buy,
        );
        return;
    }

    if !daemon && !force_window && wayland::try_signal_daemon("open") {
        return;
    }

    let mut world = World::new(first_pet, pace);
    if let Err(e) = run(&mut world, daemon, fullscreen, hint) {
        eprintln!("upaaod: {e}");
        std::process::exit(1);
    }
}

/// Non-blocking session D-Bus weather reader for `org.denialwm.Weather1`
/// (never auto-activates `weatherd` if inactive).
fn spawn_weather_probe(tx: mpsc::Sender<Weather>) {
    let _ = std::thread::Builder::new().name("upaaod-weather".into()).spawn(move || {
        let out = std::process::Command::new("busctl")
            .args([
                "--user",
                "--auto-start=no",
                "get-property",
                "org.denialwm.Weather",
                "/org/denialwm/Weather",
                "org.denialwm.Weather1",
                "Condition",
            ])
            .output();
        if let Ok(o) = out
            && o.status.success()
        {
            let s = String::from_utf8_lossy(&o.stdout).to_ascii_lowercase();
            let w = if s.contains("snow") {
                Weather::Snow
            } else if s.contains("rain") || s.contains("drizzle") || s.contains("storm") {
                Weather::Rain
            } else if s.contains("clear") || s.contains("cloud") || s.contains("fog") {
                Weather::Clear
            } else {
                return;
            };
            let _ = tx.send(w);
        }
    });
}

fn run(world: &mut World, daemon: bool, fullscreen: bool, hint: Duration) -> std::io::Result<()> {
    install_signal_handlers();
    let mut client = Client::connect(daemon)?;
    let hint_ms = hint.as_millis().min(u32::MAX as u128) as u32;

    let mut audio = LinuxAudio::new();
    let haptics = LinuxHaptics::new();
    let (weather_tx, weather_rx) = mpsc::channel::<Weather>();
    let mut last_weather_poll: Option<Instant> = None;

    let has_aod = client.start_ambient(CORE_SIZE as usize, CORE_SIZE as usize, hint_ms)?;
    if daemon && !has_aod {
        eprintln!("upaaod: compositor has no denial_ambient_v1; daemon listening for window launches only");
    }

    if !daemon {
        client.open_window(DEFAULT_WIN_W, DEFAULT_WIN_H, fullscreen)?;
        if !world.game.is_muted() {
            audio.start();
        }
    }

    let mut events = Vec::with_capacity(32);
    let loop_res: std::io::Result<()> = (|| {
        loop {
            if SHUTDOWN.load(Ordering::Acquire) {
                return Ok(());
            }
            let timeout = if client.has_window() { 16 } else { -1 };
            events.clear();
            client.poll_events(timeout, &mut events)?;
            if SHUTDOWN.load(Ordering::Acquire) {
                return Ok(());
            }

            if client.has_window()
                && world.game.state.auto_weather
                && last_weather_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(300))
            {
                last_weather_poll = Some(Instant::now());
                spawn_weather_probe(weather_tx.clone());
            }
            while let Ok(w) = weather_rx.try_recv() {
                world.game.apply_external_weather(w);
            }

            let mut draw_window = false;
            for ev in events.drain(..) {
                match ev {
                    Event::AmbientReady => {
                        world.present_aod(&mut client, boot_micros(), hint_ms)?;
                    }
                    Event::AmbientInterval(interval) => {
                        let ms = interval.as_millis().min(u32::MAX as u128) as u32;
                        world.game.set_aod_interval_ms(ms);
                        eprintln!("upaaod: AOD granted interval {interval:?}");
                    }
                    Event::AmbientFrame { show } => {
                        world.present_aod(&mut client, show.as_micros() as u64, hint_ms)?;
                    }
                    Event::WindowConfigure | Event::WindowFrame => {
                        draw_window = true;
                    }
                    Event::WindowClose => {
                        audio.stop();
                        world.game.pause_multiplayer();
                        world.game.save_now();
                        client.close_window()?;
                        if client.has_ambient() {
                            world.present_aod(&mut client, boot_micros(), hint_ms)?;
                        }
                        if !daemon {
                            return Ok(());
                        }
                    }
                    Event::PointerDown { x, y } => {
                        let (w, h) = client.window_size();
                        world.game.pointer_down(Viewport::compute(w, h), x, y);
                    }
                    Event::PointerMove { x, y } => {
                        let (w, h) = client.window_size();
                        world.game.pointer_move(Viewport::compute(w, h), x, y);
                    }
                    Event::PointerUp { x, y } => {
                        let (w, h) = client.window_size();
                        world.game.pointer_up(Viewport::compute(w, h), x, y);
                    }
                    Event::KeyPress(key) => {
                        world.game.key_press(key);
                    }
                    Event::IpcOpen => {
                        if !client.has_window() {
                            client.open_window(DEFAULT_WIN_W, DEFAULT_WIN_H, fullscreen)?;
                            if !world.game.is_muted() {
                                audio.start();
                            }
                        }
                    }
                    Event::IpcClose => {
                        if client.has_window() {
                            audio.stop();
                            world.game.pause_multiplayer();
                            world.game.save_now();
                            client.close_window()?;
                            if client.has_ambient() {
                                world.present_aod(&mut client, boot_micros(), hint_ms)?;
                            }
                        }
                    }
                }
            }

            if client.has_window() {
                if world.game.is_muted() {
                    audio.set_muted(true);
                } else {
                    audio.start();
                    audio.set_muted(false);
                }
                audio.set_rain(world.game.is_raining());
                for cue in world.game.drain_sounds() {
                    audio.play(cue);
                }
                if let Some(hc) = world.game.take_haptic() {
                    haptics.trigger(hc);
                }
                if draw_window || client.window_frame_ready() {
                    world.present_window(&mut client, boot_micros())?;
                }
            } else {
                let _ = world.game.drain_sounds();
                let _ = world.game.take_haptic();
            }
        }
    })();

    audio.stop();
    world.game.pause_multiplayer();
    world.game.save_now();
    let _ = client.close_window();
    client.cleanup_ipc();
    if SHUTDOWN.load(Ordering::Acquire) {
        return Ok(());
    }
    loop_res
}

#[allow(clippy::too_many_arguments)]
fn render_screenshot(
    path: &str,
    pet_idx: u32,
    aod: bool,
    room: Option<Room>,
    sunset: bool,
    weather: Option<Weather>,
    theme: Option<u8>,
    hat: Option<u8>,
    prop: Option<u8>,
    prop_right: Option<u8>,
    wall_decor: Option<u8>,
    bite: Option<(usize, u8)>,
    overlay: Option<Overlay>,
    text_input: Option<(TextInputKind, String)>,
    start_game: Option<u8>,
    playdate: bool,
    shooting_star: bool,
    toy_play: Option<usize>,
    confirm_buy: Option<PurchaseItem>,
) {
    let mut game = Game::new_ephemeral(pet_idx, 13 * 3600 + 45 * 60, 42);
    game.seed_demo_data();
    game.force_preview(
        Some(pet_idx),
        room.or(Some(Room::Day)),
        weather.or(Some(Weather::Clear)),
        theme,
        hat,
        prop,
        sunset,
        overlay,
        start_game,
        42,
    );
    game.force_decor_preview(prop_right, wall_decor);
    if let Some((kind, ref s)) = text_input {
        game.force_text_input_preview(kind, s);
    }
    if let Some((treat_idx, bites)) = bite {
        game.force_bite_preview(treat_idx, bites);
    }
    if playdate {
        game.force_playdate_preview((pet_idx as usize + 11) % upaaod::sprite::CREATURES.len(), 10);
    }
    if shooting_star {
        game.force_shooting_star_preview();
    }
    if let Some(toy_idx) = toy_play {
        game.force_toy_preview(toy_idx);
    }
    if let Some(item) = confirm_buy {
        game.force_purchase_preview(item, None);
    }
    let ticks = if bite.is_some() || toy_play.is_some() || confirm_buy.is_some() { 2 } else if shooting_star { 14 } else if start_game.is_some() { 95 } else { 30 };
    for i in 1..=ticks {
        game.tick(i * 1_000_000 / FPS);
    }

    if aod {
        let w = CORE_SIZE as usize;
        let h = CORE_SIZE as usize;
        let mut buf = vec![0u32; w * h];
        game.render_aod(&mut buf);
        write_png(path, w, h, &buf).expect("write PNG");
    } else {
        let vp = Viewport::compute(480, 1066);
        let mut buf = vec![0u32; (vp.win_w * vp.win_h) as usize];
        game.render_app(vp, &mut buf);
        write_png(path, vp.win_w as usize, vp.win_h as usize, &buf).expect("write PNG");
    }
    eprintln!("upaaod: wrote screenshot {path}");
}

fn write_png(path: &str, w: usize, h: usize, xrgb: &[u32]) -> std::io::Result<()> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    fn adler32(data: &[u8]) -> u32 {
        let (mut a, mut b) = (1u32, 0u32);
        for &byte in data {
            a = (a + byte as u32) % 65521;
            b = (b + a) % 65521;
        }
        (b << 16) | a
    }
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let c = xrgb[y * w + x];
            raw.push(((c >> 16) & 0xFF) as u8);
            raw.push(((c >> 8) & 0xFF) as u8);
            raw.push((c & 0xFF) as u8);
        }
    }

    let mut zlib = Vec::with_capacity(raw.len() + raw.len() / 65535 * 5 + 16);
    zlib.push(0x78);
    zlib.push(0x01);
    let mut off = 0;
    while off < raw.len() {
        let len = (raw.len() - off).min(65535);
        let last = off + len == raw.len();
        zlib.push(if last { 1 } else { 0 });
        zlib.extend_from_slice(&(len as u16).to_le_bytes());
        zlib.extend_from_slice(&(!(len as u16)).to_le_bytes());
        zlib.extend_from_slice(&raw[off..off + len]);
        off += len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut png, b"IHDR", &ihdr);
    chunk(&mut png, b"IDAT", &zlib);
    chunk(&mut png, b"IEND", &[]);
    std::fs::write(path, png)
}

#[cfg(test)]
mod tests {
    use super::*;
    use upaaod::{assets, minigame, pet, sprite};

    #[test]
    fn save_v1_legacy_and_v2_roundtrip() {
        // Legacy ESP32/v1 single-line save parses cleanly
        let (v1, ts) = save::parse("4 700 600 800 0 120 1700000000").expect("v1 parse");
        assert_eq!(v1.pet, 4);
        assert_eq!(v1.hunger, 700);
        assert_eq!(ts, Some(1700000000));

        // Full v3 save with pantry, 11 hats, 6 themes, 4 floor props, quests, streaks, and diary roundtrips cleanly
        let mut s = save::State::fresh(2);
        s.coins = 315;
        s.pantry = [0, 3, 2, 1, 0, 4, 1, 2, 1];
        s.hat = 10;
        s.unlocked_hats = 0b0100_0010_0001;
        s.theme = 5;
        s.unlocked_themes = 0b0010_0011;
        s.prop = 4;
        s.prop_right = 3;
        s.unlocked_props = 0b0001_1111;
        s.wall_decor = 3;
        s.unlocked_wall_decors = 0b0001_1111;
        s.unlocked_toys = 0b0010_0101;
        s.nickname = "PIPPIN".to_owned();
        s.plant_water_day = 20500;
        s.plant_stage = 2;
        s.muted = true;
        s.auto_weather = true;
        s.night_visits = 4;
        s.day_visits = 2;
        s.ball_plays = 9;
        s.guest_species = vec![15, 7, 14];
        s.relay_endpoint = "127.0.0.1:41826".to_owned();
        s.streak_days = 6;
        s.last_visit_day = 20500;
        s.quest_day = 20500;
        s.quest_ids = [0, 2, 4];
        s.quest_prog = [5, 3, 1];
        s.quest_done = 0b001;
        s.best_catch = 240;
        s.best_melody = 5;
        s.battle_xp = 135;
        s.battle_wins = 7;
        s.log_diary(14 * 3600 + 30 * 60, "SUNBATHED IN A WARM BEAM");
        let text = save::serialize(&s, 1797000000);
        let (s2, ts2) = save::parse(&text).expect("v3 parse");
        assert_eq!(s2, s);
        assert_eq!(ts2, Some(1797000000));
    }

    #[test]
    fn daily_streak_and_quests_award_coins_and_sweep() {
        let mut s = save::State::fresh(3);
        let start_coins = s.coins;
        assert!(s.refresh_daily(100).is_none()); // First visit initializes day
        let (days, bonus) = s.refresh_daily(101).expect("consecutive day streak");
        assert_eq!(days, 2);
        assert_eq!(bonus, 14);
        assert_eq!(s.coins, start_coins + 14);

        // Complete all 3 active quests and verify sweep bonus
        let q0 = s.quest_ids[0];
        let q1 = s.quest_ids[1];
        let q2 = s.quest_ids[2];
        let (_, sweep0) = s.advance_quest(q0, 999, true).expect("q0 done");
        assert!(!sweep0);
        let (_, sweep1) = s.advance_quest(q1, 999, true).expect("q1 done");
        assert!(!sweep1);
        let (_, sweep2) = s.advance_quest(q2, 999, true).expect("q2 sweep");
        assert!(sweep2);
        assert_eq!(s.quest_done, 0b111);
    }

    #[test]
    fn brush_and_pet_cooldowns_back_off_and_decay() {
        let mut s = save::State::fresh(0);
        let t0 = 1_700_000_000;
        assert_eq!(s.try_brush_reward(t0), Ok(90));
        assert!(s.try_brush_reward(t0 + 10).is_err());
        assert_eq!(s.try_brush_reward(t0 + 90), Ok(180));
        assert!(s.try_brush_reward(t0 + 200).is_err());
        // After long calm time, heat decays back down
        assert_eq!(s.try_brush_reward(t0 + 2000), Ok(90));

        // Petting backoff: 15s -> 35s -> 75s and coins taper to 0
        assert_eq!(s.try_pet_reward(t0), Ok((3, 1, 15)));
        assert!(s.try_pet_reward(t0 + 5).is_err());
        assert_eq!(s.try_pet_reward(t0 + 15), Ok((2, 1, 35)));
        assert_eq!(s.try_pet_reward(t0 + 50), Ok((2, 0, 75)));
    }

    #[test]
    fn opening_hats_menu_does_not_wake_sleeping_pet() {
        let mut g = Game::new_ephemeral(4, 23 * 3600, 42);
        g.force_preview(
            Some(4),
            Some(Room::Dark),
            Some(Weather::Clear),
            Some(3),
            Some(0),
            None,
            false,
            None,
            None,
            42,
        );
        assert!(g.state.asleep);
        // Simulate pressing dock key '4' (Style / Hats menu)
        g.key_press(5);
        assert!(matches!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Hats, .. }));
        assert!(g.state.asleep, "opening hats menu must not wake sleeping pet");
    }

    #[test]
    fn floor_tap_does_not_interrupt_eating() {
        let mut g = Game::new_ephemeral(4, 13 * 3600, 42);
        g.force_preview(Some(4), Some(Room::Day), Some(Weather::Clear), Some(0), None, None, false, None, None, 42);
        g.force_bite_preview(0, 1);
        assert!(g.is_eating());
        let vp = Viewport::compute(480, 960);
        // Tap on the open floor on the opposite side of the room
        g.pointer_down(vp, 360.0, 660.0);
        g.pointer_up(vp, 360.0, 660.0);
        // Pet must remain focused on eating its meal rather than walking away
        assert!(g.is_eating());
    }

    #[test]
    fn viewport_maps_portrait_and_landscape_cleanly() {
        let vp_phone = Viewport::compute(1080, 2400);
        assert_eq!(vp_phone.dst_x, 0);
        assert_eq!(vp_phone.dst_w, 1080);
        assert!((530..=536).contains(&vp_phone.vis_h));
        let mid = vp_phone.to_room(540.0, 1200.0).expect("center maps");
        assert!((118..=122).contains(&mid.0));

        let vp_land = Viewport::compute(1280, 720);
        assert!(vp_land.dst_x > 0);
        assert!(vp_land.to_room(10.0, 360.0).is_none());
        assert!(vp_land.to_room(640.0, 360.0).is_some());
    }

    #[test]
    fn diary_deduplicates_and_caps_length() {
        let mut s = save::State::fresh(0);
        s.log_diary(3600, "PLAYED SHADOW PUPPETS");
        s.log_diary(3660, "PLAYED SHADOW PUPPETS");
        assert_eq!(s.diary.len(), 1);
        for i in 0..30 {
            s.log_diary(3600 + i * 60, format!("EVENT {i}"));
        }
        assert_eq!(s.diary.len(), save::MAX_DIARY);
    }

    #[test]
    fn daily_plant_watering_grows_and_harvests_treat() {
        let mut s = save::State::fresh(4);
        assert_eq!(s.plant_stage, 0);
        assert_eq!(s.water_plant(100), Ok(None));
        assert_eq!(s.plant_stage, 1);
        assert!(s.water_plant(100).is_err(), "cannot water twice on the same day");
        assert_eq!(s.water_plant(101), Ok(None));
        assert_eq!(s.plant_stage, 2);
        assert_eq!(s.water_plant(102), Ok(None));
        assert_eq!(s.plant_stage, 3);
        let before_tarts = s.pantry[1] + s.pantry[4];
        let harvest = s.water_plant(103).expect("stage 3 harvests treat");
        assert!(harvest.is_some());
        assert_eq!(s.pantry[1] + s.pantry[4], before_tarts + 1);
        assert_eq!(s.plant_stage, 1);
    }

    #[test]
    fn lunar_phase_and_season_helpers_behave_cleanly() {
        // Known New Moon epoch (2000-01-06 18:14 UTC) -> phase near 0
        let new_m = upaaod::light::lunar_phase_256(947_182_440);
        assert!(new_m <= 2 || new_m >= 254, "expected new moon, got {new_m}");
        // ~14.76 days later -> Full Moon near 128
        let full_m = upaaod::light::lunar_phase_256(947_182_440 + 1_275_721);
        assert!((124..=132).contains(&full_m), "expected full moon, got {full_m}");

        assert_eq!(upaaod::scene::season_from_unix(1_712_000_000), upaaod::scene::Season::Spring); // Apr 2024
        assert_eq!(upaaod::scene::season_from_unix(1_728_500_000), upaaod::scene::Season::Autumn); // Oct 2024
    }

    #[test]
    fn aod_core_matches_app_lighting_and_shadows() {
        let mut g = Game::new_ephemeral(16, 22 * 3600, 99);
        g.state.hunger = 800;
        g.force_preview(Some(16), Some(Room::Evening), Some(Weather::Snow), Some(0), Some(1), Some(0), false, None, None, 99);
        let mut aod = vec![0u32; (CORE_SIZE * CORE_SIZE) as usize];
        g.render_aod(&mut aod);

        let vp = Viewport::compute(240, 560);
        let mut app = vec![0u32; (240 * 560) as usize];
        let (vis_h, _) = g.render_app_unscaled(vp, &mut app);
        assert_eq!(vis_h, 560);

        // Core room region in AOD must match the full app's lamp illumination and shadows
        // without radial vignette dimming or inverted floor shadows (ignoring bottom-left HUD/popups).
        let core_start = (assets::CORE_Y * assets::ROOM_W) as usize;
        let app_core = &app[core_start..core_start + aod.len()];
        assert_eq!(aod[8 * 240 + 8], app_core[8 * 240 + 8], "top-left wall must match full app");
        assert_eq!(aod[230 * 240 + 24], app_core[230 * 240 + 24], "bottom-left floor shadow must match full app");
        assert_eq!(aod[150 * 240 + 190], app_core[150 * 240 + 190], "lamp wall glow must match full app");
    }

    #[test]
    fn toy_box_purchase_and_autonomous_play_work() {
        let mut g = Game::new_ephemeral(16, 14 * 3600, 77);
        g.state.coins = 100;
        assert_eq!(g.state.unlocked_toys, 0);
        assert!(g.active_toy().is_none());

        // Buying Rubber Ducky deducts 20 coins, unlocks bit 0, and brings it out on the floor
        assert!(g.buy_or_play_toy(0));
        assert_eq!(g.state.coins, 80);
        assert_eq!(g.state.unlocked_toys, 0b0000_0001);
        assert_eq!(g.active_toy(), Some(0));

        // Rendering both App and AOD with an active floor toy succeeds cleanly
        let mut aod = vec![0u32; (CORE_SIZE * CORE_SIZE) as usize];
        g.render_aod(&mut aod);
        let vp = Viewport::compute(480, 1066);
        let mut app = vec![0u32; (vp.win_w * vp.win_h) as usize];
        g.render_app(vp, &mut app);

        // After finishing current plan, pet autonomously brings out an owned toy over time
        let mut g2 = Game::new_ephemeral(16, 14 * 3600, 123);
        g2.state.unlocked_toys = 0b0000_0101; // Ducky & Train owned
        let mut saw_owned_toy = false;
        for step in 1..=25_000u64 {
            g2.tick(step * 1_000_000 / FPS);
            if let Some(t) = g2.active_toy() {
                assert!((g2.state.unlocked_toys & (1 << t)) != 0, "pet must only play with owned toys");
                saw_owned_toy = true;
                break;
            }
        }
        assert!(saw_owned_toy, "pet should autonomously decide to play with a bought toy");
    }

    #[test]
    fn nickname_and_widget_quick_actions_work() {
        let mut g = Game::new_ephemeral(4, 13 * 3600, 12);
        g.state.hunger = 400;
        g.state.happy = 400;
        g.widget_quick_pet();
        assert!(g.state.happy > 400);
        g.widget_quick_snack();
        assert!(g.state.hunger > 400);

        // Open rename keypad and type "MOCHI"
        g.force_text_input_preview(TextInputKind::RenamePet, "");
        for key in [50u32, 24, 46, 35, 23] {
            g.key_press(key);
        }
        g.key_press(28); // Enter
        assert_eq!(g.state.display_name(), "MOCHI");
    }

    #[test]
    fn star_catch_and_melody_tick_without_panic() {
        let mut rng = pet::Rng::new(12345);
        let mut sc = minigame::StarCatch::new();
        for _ in 0..1600 {
            let (_, _, done) = sc.tick(120, assets::CORE_Y + 214, &mut rng);
            if done.is_some() {
                break;
            }
        }
        assert!(sc.finished);

        let mut mel = minigame::MelodyOrbs::new(&mut rng);
        for _ in 0..200 {
            let _ = mel.tick(&mut rng);
        }
    }

    #[test]
    fn species_table_matches_creatures_and_treats() {
        assert_eq!(sprite::SPECIES.len(), sprite::CREATURES.len());
        assert_eq!(sprite::SPECIES.len(), 29);
        for sp in &sprite::SPECIES {
            assert!(sp.favorite_treat < sprite::TREATS.len(), "bad favorite treat for {}", sp.name);
        }
    }

    #[test]
    fn multiplayer_starts_on_friends_and_stops_cleanly_for_aod() {
        let mut g = Game::new_ephemeral(4, 13 * 3600, 77);
        g.force_preview(Some(4), Some(Room::Day), Some(Weather::Clear), Some(0), None, None, false, None, None, 77);
        assert!(!g.is_multiplayer_active(), "LAN must be off by default for 0% CPU AOD");
        // Key 'F' (33) opens the Friends drawer and enables LAN discovery
        g.key_press(33);
        assert!(matches!(g.overlay, Overlay::Friends { tab: FriendsTab::Nearby, .. }));
        assert!(g.is_multiplayer_active());
        // Closing window to AOD shuts down sockets immediately
        g.pause_multiplayer();
        assert!(!g.is_multiplayer_active());
        assert_eq!(g.overlay, Overlay::None);
    }

    fn click_room(g: &mut Game, vp: Viewport, rx: i32, ry: i32) {
        let wx = vp.dst_x as f64 + (rx as f64 + 0.5) * vp.dst_w as f64 / assets::ROOM_W as f64;
        let wy = ((ry - vp.view_y0) as f64 + 0.5) * vp.win_h as f64 / vp.vis_h as f64;
        g.pointer_down(vp, wx, wy);
        g.pointer_up(vp, wx, wy);
    }

    fn click_rect(g: &mut Game, vp: Viewport, r: upaaod::color::Rect) {
        click_room(g, vp, r.x0 + r.w / 2, r.y0 + r.h / 2);
    }

    #[test]
    fn buying_items_and_rooms_requires_confirm_and_supports_preview() {
        let vp = Viewport::compute(480, 1066);
        let mut g = Game::new_ephemeral(4, 13 * 3600, 42);
        g.state.coins = 1000;

        // 1. Hat: tapping unowned hat opens preview + confirm dialog without spending coins.
        g.overlay = Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 };
        let hat_r = upaaod::hud::hat_rects(vp, 0).into_iter().find(|(i, _)| *i == 2).unwrap().1;
        click_rect(&mut g, vp, hat_r);
        assert_eq!(g.state.coins, 1000, "tapping locked hat must not spend coins before confirming");
        assert_eq!(g.state.hat, 0, "preview must not mutate saved equipped hat");
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Hat(2), preview_light: None, peek_orig: false }
        );

        // Cancel reverts back to Hats tab with zero coins spent.
        let (_, _, cancel_r, buy_r, peek_r, light_r) = upaaod::hud::purchase_confirm_rects(vp);
        click_rect(&mut g, vp, cancel_r);
        assert_eq!(g.state.coins, 1000);
        assert_eq!(g.state.unlocked_hats & (1 << 2), 0);
        assert_eq!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 });

        // Re-open hat preview, cycle to next unowned hat (idx 3 = Frog Hat), then confirm purchase!
        click_rect(&mut g, vp, hat_r);
        let (_, next_r, _, _, _, _) = upaaod::hud::purchase_confirm_rects(vp);
        click_rect(&mut g, vp, next_r);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Hat(3), preview_light: None, peek_orig: false }
        );
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, 1000 - sprite::HATS[3].cost);
        assert_ne!(g.state.unlocked_hats & (1 << 3), 0);
        assert_eq!(g.state.hat, 3);
        assert_eq!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 });

        // 2. Room: tapping unowned room previews it live, lighting preview does NOT corrupt AOD or unlock trinkets.
        g.overlay = Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: 0 };
        let coins_before_room = g.state.coins;
        let room_r = upaaod::hud::theme_rects(vp, 0).into_iter().find(|(i, _)| *i == 1).unwrap().1;
        click_rect(&mut g, vp, room_r);
        assert_eq!(g.state.coins, coins_before_room);
        assert_eq!(g.state.theme, 0);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Room(1), preview_light: None, peek_orig: false }
        );

        // Toggle Peek (CURRENT) and cycle preview lighting to Evening -> must not unlock Mini Lantern trinket!
        click_rect(&mut g, vp, peek_r);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Room(1), preview_light: None, peek_orig: true }
        );
        click_rect(&mut g, vp, peek_r);
        click_rect(&mut g, vp, light_r);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm {
                item: PurchaseItem::Room(1),
                preview_light: Some(Room::Evening),
                peek_orig: false,
            }
        );

        // Render both app (preview) and AOD (must stay on actual owned Day Cottage!).
        let mut app_buf = vec![0u32; (vp.win_w * vp.win_h) as usize];
        let mut aod_preview = vec![0u32; (CORE_SIZE * CORE_SIZE) as usize];
        g.render_app(vp, &mut app_buf);
        g.render_aod(&mut aod_preview);
        assert_eq!(g.state.trinkets & (1 << 2), 0, "previewing evening light must not unlock Mini Lantern trinket");

        // Cancel room preview and confirm AOD frame matches real Day Cottage identically.
        click_rect(&mut g, vp, cancel_r);
        assert_eq!(g.state.coins, coins_before_room);
        assert_eq!(g.state.theme, 0);
        let mut aod_after = vec![0u32; (CORE_SIZE * CORE_SIZE) as usize];
        g.render_aod(&mut aod_after);
        assert_eq!(aod_preview[8 * 240 + 8], aod_after[8 * 240 + 8], "AOD must ignore active room preview");

        // Re-tap and confirm buying Room 1 (Sakura Tatami).
        click_rect(&mut g, vp, room_r);
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, coins_before_room - sprite::ROOM_THEMES[1].cost);
        assert_ne!(g.state.unlocked_themes & (1 << 1), 0);
        assert_eq!(g.state.theme, 1);

        // 3. Floor Prop (Right Spot) & Wall Art both require confirmation before purchasing.
        g.overlay = Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 1 };
        let prop_r = upaaod::hud::prop_rects(vp)[4]; // Star Orb
        let coins_before_prop = g.state.coins;
        click_rect(&mut g, vp, prop_r);
        assert_eq!(g.state.coins, coins_before_prop);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm {
                item: PurchaseItem::Prop { idx: 4, right: true },
                preview_light: None,
                peek_orig: false,
            }
        );
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, coins_before_prop - sprite::PROPS[4].cost);
        assert_eq!(g.state.prop_right, 4);
        assert_eq!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 1 });

        g.overlay = Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 2 };
        let wall_r = upaaod::hud::prop_rects(vp)[1]; // Ivy Vines
        let coins_before_wall = g.state.coins;
        click_rect(&mut g, vp, wall_r);
        assert_eq!(g.state.coins, coins_before_wall);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::WallDecor(1), preview_light: None, peek_orig: false }
        );
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, coins_before_wall - sprite::WALL_DECORS[1].cost);
        assert_eq!(g.state.wall_decor, 1);

        // 4. Toy Box: tapping unowned toy previews & confirms; confirming unlocks and brings toy out.
        g.state.coins = 100;
        g.overlay = Overlay::Toys;
        let (toy_cards, _) = upaaod::hud::toy_drawer_rects(vp);
        click_rect(&mut g, vp, toy_cards[0]); // Rubber Ducky (*20)
        assert_eq!(g.state.coins, 100);
        assert_eq!(g.state.unlocked_toys, 0);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Toy(0), preview_light: None, peek_orig: false }
        );
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, 100 - sprite::TOYS[0].cost);
        assert_eq!(g.state.unlocked_toys, 1);
        assert_eq!(g.active_toy(), Some(0));
        assert_eq!(g.overlay, Overlay::None);
    }

    #[test]
    fn unaffordable_items_can_be_previewed_and_food_buys_without_confirm() {
        let vp = Viewport::compute(480, 1066);
        let mut g = Game::new_ephemeral(4, 13 * 3600, 42);
        g.state.coins = 30;

        // Tapping an expensive locked room (Autumn Hearth *560) still lets the user preview it!
        g.overlay = Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: 1 };
        let room5_r = upaaod::hud::theme_rects(vp, 1).into_iter().find(|(i, _)| *i == 5).unwrap().1;
        click_rect(&mut g, vp, room5_r);
        assert_eq!(
            g.overlay,
            Overlay::PurchaseConfirm { item: PurchaseItem::Room(5), preview_light: None, peek_orig: false }
        );
        // Pressing Buy while short on coins must NOT unlock or spend coins.
        let (_, _, cancel_r, buy_r, _, _) = upaaod::hud::purchase_confirm_rects(vp);
        click_rect(&mut g, vp, buy_r);
        assert_eq!(g.state.coins, 30);
        assert_eq!(g.state.unlocked_themes & (1 << 5), 0);
        assert!(matches!(g.overlay, Overlay::PurchaseConfirm { item: PurchaseItem::Room(5), .. }));
        click_rect(&mut g, vp, cancel_r);
        assert_eq!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Rooms, page: 1 });

        // Food / Treats must buy & feed immediately with NO confirm dialog!
        g.state.pantry = [0; 9];
        g.overlay = Overlay::Treats { page: 0 };
        let tart_r = upaaod::hud::treat_rects(vp, 0).into_iter().find(|(i, _)| *i == 1).unwrap().1;
        click_rect(&mut g, vp, tart_r); // Berry Tart (*12)
        assert_eq!(g.state.coins, 30 - sprite::TREATS[1].cost);
        assert!(g.is_eating(), "buying food must immediately feed without a confirm dialog");
        assert_eq!(g.overlay, Overlay::None);
    }

    #[test]
    fn previewing_hat_does_not_wake_sleeping_pet() {
        let vp = Viewport::compute(480, 1066);
        let mut g = Game::new_ephemeral(4, 23 * 3600, 42);
        g.force_preview(
            Some(4),
            Some(Room::Dark),
            Some(Weather::Clear),
            Some(0),
            Some(0),
            None,
            false,
            Some(Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 }),
            None,
            42,
        );
        assert!(g.state.asleep);
        let hat_r = upaaod::hud::hat_rects(vp, 0).into_iter().find(|(i, _)| *i == 6).unwrap().1; // Nightcap
        click_rect(&mut g, vp, hat_r);
        assert!(matches!(g.overlay, Overlay::PurchaseConfirm { item: PurchaseItem::Hat(6), .. }));
        assert!(g.state.asleep, "previewing a hat must not wake a sleeping pet");
    }

    #[test]
    fn ball_game_is_not_interrupted_by_autonomous_toy_play() {
        let mut g = Game::new_ephemeral(4, 13 * 3600, 77);
        g.state.unlocked_toys = 0b0011_1111; // All 6 toys owned
        g.state.energy = 900;
        g.state.hunger = 900;
        g.state.happy = 900;

        // First start playing with a toy so an active toy plan is already queued,
        // then toss the ball to switch into Ball Rally.
        assert!(g.buy_or_play_toy(0));
        assert_eq!(g.active_toy(), Some(0));

        g.key_press(57); // Space -> toss_ball()
        assert!(g.is_ball_game());
        assert!(g.active_toy().is_none());

        // Simulate 4,000 frames (~66 seconds) of active ball play across many walks & bounces.
        // Because the pet keeps bouncing the ball, it must never abort the ball game to pull out a toy.
        let mut ticks_in_ball_game = 0u32;
        for step in 1..=4_000u64 {
            g.tick(step * 1_000_000 / FPS);
            if g.is_ball_game() {
                ticks_in_ball_game += 1;
                assert!(
                    g.active_toy().is_none(),
                    "autonomous toy must never interrupt active ball game (step {step})"
                );
            } else {
                break;
            }
        }
        assert!(
            ticks_in_ball_game >= 1_500,
            "ball game should stay uninterrupted across bounces/walks (lasted {ticks_in_ball_game} ticks)"
        );

        // Also verify that once the ball eventually times out, autonomous life (including toys) resumes cleanly!
        let mut g2 = Game::new_ephemeral(4, 13 * 3600, 91);
        g2.state.unlocked_toys = 0b0011_1111;
        g2.state.energy = 900;
        g2.key_press(57); // toss_ball()
        assert!(g2.is_ball_game());
        // Let the ball stay active for 1,200 ticks while keeping energy topped up
        for step in 1..=1_200u64 {
            g2.tick(step * 1_000_000 / FPS);
            if g2.is_ball_game() {
                assert!(g2.active_toy().is_none());
            }
        }
    }

    #[test]
    fn dream_bubble_tail_points_toward_sleeping_pet() {
        let mut c_right = upaaod::color::Canvas::new(80, 80);
        let bg = c_right.px[0];
        upaaod::scene::draw_dream_bubble(&mut c_right, 20, 10, 0, 0, true);
        // Right-pointing tail dots live at (x + 24, y + 27) and (x + 28, y + 31); left tail spot stays untouched
        assert_ne!(c_right.px[(37 * 80 + 44) as usize], bg);
        assert_ne!(c_right.px[(41 * 80 + 48) as usize], bg);
        assert_eq!(c_right.px[(41 * 80 + 19) as usize], bg);

        let mut c_left = upaaod::color::Canvas::new(80, 80);
        upaaod::scene::draw_dream_bubble(&mut c_left, 20, 10, 0, 0, false);
        // Left-pointing tail dots live at (x + 3, y + 27) and (x - 1, y + 31); right tail spot stays untouched
        assert_ne!(c_left.px[(37 * 80 + 23) as usize], bg);
        assert_ne!(c_left.px[(41 * 80 + 19) as usize], bg);
        assert_eq!(c_left.px[(41 * 80 + 48) as usize], bg);
    }

    #[test]
    fn ball_hit_hop_animation_plays_full_duration() {
        let mut g = Game::new_ephemeral(4, 13 * 3600, 77);
        g.state.energy = 900;
        g.key_press(57); // Space -> toss_ball()
        assert!(g.is_ball_game());

        // Advance until the pet kicks the ball and starts its celebratory hop
        let mut hop_len = 0u32;
        let mut started_hop = false;
        for step in 1..=900u64 {
            g.tick(step * 1_000_000 / FPS);
            if g.is_pet_hopping() {
                started_hop = true;
                hop_len += 1;
            } else if started_hop {
                break;
            }
        }
        assert!(started_hop, "pet should hop when hitting the ball");
        assert!(
            hop_len >= 20,
            "ball hit hop must last its full animation rather than glitching for 1 frame (lasted {hop_len} ticks)"
        );
    }

    #[test]
    fn brush_mode_disables_on_any_other_action() {
        let vp = Viewport::compute(480, 1066);
        let mut g = Game::new_ephemeral(4, 13 * 3600, 42);
        let enable_brush = |g: &mut Game| {
            g.key_press(4); // Dock(2) -> Care tray
            let care = upaaod::hud::care_rects(vp);
            click_rect(g, vp, care[0]); // Brush
            assert!(g.is_brush_mode());
        };

        // Tossing ball disables brush
        enable_brush(&mut g);
        g.key_press(57);
        assert!(!g.is_brush_mode());

        // Toggling lamp disables brush
        enable_brush(&mut g);
        g.key_press(38);
        assert!(!g.is_brush_mode());

        // Care -> Tea disables brush
        enable_brush(&mut g);
        g.key_press(4);
        let care = upaaod::hud::care_rects(vp);
        click_rect(&mut g, vp, care[1]);
        assert!(!g.is_brush_mode());

        // Tapping open floor disables brush
        enable_brush(&mut g);
        click_room(&mut g, vp, 60, assets::CORE_Y + 215);
        assert!(!g.is_brush_mode());

        // Tapping potted plant disables brush
        enable_brush(&mut g);
        click_room(&mut g, vp, 35, assets::CORE_Y + 150);
        assert!(!g.is_brush_mode());

        // Tapping TopCoins disables brush
        enable_brush(&mut g);
        click_room(&mut g, vp, 130, vp.top_hud_y() + 8);
        assert!(!g.is_brush_mode());
    }

    #[test]
    fn window_light_does_not_project_onto_pet_front() {
        let scene = upaaod::scene::Scene::new(0, Room::Day, Weather::Clear, 42, 400, 13 * 3600 + 30 * 60);
        let base = upaaod::color::rgb(40, 32, 48);
        // Every pixel across the pet's front face at midday gets uniform ambient lighting
        // with no bright window-pane/mullion stripe projected over it.
        let left = scene.light(base, 112, assets::CORE_Y + 180, assets::CORE_Y + 202);
        let right = scene.light(base, 128, assets::CORE_Y + 180, assets::CORE_Y + 202);
        assert_eq!(left, base);
        assert_eq!(right, base);
    }

    #[test]
    fn battle_type_effectiveness_and_level_progression() {
        use upaaod::battle::BattleType;
        assert_eq!(BattleType::Solar.effectiveness(BattleType::Lunar), (135, 1));
        assert_eq!(BattleType::Lunar.effectiveness(BattleType::Chime), (135, 1));
        assert_eq!(BattleType::Chime.effectiveness(BattleType::Zippy), (135, 1));
        assert_eq!(BattleType::Zippy.effectiveness(BattleType::Cozy), (135, 1));
        assert_eq!(BattleType::Cozy.effectiveness(BattleType::Solar), (135, 1));
        assert_eq!(BattleType::Lunar.effectiveness(BattleType::Solar), (78, -1));
        assert_eq!(BattleType::Normal.effectiveness(BattleType::Solar), (100, 0));

        let mut s = save::State::fresh(4);
        assert_eq!(s.battle_level_progress(), (1, 0, 40));
        s.battle_xp = 40;
        assert_eq!(s.battle_level_progress(), (2, 0, 60));
        s.battle_xp = 100;
        assert_eq!(s.battle_level_progress(), (3, 0, 80));
        s.battle_xp = 999_999;
        assert_eq!(s.battle_level(), 50);
    }

    #[test]
    fn battle_mode_alternates_turns_until_faint_and_awards_progress() {
        use upaaod::battle::{BattlePhase, battle_rects};

        let vp = Viewport::compute(480, 1066);
        let mut g = Game::new_ephemeral(4, 13 * 3600, 77);
        g.state.energy = 900;
        let coins_before = g.state.coins;
        let xp_before = g.state.battle_xp;

        // Open Play tray via Dock(1) and tap BATTLE (index 2 in 3x2 grid)
        let dock = upaaod::hud::dock_rects(vp);
        click_rect(&mut g, vp, dock[1]);
        assert_eq!(g.overlay, Overlay::Games);
        let games = upaaod::hud::game_rects(vp);
        click_rect(&mut g, vp, games[2]);
        assert!(g.active_battle().is_some(), "tapping BATTLE should enter battle mode");
        assert_ne!(
            g.active_battle().unwrap().enemy.species,
            g.active_battle().unwrap().player.species,
            "rival should be a different species"
        );

        let (run_r, move_rs, rematch_r, _done_r, _box_r) = battle_rects(vp);
        let mut t = 0u64;
        let mut buf = vec![0u32; (vp.win_w * vp.win_h) as usize];
        let mut aod = vec![0u32; (assets::CORE_SIZE * assets::CORE_SIZE) as usize];

        let mut seen_player_action = false;
        let mut seen_enemy_action = false;
        let mut seen_fainting = false;
        let mut player_moves_used = 0u32;

        // Play turns alternating player moves & rival responses until someone faints
        for _ in 0..3_000 {
            t += 1;
            g.tick(t * 1_000_000 / FPS);
            let phase = g.active_battle().expect("still in battle").phase;
            match phase {
                BattlePhase::PlayerChoose => {
                    // Alternate between move 1 (signature elemental) and move 0 (pounce)
                    let idx = if player_moves_used.is_multiple_of(2) { 1 } else { 0 };
                    let pp_before = g.active_battle().unwrap().player.moves[idx].pp;
                    click_rect(&mut g, vp, move_rs[idx]);
                    assert_eq!(g.active_battle().unwrap().player.moves[idx].pp, pp_before - 1);
                    player_moves_used += 1;
                }
                BattlePhase::ActionAnim { actor_is_player: true, .. } => {
                    if !seen_player_action {
                        g.render_app(vp, &mut buf);
                    }
                    seen_player_action = true;
                }
                BattlePhase::ActionAnim { actor_is_player: false, .. } => {
                    seen_enemy_action = true;
                }
                BattlePhase::Fainting { .. } => {
                    if !seen_fainting {
                        g.render_app(vp, &mut buf);
                    }
                    seen_fainting = true;
                }
                BattlePhase::Finished { player_won, .. } => {
                    g.render_app(vp, &mut buf);
                    g.render_aod(&mut aod);
                    assert!(g.state.battle_xp > xp_before, "battle must award EXP");
                    if player_won {
                        assert!(g.state.coins > coins_before, "winning battle must award coins");
                        assert_eq!(g.state.battle_wins, 1);
                    }
                    break;
                }
                _ => {}
            }
        }

        assert!(seen_player_action, "player attack animation should run");
        assert!(seen_enemy_action, "enemy should take a turn in response");
        assert!(seen_fainting, "one combatant should faint to finish the battle");
        assert!(
            matches!(g.active_battle().unwrap().phase, BattlePhase::Finished { .. }),
            "battle should reach Finished state"
        );

        // Tap NEXT FOE to start a fresh battle with restored HP
        click_rect(&mut g, vp, rematch_r);
        let b2 = g.active_battle().expect("rematch starts new battle");
        assert_eq!(b2.player.hp, b2.player.max_hp);
        assert_eq!(b2.enemy.hp, b2.enemy.max_hp);
        assert!(matches!(b2.phase, BattlePhase::Intro(_)));

        // Tap RUN to exit cleanly back to the room
        click_rect(&mut g, vp, run_r);
        assert!(g.active_battle().is_none(), "RUN must exit battle mode");
    }

    #[test]
    fn aod_catch_up_fast_forwards_without_spinning_and_preserves_minutes() {
        let mut world = World {
            game: Game::new_ephemeral(4, 13 * 3600, 42),
            start: 1_000_000,
            frame: 0,
            pace: 1,
            aod_buf: Vec::new(),
            aod_sent: Vec::new(),
            win_buf: Vec::new(),
        };
        let initial_age = world.game.state.age;

        // Four 15-second AOD wakes (= 60s total): each should fast-forward (<= 6 ticks instead of 900)
        // and accurately account for 1 full minute without losing sub-minute time.
        let mut at = world.start;
        for step in 1..=4u64 {
            at += 15_000_000;
            let ticks = world.catch_up(at, false);
            assert!(ticks <= 6, "15s AOD wake #{step} must not spin 900 ticks (ran {ticks})");
        }
        assert_eq!(world.game.state.age, initial_age + 1, "4x15s AOD wakes must advance age by exactly 1 minute");

        // Single 60-second AOD wake: must run <= 6 ticks (instead of 3,600) and advance exactly 1 minute.
        at += 60_000_000;
        let ticks_60s = world.catch_up(at, false);
        assert!(ticks_60s <= 6, "60s AOD wake must not spin 3,600 ticks (ran {ticks_60s})");
        assert_eq!(world.game.state.age, initial_age + 2, "60s AOD wake must advance age by exactly 1 minute");

        // Long 10-minute + 20s suspend gap: uses away() for 10 mins, preserves 20s remainder, never double-counts.
        at += 10 * 60_000_000 + 20_000_000;
        let ticks_long = world.catch_up(at, false);
        assert!(ticks_long <= 6, "10m suspend wake must not spin 36,000 ticks (ran {ticks_long})");
        assert_eq!(world.game.state.age, initial_age + 12, "10m+20s wake must advance age by exactly 10 minutes");

        // Another 40s completes the preserved 20s remainder into minute 13.
        at += 40_000_000;
        let ticks_rem = world.catch_up(at, false);
        assert!(ticks_rem <= 6, "40s AOD wake must fast-forward (ran {ticks_rem})");
        assert_eq!(world.game.state.age, initial_age + 13, "preserved 20s + 40s must advance age by 1 minute");

        // Large timestamp arithmetic (u128) must not overflow even after huge uptime.
        let mut world_hi = World {
            game: Game::new_ephemeral(4, 13 * 3600, 42),
            start: 0,
            frame: 0,
            pace: 100,
            aod_buf: Vec::new(),
            aod_sent: Vec::new(),
            win_buf: Vec::new(),
        };
        let huge_at = 1_000_000_000_000_000_000u64; // >31,000 years in micros (would overflow u64 * 6000)
        let ticks_huge = world_hi.catch_up(huge_at, false);
        assert!(ticks_huge <= 6);
    }

    #[test]
    fn overnight_suspend_catch_up_simulates_bedtime_hours_accurately() {
        // Pet starts awake at 22:00 with moderate energy.
        let mut world = World {
            game: Game::new_ephemeral(4, 22 * 3600, 42),
            start: 1_000_000,
            frame: 0,
            pace: 1,
            aod_buf: Vec::new(),
            aod_sent: Vec::new(),
            win_buf: Vec::new(),
        };
        world.game.state.asleep = false;
        world.game.state.energy = 500;
        world.game.state.hunger = 900;
        world.game.state.happy = 800;

        // Tick 1 second at 22:00 so game.now == prev_now == 1s.
        let mut at = world.start + 1_000_000;
        world.catch_up_with_local(at, 22 * 3600 + 1, false);
        let age_before = world.game.state.age;

        // Suspend 8 hours overnight (22:00 -> 06:00). If away() mistakenly shifted wall-clock
        // backwards by elapsed_us (simulating 14:00..22:00 daytime), the pet would drain energy
        // instead of going to bed and sleeping to 1000 energy.
        at += 8 * 3600 * 1_000_000;
        let ticks = world.catch_up_with_local(at, 6 * 3600 + 1, false);
        assert!(ticks <= 6);
        assert_eq!(world.game.state.age, age_before + 8 * 60);
        assert!(
            world.game.state.asleep,
            "pet must be asleep after an 8-hour 22:00->06:00 overnight suspend"
        );
        assert_eq!(
            world.game.state.energy, 1000,
            "sleeping overnight must restore energy to 1000 rather than simulating daytime drain"
        );
    }
}
