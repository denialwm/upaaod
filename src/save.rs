//! Persistent atomic pet state at `$XDG_STATE_HOME/upaaod/pet`
//! (`~/.local/state/upaaod/pet`), including bond, star coins, pantry inventory,
//! 11 wearable hats, 6 room themes, 4 interactive floor props, shelf trinkets,
//! daily visit streak, rotating daily cozy quests, mini-game high scores, and
//! timestamped pet diary entries.
//!
//! Backwards-compatible with v1 single-line saves and earlier v2 saves.

use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::scene::Weather;
use crate::sprite::{CREATURES, HATS, PROPS, ROOM_THEMES, SPECIES, TOYS, TREATS, WALL_DECORS};

pub const MAX_DIARY: usize = 20;
pub const MAX_GUESTS: usize = 4;
const SAVE_VERSION: u32 = 3;
const MAX_DIARY_TIME_LEN: usize = 8;
const MAX_DIARY_TEXT_LEN: usize = 80;
const CLOCK_JUMP_CLAMP_SECS: u64 = 3600;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct QuestSpec {
    pub title: &'static str,
    pub target: u32,
    pub coins: u32,
    pub bond: u32,
}

pub const QUESTS: [QuestSpec; 7] = [
    QuestSpec { title: "PET YOUR PAL 5 TIMES", target: 5, coins: 15, bond: 10 },
    QuestSpec { title: "SHARE 2 YUMMY TREATS", target: 2, coins: 15, bond: 10 },
    QuestSpec { title: "HIT A 4X BALL RALLY", target: 4, coins: 20, bond: 12 },
    QuestSpec { title: "SCORE 80 IN STAR CATCH", target: 80, coins: 25, bond: 15 },
    QuestSpec { title: "CLEAR 2 MELODY ROUNDS", target: 2, coins: 25, bond: 15 },
    QuestSpec { title: "TAP BUTTERFLY OR FLIES", target: 1, coins: 18, bond: 10 },
    QuestSpec { title: "WATER THE POTTED PLANT", target: 1, coins: 16, bond: 10 },
];

pub const QUEST_PET: u8 = 0;
pub const QUEST_FEED: u8 = 1;
pub const QUEST_RALLY: u8 = 2;
pub const QUEST_CATCH: u8 = 3;
pub const QUEST_MELODY: u8 = 4;
pub const QUEST_CRITTER: u8 = 5;
pub const QUEST_PLANT: u8 = 6;

pub fn sanitize_nickname(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        let up = ch.to_ascii_uppercase();
        if up.is_ascii_alphanumeric() || matches!(up, ' ' | '-' | '!') {
            out.push(up);
            if out.len() >= 10 {
                break;
            }
        }
    }
    out.trim().to_owned()
}

fn sanitize_diary_time(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n' && !c.is_control() && c != '|')
        .take(MAX_DIARY_TIME_LEN)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn sanitize_diary_text(raw: &str) -> String {
    raw.chars()
        .filter(|&c| c != '\r' && c != '\n' && !c.is_control())
        .take(MAX_DIARY_TEXT_LEN)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiaryEntry {
    /// Local wall-clock time `"HH:MM"` when the moment happened.
    pub time: String,
    /// Short uppercase cozy memory line (fits in our pixel font cleanly).
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub pet: u32,
    pub hunger: i32,
    pub happy: i32,
    pub energy: i32,
    pub asleep: bool,
    pub age: u32,
    /// Friendship/bond XP (100 XP per level).
    pub bond: u32,
    /// Star Coins earned through caring, quests, streaks, rallies, and mini-games.
    pub coins: u32,
    /// Pantry stock counts for the 9 treats (index 0 Onigiri is always free & unlimited).
    pub pantry: [u16; TREATS.len()],
    /// Equipped hat index (0 = none, 1..=11 = hats).
    pub hat: u8,
    /// Bitmask of unlocked hats (bit 0 = none always unlocked).
    pub unlocked_hats: u16,
    /// Active room theme (0..=5).
    pub theme: u8,
    /// Bitmask of unlocked room themes (bit 0 = Cozy Cottage always unlocked).
    pub unlocked_themes: u8,
    /// Equipped interactive floor prop on the left spot (0 = none, 1..=4 = floor props).
    pub prop: u8,
    /// Equipped interactive floor prop on the right spot (0 = none, 1..=4 = floor props).
    pub prop_right: u8,
    /// Bitmask of unlocked floor props (bit 0 = none always unlocked).
    pub unlocked_props: u8,
    /// Upper-wall decor style for the tall portrait room (0 = none, 1..=4 = styles).
    pub wall_decor: u8,
    /// Bitmask of unlocked upper-wall decor styles (bit 0 = none always unlocked).
    pub unlocked_wall_decors: u8,
    /// Bitmask of purchased Toy Box toys (`1 << toy_idx`, bits `0..TOYS.len()`).
    pub unlocked_toys: u8,
    /// Custom pet nickname (empty = default species name).
    pub nickname: String,
    /// Daily potted plant watering day (`unix_now() / 86400`) and bloom growth stage (0..=3).
    pub plant_water_day: u64,
    pub plant_stage: u8,
    /// Audio mute state.
    pub muted: bool,
    /// Sync weather automatically with Denial OS local weather service when available.
    pub auto_weather: bool,
    /// Learned player habits: night/day check-in counts and ball play enthusiasm.
    pub night_visits: u16,
    pub day_visits: u16,
    pub ball_plays: u16,
    /// Recent visiting friend species IDs (newest first, up to 4) for Polaroid Wall.
    pub guest_species: Vec<u8>,
    /// Optional custom Internet relay endpoint (`host:port`); empty = default relay.
    pub relay_endpoint: String,
    /// Left-wall framed art style (0 = Classic, 1 = Pet Portrait, 2 = Starry Night).
    pub frame_art: u8,
    /// Bitmask of the 9 treats tried so far.
    pub treats_tried: u16,
    /// Best ball rally streak.
    pub best_rally: u32,
    /// Best Star Catch score.
    pub best_catch: u32,
    /// Best Melody Orbs round cleared.
    pub best_melody: u32,
    /// Cozy Pet Battle experience points & total victories.
    pub battle_xp: u32,
    pub battle_wins: u32,
    /// Total petting sessions.
    pub pets_given: u32,
    /// Bitmask of the 6 shelf trinkets unlocked.
    pub trinkets: u8,
    /// Weather state.
    pub weather: Weather,
    /// Manual lamp override (`Some(true)` = on, `Some(false)` = off, `None` = auto).
    pub lamp_override: Option<bool>,
    /// Daily visit streak count & last visit epoch day (`unix_now() / 86400`).
    pub streak_days: u32,
    pub last_visit_day: u64,
    /// Daily cozy quests state.
    pub quest_day: u64,
    pub quest_ids: [u8; 3],
    pub quest_prog: [u32; 3],
    pub quest_done: u8,
    /// Persistent care/petting backoff cooldowns (Unix seconds).
    pub brush_ready_at: u64,
    pub brush_heat: u8,
    pub pet_ready_at: u64,
    pub pet_heat: u8,
    pub last_heat_decay: u64,
    /// Recent timestamped diary entries (newest last).
    pub diary: Vec<DiaryEntry>,
}

impl State {
    pub fn fresh(pet: u32) -> Self {
        State {
            pet: pet % CREATURES.len() as u32,
            hunger: 850,
            happy: 850,
            energy: 900,
            asleep: false,
            age: 0,
            bond: 0,
            coins: 25,
            // Starter pantry: Onigiri is unlimited; 1 Berry Tart and 1 Warm Soup to try.
            pantry: [0, 1, 1, 0, 0, 0, 0, 0, 0],
            hat: 0,
            unlocked_hats: 0b0000_0001,
            theme: 0,
            unlocked_themes: 0b0000_0001,
            prop: 0,
            prop_right: 0,
            unlocked_props: 0b0000_0001,
            wall_decor: 0,
            unlocked_wall_decors: 0b0000_0001,
            unlocked_toys: 0,
            nickname: String::new(),
            plant_water_day: 0,
            plant_stage: 0,
            muted: false,
            auto_weather: false,
            night_visits: 0,
            day_visits: 0,
            ball_plays: 0,
            guest_species: Vec::new(),
            relay_endpoint: String::new(),
            frame_art: 1,
            treats_tried: 0,
            best_rally: 0,
            best_catch: 0,
            best_melody: 0,
            battle_xp: 0,
            battle_wins: 0,
            pets_given: 0,
            trinkets: 0,
            weather: Weather::Clear,
            lamp_override: None,
            streak_days: 1,
            last_visit_day: 0,
            quest_day: 0,
            quest_ids: [0, 1, 2],
            quest_prog: [0, 0, 0],
            quest_done: 0,
            brush_ready_at: 0,
            brush_heat: 0,
            pet_ready_at: 0,
            pet_heat: 0,
            last_heat_decay: 0,
            diary: Vec::new(),
        }
    }

    pub fn bond_level(&self) -> u32 {
        1 + self.bond / 150
    }

    /// XP required to advance from `level` to `level + 1` in Pet Battles.
    pub fn battle_xp_for_next(level: u32) -> u32 {
        40 + level.saturating_sub(1) * 20
    }

    /// Returns `(battle_level, xp_into_level, xp_needed_for_next)`.
    pub fn battle_level_progress(&self) -> (u32, u32, u32) {
        let mut lv = 1u32;
        let mut rem = self.battle_xp;
        while lv < 50 {
            let need = Self::battle_xp_for_next(lv);
            if rem < need {
                return (lv, rem, need);
            }
            rem -= need;
            lv += 1;
        }
        let cap = Self::battle_xp_for_next(50);
        (50, cap, cap)
    }

    pub fn battle_level(&self) -> u32 {
        self.battle_level_progress().0
    }

    pub fn display_name(&self) -> &str {
        if self.nickname.is_empty() {
            SPECIES[self.pet as usize % SPECIES.len()].name
        } else {
            &self.nickname
        }
    }

    pub fn record_guest(&mut self, species: u8) {
        let sp = species % CREATURES.len() as u8;
        self.guest_species.retain(|&s| s != sp);
        self.guest_species.insert(0, sp);
        self.guest_species.truncate(MAX_GUESTS);
    }

    /// True when the player visits mostly at night (so the pet learns to stay lively!).
    pub fn is_night_owl(&self) -> bool {
        self.night_visits >= 3 && self.night_visits > self.day_visits
    }

    /// Water the potted plant once per real day. Returns:
    /// - `Ok(Some(harvest_treat_idx))` when a ripe pantry berry/candy was harvested!
    /// - `Ok(None)` when watered and bloom grew.
    /// - `Err(())` if already watered today (or if the clock jumped backwards).
    #[allow(clippy::result_unit_err)]
    pub fn water_plant(&mut self, day: u64) -> Result<Option<usize>, ()> {
        if day > 0 && self.plant_water_day > 0 && day <= self.plant_water_day {
            return Err(());
        }
        self.plant_water_day = day;
        if self.plant_stage >= 3 {
            // Harvest a gourmet treat into the pantry and reset stage to 1!
            let treat_idx = if day.is_multiple_of(2) { 1 } else { 4 }; // Berry Tart or Star Candy
            self.pantry[treat_idx] = self.pantry[treat_idx].saturating_add(1);
            self.plant_stage = 1;
            Ok(Some(treat_idx))
        } else {
            self.plant_stage = (self.plant_stage + 1).min(3);
            Ok(None)
        }
    }

    /// Decay petting/brushing backoff heat over real wall-clock time, safely
    /// handling backward clock jumps so cooldowns can never lock the player out.
    pub fn decay_care_heat(&mut self, now_unix: u64) {
        if self.brush_ready_at > now_unix.saturating_add(CLOCK_JUMP_CLAMP_SECS) {
            self.brush_ready_at = now_unix;
        }
        if self.pet_ready_at > now_unix.saturating_add(CLOCK_JUMP_CLAMP_SECS) {
            self.pet_ready_at = now_unix;
        }
        if self.last_heat_decay == 0 || now_unix < self.last_heat_decay {
            self.last_heat_decay = now_unix;
            return;
        }
        let elapsed = now_unix.saturating_sub(self.last_heat_decay);
        if elapsed >= 180 {
            let pet_steps = (elapsed / 180).min(10) as u8;
            self.pet_heat = self.pet_heat.saturating_sub(pet_steps);
            let brush_steps = (elapsed / 420).min(10) as u8;
            self.brush_heat = self.brush_heat.saturating_sub(brush_steps);
            self.last_heat_decay = now_unix;
        }
    }

    /// Try to claim a brushing reward. Returns `Ok(cooldown_secs)` if granted,
    /// or `Err(remaining_secs)` while on cooldown.
    pub fn try_brush_reward(&mut self, now_unix: u64) -> Result<u64, u64> {
        self.decay_care_heat(now_unix);
        if now_unix < self.brush_ready_at {
            return Err(self.brush_ready_at - now_unix);
        }
        let cd = match self.brush_heat {
            0 => 90,
            1 => 180,
            2 => 360,
            _ => 600,
        };
        self.brush_heat = (self.brush_heat + 1).min(4);
        self.brush_ready_at = now_unix + cd;
        self.last_heat_decay = now_unix;
        Ok(cd)
    }

    /// Try to claim a petting reward. Returns `Ok((bond, coins, cooldown_secs))`
    /// if off cooldown, or `Err(remaining_secs)` while backing off.
    pub fn try_pet_reward(&mut self, now_unix: u64) -> Result<(u32, u32, u64), u64> {
        self.decay_care_heat(now_unix);
        if now_unix < self.pet_ready_at {
            return Err(self.pet_ready_at - now_unix);
        }
        let (bond, coins, cd) = match self.pet_heat {
            0 => (3, 1, 15),
            1 => (2, 1, 35),
            2 => (2, 0, 75),
            _ => (1, 0, 150),
        };
        self.pet_heat = (self.pet_heat + 1).min(4);
        self.pet_ready_at = now_unix + cd;
        self.last_heat_decay = now_unix;
        Ok((bond, coins, cd))
    }

    pub fn bond_title(&self) -> &'static str {
        match self.bond_level() {
            1..=2 => "NEW PAL",
            3..=4 => "COZY BUDDY",
            5..=7 => "BESTIE",
            8..=11 => "SOULMATE",
            _ => "LEGEND",
        }
    }

    pub fn age_days(&self) -> u32 {
        self.age / (24 * 60)
    }

    /// Refresh daily quests & visit streak for local calendar `day`.
    /// Returns `Some((streak_days, bonus_coins))` when a new daily check-in reward is earned.
    pub fn refresh_daily(&mut self, day: u64) -> Option<(u32, u32)> {
        if day == 0 {
            return None;
        }
        // Backward clock jump (e.g. pre-NTP boot): preserve streak, coins, and active quests!
        if self.last_visit_day > 0 && day < self.last_visit_day {
            return None;
        }
        if self.quest_day != day {
            let n = QUESTS.len() as u64;
            let a = (day % n) as u8;
            let b = ((day + 2) % n) as u8;
            let c = ((day + 4) % n) as u8;
            self.quest_ids = [a, b, c];
            self.quest_prog = [0, 0, 0];
            self.quest_done = 0;
            self.quest_day = day;
        }
        if self.last_visit_day == day {
            return None;
        }
        if self.last_visit_day == 0 {
            self.streak_days = 1;
            self.last_visit_day = day;
            return None; // First day gets starter coins instead of double-toasting
        }
        if self.last_visit_day + 1 == day {
            self.streak_days = self.streak_days.saturating_add(1);
        } else {
            self.streak_days = 1;
        }
        self.last_visit_day = day;
        let bonus = 10 + (self.streak_days.min(7) - 1) * 4;
        self.coins = self.coins.saturating_add(bonus);
        Some((self.streak_days, bonus))
    }

    /// Advance any matching active daily quest. Returns `Some((spec, all_done_sweep))`
    /// the instant a quest finishes!
    pub fn advance_quest(&mut self, quest_id: u8, amount: u32, highwater: bool) -> Option<(&'static QuestSpec, bool)> {
        for i in 0..3 {
            let bit = 1u8 << i;
            if self.quest_ids[i] != quest_id || (self.quest_done & bit) != 0 {
                continue;
            }
            let spec = &QUESTS[(quest_id as usize) % QUESTS.len()];
            if highwater {
                self.quest_prog[i] = self.quest_prog[i].max(amount).min(spec.target);
            } else {
                self.quest_prog[i] = self.quest_prog[i].saturating_add(amount).min(spec.target);
            }
            if self.quest_prog[i] >= spec.target {
                self.quest_done |= bit;
                self.coins = self.coins.saturating_add(spec.coins);
                let sweep = self.quest_done == 0b111;
                if sweep {
                    self.coins = self.coins.saturating_add(25);
                }
                return Some((spec, sweep));
            }
        }
        None
    }

    /// Record a cozy memory in the pet's journal (deduplicating back-to-back repeats).
    pub fn log_diary(&mut self, local_secs: u32, text: impl Into<String>) {
        let text = sanitize_diary_text(&text.into());
        if text.is_empty() || self.diary.last().is_some_and(|e| e.text == text) {
            return;
        }
        let h = (local_secs / 3600) % 24;
        let m = (local_secs / 60) % 60;
        self.diary.push(DiaryEntry { time: format!("{h:02}:{m:02}"), text });
        if self.diary.len() > MAX_DIARY {
            let excess = self.diary.len() - MAX_DIARY;
            self.diary.drain(..excess);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    mtime: SystemTime,
    len: u64,
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some(FileStamp { mtime, len: meta.len() })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(suffix);
    PathBuf::from(os)
}

fn unique_tmp_path(path: &Path, tag: &str) -> PathBuf {
    let pid = std::process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    with_suffix(path, &format!(".{tag}.{pid}.{seq}"))
}

pub struct Log {
    path: Option<PathBuf>,
    last_stamp: Option<FileStamp>,
}

impl Log {
    pub fn ephemeral() -> Self {
        Log { path: None, last_stamp: None }
    }

    /// If the save file on disk was modified externally since our last load/save,
    /// reload and return `Some((state, saved_at))`. Otherwise return `None`.
    pub fn reload_if_newer(&mut self) -> Option<(State, Option<u64>)> {
        let path = self.path.as_ref()?;
        let stamp = file_stamp(path)?;
        if self.last_stamp == Some(stamp) {
            return None;
        }
        if let Some(prev) = self.last_stamp
            && stamp.mtime < prev.mtime
            && stamp.len == prev.len
        {
            return None;
        }
        let text = std::fs::read_to_string(path).ok()?;
        let parsed = parse(&text)?;
        self.last_stamp = Some(stamp);
        Some(parsed)
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or(home.join(".local/state"));
    base.join("upaaod/pet")
}

fn try_load_backup(bak_path: &Path) -> Option<(State, Option<u64>)> {
    std::fs::read_to_string(bak_path).ok().and_then(|t| parse(&t))
}

fn quarantine_corrupt(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let corrupt_path = with_suffix(path, ".corrupt");
    if std::fs::rename(path, &corrupt_path).is_ok() {
        return Some(corrupt_path);
    }
    if std::fs::copy(path, &corrupt_path).is_ok() {
        return Some(corrupt_path);
    }
    None
}

pub fn load_from(path: PathBuf) -> (Option<(State, Option<u64>)>, Log) {
    let bak_path = with_suffix(&path, ".bak");
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            if let Some(parsed) = parse(&text) {
                let last_stamp = file_stamp(&path);
                return (Some(parsed), Log { path: Some(path), last_stamp });
            }
            if let Some(recovered) = try_load_backup(&bak_path) {
                eprintln!(
                    "upaaod: primary save {} is corrupt; recovered from backup {}",
                    path.display(),
                    bak_path.display()
                );
                let last_stamp = file_stamp(&path);
                return (Some(recovered), Log { path: Some(path), last_stamp });
            }
            match quarantine_corrupt(&path) {
                Some(quarantined) => eprintln!(
                    "upaaod: save {} is corrupt and no valid backup was found; preserved at {}",
                    path.display(),
                    quarantined.display()
                ),
                None => eprintln!(
                    "upaaod: save {} is corrupt and no valid backup was found",
                    path.display()
                ),
            }
            (None, Log { path: Some(path), last_stamp: None })
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // Genuinely first launch unless an interrupted save left a valid `.bak`.
            if let Some(recovered) = try_load_backup(&bak_path) {
                eprintln!(
                    "upaaod: primary save {} missing; recovered from backup {}",
                    path.display(),
                    bak_path.display()
                );
                return (Some(recovered), Log { path: Some(path), last_stamp: None });
            }
            (None, Log { path: Some(path), last_stamp: None })
        }
        Err(e) => {
            if let Some(recovered) = try_load_backup(&bak_path) {
                eprintln!(
                    "upaaod: failed to read save {} ({e}); recovered from backup {}",
                    path.display(),
                    bak_path.display()
                );
                let last_stamp = file_stamp(&path);
                return (Some(recovered), Log { path: Some(path), last_stamp });
            }
            match quarantine_corrupt(&path) {
                Some(quarantined) => eprintln!(
                    "upaaod: unreadable save {} ({e}) and no valid backup; preserved at {}",
                    path.display(),
                    quarantined.display()
                ),
                None => eprintln!(
                    "upaaod: unreadable save {} ({e}) and no valid backup",
                    path.display()
                ),
            }
            (None, Log { path: Some(path), last_stamp: None })
        }
    }
}

pub fn load() -> (Option<(State, Option<u64>)>, Log) {
    load_from(path())
}

fn verify_checksum(text: &str) -> bool {
    let mut offset = 0usize;
    let bytes = text.as_bytes();
    while offset < bytes.len() {
        let line_start = offset;
        let line_end = match bytes[offset..].iter().position(|&b| b == b'\n') {
            Some(rel) => offset + rel + 1,
            None => bytes.len(),
        };
        let line = &text[line_start..line_end];
        let stripped = line.trim_end_matches(['\r', '\n']);
        if let Some((k, v)) = stripped.split_once('=')
            && k.trim() == "checksum"
        {
            if !text[line_end..].trim().is_empty() {
                return false;
            }
            let hex = v.trim();
            if hex.len() != 8 {
                return false;
            }
            let Ok(expected) = u32::from_str_radix(hex, 16) else {
                return false;
            };
            return crc32(&bytes[..line_start]) == expected;
        }
        offset = line_end;
    }
    true
}

pub fn parse(text: &str) -> Option<(State, Option<u64>)> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('=') {
        if !verify_checksum(text) {
            return None;
        }
        let mut s = State::fresh(0);
        let mut saved_at = None;
        let mut has_pet = false;
        for line in trimmed.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "version" | "checksum" => {}
                "pet" => {
                    if let Ok(n) = v.parse::<u32>() {
                        s.pet = n % CREATURES.len() as u32;
                        has_pet = true;
                    }
                }
                "hunger" => s.hunger = v.parse().unwrap_or(s.hunger).clamp(0, 1000),
                "happy" => s.happy = v.parse().unwrap_or(s.happy).clamp(0, 1000),
                "energy" => s.energy = v.parse().unwrap_or(s.energy).clamp(0, 1000),
                "asleep" => s.asleep = v == "1" || v == "true",
                "age" => s.age = v.parse().unwrap_or(0),
                "bond" => s.bond = v.parse().unwrap_or(0),
                "coins" => s.coins = v.parse().unwrap_or(s.coins),
                "pantry" => {
                    for (i, tok) in v.split(',').enumerate() {
                        if i < s.pantry.len() {
                            s.pantry[i] = tok.trim().parse().unwrap_or(s.pantry[i]);
                        }
                    }
                }
                "hat" => s.hat = v.parse::<u8>().unwrap_or(0) % HATS.len() as u8,
                "unlocked_hats" => s.unlocked_hats = v.parse::<u16>().unwrap_or(1) | 1,
                "theme" => s.theme = v.parse::<u8>().unwrap_or(0) % ROOM_THEMES.len() as u8,
                "unlocked_themes" => s.unlocked_themes = v.parse::<u8>().unwrap_or(1) | 1,
                "prop" => s.prop = v.parse::<u8>().unwrap_or(0) % PROPS.len() as u8,
                "prop_right" => s.prop_right = v.parse::<u8>().unwrap_or(0) % PROPS.len() as u8,
                "unlocked_props" => s.unlocked_props = v.parse::<u8>().unwrap_or(1) | 1,
                "wall_decor" => s.wall_decor = v.parse::<u8>().unwrap_or(0) % WALL_DECORS.len() as u8,
                "unlocked_wall_decors" => s.unlocked_wall_decors = v.parse::<u8>().unwrap_or(1) | 1,
                "toys" => {
                    let mask = ((1u16 << TOYS.len()) - 1) as u8;
                    s.unlocked_toys = v.parse::<u8>().unwrap_or(0) & mask;
                }
                "nickname" => s.nickname = sanitize_nickname(v),
                "plant_water_day" => s.plant_water_day = v.parse().unwrap_or(0),
                "plant_stage" => s.plant_stage = v.parse::<u8>().unwrap_or(0).min(3),
                "muted" => s.muted = v == "1" || v == "true",
                "auto_weather" => s.auto_weather = v == "1" || v == "true",
                "night_visits" => s.night_visits = v.parse().unwrap_or(0),
                "day_visits" => s.day_visits = v.parse().unwrap_or(0),
                "ball_plays" => s.ball_plays = v.parse().unwrap_or(0),
                "guests" => {
                    s.guest_species.clear();
                    for tok in v.split(',') {
                        if let Ok(sp) = tok.trim().parse::<u8>()
                            && s.guest_species.len() < MAX_GUESTS
                        {
                            s.guest_species.push(sp % CREATURES.len() as u8);
                        }
                    }
                }
                "relay_endpoint" => {
                    let clean: String = v.chars().filter(|c| !c.is_control()).take(64).collect();
                    s.relay_endpoint = clean;
                }
                "frame_art" => s.frame_art = v.parse::<u8>().unwrap_or(1) % 3,
                "treats_tried" => s.treats_tried = v.parse().unwrap_or(0),
                "best_rally" => s.best_rally = v.parse().unwrap_or(0),
                "best_catch" => s.best_catch = v.parse().unwrap_or(0),
                "best_melody" => s.best_melody = v.parse().unwrap_or(0),
                "battle_xp" => s.battle_xp = v.parse().unwrap_or(0),
                "battle_wins" => s.battle_wins = v.parse().unwrap_or(0),
                "pets_given" => s.pets_given = v.parse().unwrap_or(0),
                "trinkets" => s.trinkets = v.parse().unwrap_or(0),
                "weather" => s.weather = Weather::from_u8(v.parse().unwrap_or(0)),
                "lamp_override" => {
                    s.lamp_override = match v {
                        "on" => Some(true),
                        "off" => Some(false),
                        _ => None,
                    };
                }
                "streak_days" => s.streak_days = v.parse().unwrap_or(1).max(1),
                "last_visit_day" => s.last_visit_day = v.parse().unwrap_or(0),
                "quest_day" => s.quest_day = v.parse().unwrap_or(0),
                "quest_ids" => {
                    for (i, tok) in v.split(',').enumerate() {
                        if i < 3 {
                            s.quest_ids[i] = tok.trim().parse::<u8>().unwrap_or(i as u8) % QUESTS.len() as u8;
                        }
                    }
                }
                "quest_prog" => {
                    for (i, tok) in v.split(',').enumerate() {
                        if i < 3 {
                            s.quest_prog[i] = tok.trim().parse().unwrap_or(0);
                        }
                    }
                }
                "quest_done" => s.quest_done = v.parse().unwrap_or(0),
                "brush_ready_at" => s.brush_ready_at = v.parse().unwrap_or(0),
                "brush_heat" => s.brush_heat = v.parse::<u8>().unwrap_or(0).min(4),
                "pet_ready_at" => s.pet_ready_at = v.parse().unwrap_or(0),
                "pet_heat" => s.pet_heat = v.parse::<u8>().unwrap_or(0).min(4),
                "last_heat_decay" => s.last_heat_decay = v.parse().unwrap_or(0),
                "diary" => {
                    if let Some((t, msg)) = v.split_once('|') {
                        let time = sanitize_diary_time(t);
                        let text = sanitize_diary_text(msg);
                        if !text.is_empty() {
                            s.diary.push(DiaryEntry { time, text });
                        }
                    }
                }
                "saved_at" => saved_at = v.parse().ok(),
                _ => {}
            }
        }
        if s.diary.len() > MAX_DIARY {
            let excess = s.diary.len() - MAX_DIARY;
            s.diary.drain(..excess);
        }
        return has_pet.then_some((s, saved_at));
    }

    // Legacy v1 single-line format: `pet hunger happy energy asleep age [time]`
    let v: Vec<i64> = trimmed.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    matches!(v.len(), 6 | 7).then(|| {
        let mut s = State::fresh(v[0].max(0) as u32);
        s.hunger = v[1].clamp(0, 1000) as i32;
        s.happy = v[2].clamp(0, 1000) as i32;
        s.energy = v[3].clamp(0, 1000) as i32;
        s.asleep = v[4] != 0;
        s.age = v[5].max(0) as u32;
        (s, v.get(6).map(|&t| t.max(0) as u64))
    })
}

pub fn serialize(s: &State, now: u64) -> String {
    let lamp = match s.lamp_override {
        Some(true) => "on",
        Some(false) => "off",
        None => "auto",
    };
    let pantry_s = s.pantry.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let qids_s = format!("{},{},{}", s.quest_ids[0], s.quest_ids[1], s.quest_ids[2]);
    let qprog_s = format!("{},{},{}", s.quest_prog[0], s.quest_prog[1], s.quest_prog[2]);
    let guests_s = s.guest_species.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let nick_clean = sanitize_nickname(&s.nickname);
    let relay_clean: String = s.relay_endpoint.chars().filter(|c| !c.is_control()).take(64).collect();
    let mut body = format!(
        "version={}\npet={}\nhunger={}\nhappy={}\nenergy={}\nasleep={}\nage={}\nbond={}\ncoins={}\npantry={}\nhat={}\nunlocked_hats={}\ntheme={}\nunlocked_themes={}\nprop={}\nprop_right={}\nunlocked_props={}\nwall_decor={}\nunlocked_wall_decors={}\ntoys={}\nnickname={}\nplant_water_day={}\nplant_stage={}\nmuted={}\nauto_weather={}\nnight_visits={}\nday_visits={}\nball_plays={}\nguests={}\nrelay_endpoint={}\nframe_art={}\ntreats_tried={}\nbest_rally={}\nbest_catch={}\nbest_melody={}\nbattle_xp={}\nbattle_wins={}\npets_given={}\ntrinkets={}\nweather={}\nlamp_override={}\nstreak_days={}\nlast_visit_day={}\nquest_day={}\nquest_ids={}\nquest_prog={}\nquest_done={}\nbrush_ready_at={}\nbrush_heat={}\npet_ready_at={}\npet_heat={}\nlast_heat_decay={}\nsaved_at={}\n",
        SAVE_VERSION,
        s.pet,
        s.hunger.clamp(0, 1000),
        s.happy.clamp(0, 1000),
        s.energy.clamp(0, 1000),
        s.asleep as u8,
        s.age,
        s.bond,
        s.coins,
        pantry_s,
        s.hat,
        s.unlocked_hats,
        s.theme,
        s.unlocked_themes,
        s.prop,
        s.prop_right,
        s.unlocked_props,
        s.wall_decor,
        s.unlocked_wall_decors,
        s.unlocked_toys,
        nick_clean,
        s.plant_water_day,
        s.plant_stage.min(3),
        s.muted as u8,
        s.auto_weather as u8,
        s.night_visits,
        s.day_visits,
        s.ball_plays,
        guests_s,
        relay_clean,
        s.frame_art,
        s.treats_tried,
        s.best_rally,
        s.best_catch,
        s.best_melody,
        s.battle_xp,
        s.battle_wins,
        s.pets_given,
        s.trinkets,
        s.weather as u8,
        lamp,
        s.streak_days,
        s.last_visit_day,
        s.quest_day,
        qids_s,
        qprog_s,
        s.quest_done,
        s.brush_ready_at,
        s.brush_heat.min(4),
        s.pet_ready_at,
        s.pet_heat.min(4),
        s.last_heat_decay,
        now,
    );
    for entry in &s.diary {
        let time_clean = sanitize_diary_time(&entry.time);
        let text_clean = sanitize_diary_text(&entry.text);
        if !text_clean.is_empty() {
            body.push_str(&format!("diary={time_clean}|{text_clean}\n"));
        }
    }
    let crc = crc32(body.as_bytes());
    body.push_str(&format!("checksum={crc:08x}\n"));
    body
}

impl Log {
    pub fn save(&mut self, s: &State) {
        let Some(path) = &self.path else {
            return;
        };
        let body = serialize(s, unix_now());
        match write_atomic(path, body.as_bytes()) {
            Ok(()) => self.last_stamp = file_stamp(path),
            Err(e) => eprintln!("upaaod: saving {}: {e}", path.display()),
        }
    }
}

fn sync_parent_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let dir_path = if dir.as_os_str().is_empty() { Path::new(".") } else { dir };
        if let Ok(d) = std::fs::File::open(dir_path) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn write_and_sync_rename(tmp: &Path, dst: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = std::fs::File::create(tmp)?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = std::fs::remove_file(tmp);
        return Err(e);
    }
    drop(file);
    if let Err(e) = std::fs::rename(tmp, dst) {
        let _ = std::fs::remove_file(tmp);
        return Err(e);
    }
    Ok(())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir)?;
    }

    // Preserve the existing live save as `<file>.bak` before replacing it,
    // only overwriting `.bak` when the live file is non-empty and valid.
    if let Ok(prev) = std::fs::read(path)
        && !prev.is_empty()
        && std::str::from_utf8(&prev).ok().and_then(parse).is_some()
    {
        let bak_path = with_suffix(path, ".bak");
        let bak_tmp = unique_tmp_path(path, "bak.tmp");
        let _ = write_and_sync_rename(&bak_tmp, &bak_path, &prev);
    }

    let tmp = unique_tmp_path(path, "tmp");
    write_and_sync_rename(&tmp, path, bytes)?;
    sync_parent_dir(path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_save_path(label: &str) -> PathBuf {
        let pid = std::process::id();
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("upaaod-save-test-{pid}-{seq}-{label}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("pet")
    }

    #[test]
    fn crc32_matches_ieee_test_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn serialize_includes_version_and_valid_checksum_and_detects_tampering() {
        let mut s = State::fresh(3);
        s.coins = 123;
        s.bond = 456;
        s.nickname = "MOCHI".to_owned();
        s.log_diary(14 * 3600 + 30 * 60, "SUNBATHED IN BEAM");

        let serialized = serialize(&s, 1_700_000_000);
        assert!(serialized.starts_with("version=3\n"));
        assert!(serialized.lines().last().unwrap().starts_with("checksum="));

        let (parsed, saved_at) = parse(&serialized).expect("valid v3 save must parse");
        assert_eq!(parsed, s);
        assert_eq!(saved_at, Some(1_700_000_000));

        // Flip a field in the body -> checksum mismatch must return None.
        let tampered_body = serialized.replace("coins=123", "coins=999");
        assert!(parse(&tampered_body).is_none());

        // Corrupt checksum hex -> must return None.
        let tampered_crc = format!(
            "{}checksum=deadbeef\n",
            serialized.rsplit_once("checksum=").unwrap().0
        );
        assert!(parse(&tampered_crc).is_none());

        // Truncated checksum -> must return None.
        let truncated_crc = format!(
            "{}checksum=1234\n",
            serialized.rsplit_once("checksum=").unwrap().0
        );
        assert!(parse(&truncated_crc).is_none());

        // Trailing data appended after checksum -> must return None.
        let appended = format!("{serialized}coins=99999\n");
        assert!(parse(&appended).is_none());
    }

    #[test]
    fn backwards_compatible_with_v1_v2_and_unchecksummed_v3() {
        // Legacy v1 single-line save (including out-of-range values to verify clamping)
        let (v1, ts1) = parse("2 1500 -50 720 1 1440 1650000000").expect("v1 save must parse");
        assert_eq!(v1.pet, 2);
        assert_eq!(v1.hunger, 1000);
        assert_eq!(v1.happy, 0);
        assert_eq!(v1.energy, 720);
        assert!(v1.asleep);
        assert_eq!(v1.age, 1440);
        assert_eq!(ts1, Some(1_650_000_000));

        // Legacy v2 key=value save without version= or checksum=
        let v2_text = "pet=5\nhunger=600\nhappy=700\nenergy=800\nasleep=0\nage=120\nbond=90\ncoins=77\nsaved_at=1680000000\n";
        let (v2, ts2) = parse(v2_text).expect("v2 save must parse");
        assert_eq!(v2.pet, 5);
        assert_eq!(v2.coins, 77);
        assert_eq!(ts2, Some(1_680_000_000));

        // Existing v3 save without version= or checksum=
        let v3_no_crc = "pet=1\nhunger=500\nhappy=500\nenergy=500\nwall_decor=2\nprop_right=3\nbattle_xp=45\ndiary=09:15|ATE ONIGIRI\nsaved_at=1700000100\n";
        let (v3, ts3) = parse(v3_no_crc).expect("un-checksummed v3 save must parse");
        assert_eq!(v3.pet, 1);
        assert_eq!(v3.wall_decor, 2);
        assert_eq!(v3.prop_right, 3);
        assert_eq!(v3.battle_xp, 45);
        assert_eq!(v3.diary.len(), 1);
        assert_eq!(v3.diary[0].text, "ATE ONIGIRI");
        assert_eq!(ts3, Some(1_700_000_100));
    }

    #[test]
    fn parse_clamps_stats_and_sanitizes_diary() {
        let long_msg = "A".repeat(120);
        let raw = format!(
            "pet=0\nhunger=9999\nhappy=-200\nenergy=1001\nbrush_heat=99\npet_heat=12\ndiary=12:34\x07|HELLO\x00WORLD {long_msg}\n"
        );
        let (s, _) = parse(&raw).expect("clamped save must parse");
        assert_eq!(s.hunger, 1000);
        assert_eq!(s.happy, 0);
        assert_eq!(s.energy, 1000);
        assert_eq!(s.brush_heat, 4);
        assert_eq!(s.pet_heat, 4);
        assert_eq!(s.diary.len(), 1);
        assert_eq!(s.diary[0].time, "12:34");
        assert!(!s.diary[0].text.chars().any(|c| c.is_control()));
        assert!(s.diary[0].text.len() <= MAX_DIARY_TEXT_LEN);

        // Also test serialize sanitization with embedded CR/LF/control/pipe chars.
        let mut dirty = State::fresh(0);
        dirty.diary.push(DiaryEntry {
            time: "12|34\r\n\x01".to_owned(),
            text: "LINE1\r\nLINE2\x1b".to_owned(),
        });
        let ser = serialize(&dirty, 100);
        let (reparsed, _) = parse(&ser).expect("sanitized serialized save must parse");
        assert_eq!(reparsed.diary.len(), 1);
        assert_eq!(reparsed.diary[0].time, "1234");
        assert_eq!(reparsed.diary[0].text, "LINE1LINE2");
    }

    #[test]
    fn atomic_backup_recovery_and_corrupt_quarantine() {
        let p = temp_save_path("backup");
        let bak = with_suffix(&p, ".bak");
        let corrupt = with_suffix(&p, ".corrupt");

        // Fresh missing file -> NotFound returns None cleanly without creating .corrupt.
        let (initial, mut log) = load_from(p.clone());
        assert!(initial.is_none());
        assert!(!corrupt.exists());

        // First save creates primary; second save preserves first save in .bak.
        let mut s1 = State::fresh(2);
        s1.coins = 111;
        log.save(&s1);
        assert!(p.exists());

        let mut s2 = State::fresh(2);
        s2.coins = 222;
        log.save(&s2);
        assert!(bak.exists());

        // Corrupt primary save -> load_from must recover s1 from .bak!
        std::fs::write(&p, "version=3\npet=2\ncoins=999\nchecksum=00000000\n").unwrap();
        let (recovered, _) = load_from(p.clone());
        let (rec_state, _) = recovered.expect("should recover from .bak");
        assert_eq!(rec_state.coins, 111);

        // Corrupt BOTH primary and .bak -> primary gets quarantined to .corrupt and returns None.
        std::fs::write(&p, b"\xFF\xFE\x00not utf8").unwrap();
        std::fs::write(&bak, "corrupt backup").unwrap();
        let (failed, _) = load_from(p.clone());
        assert!(failed.is_none());
        assert!(corrupt.exists());

        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn backward_clock_jump_preserves_streak_quests_plant_and_unclamps_cooldowns() {
        let mut s = State::fresh(0);
        assert_eq!(s.refresh_daily(20_000), None); // First visit sets last_visit_day = 20000
        assert_eq!(s.refresh_daily(20_001), Some((2, 14)));
        assert_eq!(s.streak_days, 2);
        let coins_before = s.coins;
        s.quest_prog = [2, 1, 0];

        // Backward clock jump (e.g. pre-NTP boot at day 500): must preserve streak, coins, quests!
        assert_eq!(s.refresh_daily(500), None);
        assert_eq!(s.streak_days, 2);
        assert_eq!(s.last_visit_day, 20_001);
        assert_eq!(s.coins, coins_before);
        assert_eq!(s.quest_prog, [2, 1, 0]);

        // Plant watering rejects same day and backward-jumped earlier day.
        assert_eq!(s.water_plant(20_001), Ok(None));
        assert_eq!(s.water_plant(20_001), Err(()));
        assert_eq!(s.water_plant(19_999), Err(()));
        assert_eq!(s.water_plant(20_002), Ok(None));

        // Cooldowns from a far-future clock jump get unclamped instead of locking the player out.
        s.brush_ready_at = 2_000_000_000;
        s.pet_ready_at = 2_000_000_000;
        s.last_heat_decay = 2_000_000_000;
        let now = 1_700_000_000;
        assert!(s.try_brush_reward(now).is_ok());
        assert!(s.try_pet_reward(now).is_ok());
        assert_eq!(s.last_heat_decay, now);
    }

    #[test]
    fn log_reload_if_newer_detects_external_save() {
        let p = temp_save_path("reload");
        let (_, mut log_a) = load_from(p.clone());

        let mut s1 = State::fresh(1);
        s1.coins = 50;
        log_a.save(&s1);

        // No external change -> None.
        assert!(log_a.reload_if_newer().is_none());

        // Simulate external process (e.g. Android widget) saving updated state with different size/mtime.
        let (_, mut log_b) = load_from(p.clone());
        let mut s2 = s1.clone();
        s2.coins = 500_000;
        s2.log_diary(12 * 3600, "WIDGET PET");
        log_b.save(&s2);

        let (reloaded, _) = log_a.reload_if_newer().expect("external edit must be detected");
        assert_eq!(reloaded.coins, 500_000);
        assert_eq!(reloaded.diary.len(), 1);

        // Immediate second check without further edits -> None.
        assert!(log_a.reload_if_newer().is_none());

        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
