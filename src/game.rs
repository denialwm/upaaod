//! The UpaAOD V3 game brain: autonomous pet life + diary journaling, direct room
//! interactions, 3 mini-games (Ball Rally+, Star Catch, Melody Orbs), 9-treat
//! pantry economy, sparkle grooming, 11 wearable hats, 6 unlockable room themes,
//! 4 interactive floor props, daily visit streaks, rotating daily cozy quests,
//! shelf collectibles, and dual rendering (240x240 squircle AOD + 240x560 app).

use crate::assets::{CORE_SIZE, CORE_Y, ROOM_H, ROOM_W};
use crate::audio::{HapticCue, SoundCue};
use crate::battle::{Battle, BattleEvent, BattlePhase, BattleTap};
use crate::color::{Canvas, Rect, argb, rgb};
use crate::font;
use crate::hud::{
    self, BannerKind, FriendsTab, Hit, HudMultiplayer, MpHitState, Overlay, PetsTab, PurchaseItem, TextInputKind,
    Viewport, WardrobeTab,
};
use crate::light::Caster;
use crate::minigame::{self, ActiveMiniGame, DropKind, MelodyOrbs, MiniReward, ORB_POSES, StarCatch};
use crate::net::{DisconnectReason, LocalProfile, NetEvent, NetManager, POSTCARDS, PetSync, sanitize_room_code};
use crate::pet::{Pet, Rng, VisitorPet};
use crate::save::{
    self, Log, QUEST_CATCH, QUEST_CRITTER, QUEST_FEED, QUEST_MELODY, QUEST_PET, QUEST_PLANT, QUEST_RALLY, State,
    sanitize_nickname,
};
use crate::scene::{self, ParticleKind, Room, SKY_PERIOD, Scene, SceneDrawParams, Weather};
use crate::sprite::{
    self, BACK, CREATURES, HAPPY, HATS, HUNGRY, IDLE, PROPS, Quirk, REACH, ROOM_THEMES, SAD, SICK, SIT, SPECIES,
    TIRED, TOYS, TREATS, TRINKETS, WALK, WALL_DECORS, YAWN, species_fav_toy, species_quirk,
};

const CHOOSE_SPOT: (i32, i32) = (120, CORE_Y + 202);
const WINDOW: (i32, i32) = (120, CORE_Y + 176);
const BY_LAMP: (i32, i32) = (162, CORE_Y + 186);
const CUSHION: (i32, i32) = (198, CORE_Y + 190);
const RUG: (i32, i32) = (120, CORE_Y + 202);
const CORNER: (i32, i32) = (68, CORE_Y + 192);
const PUPPETS: (i32, i32) = (150, CORE_Y + 171);

const PET_MIDDLE: i32 = 30;
const AOD_FLOOR_X: (i32, i32) = (64, 176);
const AOD_FLOOR_Y: (i32, i32) = (CORE_Y + 184, CORE_Y + 216);
const APP_FLOOR_X: (i32, i32) = (44, 196);
const APP_FLOOR_Y: (i32, i32) = (CORE_Y + 180, CORE_Y + 275);

const BALL_X: (i32, i32) = (26, 214);
const BALL_FLOOR_DEFAULT: i32 = CORE_Y + 208;

const MINUTE_US: u64 = 60_000_000;
const SAVE_EVERY_MINUTES: u32 = 10;
const IGNORED_US: u64 = 10 * 60_000_000;
const DIRTY_SAVE_DEBOUNCE_US: u64 = 3_000_000;

const MP_CD_PET_US: u64 = 1_500_000;
const MP_CD_GIFT_US: u64 = 3_000_000;
const MP_CD_POSTCARD_US: u64 = 2_000_000;
const MP_CD_WAVE_US: u64 = 1_000_000;
const MP_CD_BALL_PASS_US: u64 = 800_000;
const MP_CD_MUSIC_JAM_US: u64 = 4_000_000;

const DAY_S: u32 = 24 * 60 * 60;
const SUNRISE: u32 = 7 * 60 * 60;
const SUNSET: u32 = 19 * 60 * 60;
const BEDTIME: u32 = 22 * 60 * 60;
const AWAY_MAX_MINUTES: u32 = 7 * 24 * 60;

const LOW: i32 = 250;
const EMPTY: i32 = 100;
const FOOD_FRAMES: u32 = 115;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Emote {
    Heart,
    Note,
    Alert,
    Question,
    Dots,
}

const EMOTES: [&sprite::Icon; 5] = [
    &sprite::EMOTE_HEART,
    &sprite::EMOTE_NOTE,
    &sprite::EMOTE_ALERT,
    &sprite::EMOTE_QUESTION,
    &sprite::EMOTE_DOTS,
];

#[derive(Clone, Copy)]
enum Step {
    Walk(i32, i32, bool),
    Stand(u32),
    Pose(usize, u32),
    Hop(u32, i32, u32),
    Dance(u32),
    Eat(u32),
    Nap(u32),
    Sleep,
    ToBall,
    ToFly,
    ToLight,
    Gather,
    Release,
    Kick,
    BallIn,
    BallAway,
    ToyIn(u8),
    ToToy,
    LookHappyToy(u32),
    HopAtToy(u32, i32, u32),
    ToyAway,
    Emote(Emote, u32),
    Bubble(u8, u32),
    LampOff,
}

const PLAN_MAX: usize = 16;

struct FloorToy {
    toy_idx: usize,
    x: i32,
    y: i32,
    bounce: u32,
}

struct Ball {
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    floor_y: i32,
    interactive: bool,
    life: u32,
    kick_cooldown: u32,
    bonus_ring: Option<(i32, i32)>,
    coins_earned: u32,
    trail: [(i32, i32); 4],
}

struct FloorFood {
    treat_idx: usize,
    x: i32,
    y: i32,
    timer: u32,
    bites: u8,
    bite_clock: u32,
    from_right: bool,
    chomp_hop: u8,
}

struct DragState {
    start_x: i32,
    last_x: i32,
    last_y: i32,
    moved: i32,
    pet_rubs: u32,
    grabbed_ball: bool,
    pressed_hit: Option<Hit>,
}

/// Optional keyboard-cycled time-of-day preview override (`T` key).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TimePreview {
    Auto,
    Dawn,
    Day,
    Sunset,
    Evening,
    Dark,
}

impl TimePreview {
    fn next(self) -> Self {
        match self {
            TimePreview::Auto => TimePreview::Dawn,
            TimePreview::Dawn => TimePreview::Day,
            TimePreview::Day => TimePreview::Sunset,
            TimePreview::Sunset => TimePreview::Evening,
            TimePreview::Evening => TimePreview::Dark,
            TimePreview::Dark => TimePreview::Auto,
        }
    }

    fn label(self) -> &'static str {
        match self {
            TimePreview::Auto => "TIME: REAL CLOCK",
            TimePreview::Dawn => "TIME: DAWN",
            TimePreview::Day => "TIME: SUNNY DAY",
            TimePreview::Sunset => "TIME: GOLDEN SUNSET",
            TimePreview::Evening => "TIME: COZY EVENING",
            TimePreview::Dark => "TIME: MIDNIGHT",
        }
    }

    fn secs(self) -> Option<u32> {
        match self {
            TimePreview::Auto => None,
            TimePreview::Dawn => Some(7 * 3600 + 20 * 60),
            TimePreview::Day => Some(13 * 3600 + 30 * 60),
            TimePreview::Sunset => Some(18 * 3600 + 15 * 60),
            TimePreview::Evening => Some(20 * 3600 + 30 * 60),
            TimePreview::Dark => Some(23 * 3600 + 30 * 60),
        }
    }
}

pub struct Game {
    pub state: State,
    pub overlay: Overlay,
    pet: Pet,
    scene: Scene,
    log: Log,
    rng: Rng,
    plan: [Step; PLAN_MAX],
    plan_len: usize,
    plan_at: usize,
    emote: Option<(Emote, u32)>,
    bubble: Option<(u8, u32)>,
    food: Option<FloorFood>,
    ball: Option<Ball>,
    toy: Option<FloorToy>,
    preview_toy_bounce: u32,
    minigame: Option<ActiveMiniGame>,
    lamp_off: bool,
    chasing: usize,
    clock: u32,
    now: u64,
    last_interact: u64,
    minute_start: u64,
    since_save: u32,
    save_dirty: bool,
    last_dirty_save_us: u64,
    wall: Option<(u64, u32)>,
    time_preview: TimePreview,
    brush_mode: bool,
    brush_strokes: u32,
    tea_cd_until: u64,
    critter_cd_until: u64,
    musicbox_cd_until: u64,
    rally: u32,
    poke_streak: u32,
    poke_decay: u32,
    toast: Option<(String, u32)>,
    drag: Option<DragState>,
    cursor: Option<(i32, i32)>,
    pending_url: Option<&'static str>,
    net: NetManager,
    visitor: Option<VisitorPet>,
    visitor_pet_cd_until: u64,
    postcard_cd_until: u64,
    social_react_cd: u32,
    ball_pass_cd: u32,
    mp_next_pet_us: u64,
    mp_next_gift_us: u64,
    mp_next_postcard_us: u64,
    mp_next_wave_us: u64,
    mp_next_ball_pass_us: u64,
    mp_next_music_jam_us: u64,
    aod_interval_ms: u32,
    aod_serial: u32,
    text_buf: String,
    sound_queue: Vec<SoundCue>,
    pending_haptic: Option<HapticCue>,
    canvas: Canvas,
}

fn new_pet(index: usize) -> Pet {
    Pet::new(CREATURES[index % CREATURES.len()], CHOOSE_SPOT.0, CHOOSE_SPOT.1)
}

/// Compute the local calendar day index from `unix_now` (UTC seconds) and
/// `local_secs` (seconds since local midnight, `0..86400`), inferring the
/// signed local UTC offset so daily streaks/quests/plant watering reset at
/// local midnight rather than UTC midnight.
fn local_day_from(unix_now: u64, local_secs: u32) -> u64 {
    if unix_now == 0 {
        return 0;
    }
    let utc_secs = (unix_now % 86_400) as i64;
    let mut offset = (local_secs % DAY_S) as i64 - utc_secs;
    if offset > 43_200 {
        offset -= 86_400;
    } else if offset <= -43_200 {
        offset += 86_400;
    }
    (unix_now as i64 + offset).max(0) as u64 / 86_400
}

impl Game {
    pub fn new(first_pet: u32, local_secs: u32, seed: u32) -> Self {
        Self::new_with_save(first_pet, local_secs, seed, None)
    }

    /// Ephemeral non-persisting game instance (for headless screenshots & isolated unit tests).
    pub fn new_ephemeral(first_pet: u32, local_secs: u32, seed: u32) -> Self {
        let mut g = Self::build_from_state(State::fresh(first_pet), None, false, Log::ephemeral(), local_secs, seed);
        g.overlay = Overlay::None;
        g
    }

    pub fn new_with_save(
        first_pet: u32,
        local_secs: u32,
        seed: u32,
        save_path: Option<std::path::PathBuf>,
    ) -> Self {
        let (loaded, log) = match save_path {
            Some(path) => save::load_from(path),
            None => save::load(),
        };
        let (state, saved_at, first_time) = match loaded {
            Some((s, at)) => (s, at, false),
            None => (State::fresh(first_pet), None, true),
        };
        Self::build_from_state(state, saved_at, first_time, log, local_secs, seed)
    }

    fn build_from_state(
        mut state: State,
        saved_at: Option<u64>,
        first_time: bool,
        log: Log,
        local_secs: u32,
        seed: u32,
    ) -> Self {
        if state.diary.is_empty() && !first_time {
            state.log_diary(local_secs, "MOVED INTO THE COZY ROOM");
        }
        let pet = new_pet(state.pet as usize);
        let overlay = if first_time {
            Overlay::Pets { browsing: state.pet as usize, first_time: true, tab: PetsTab::Pets, page: 0 }
        } else {
            Overlay::None
        };
        if !(SUNRISE..SUNSET).contains(&local_secs) {
            state.night_visits = state.night_visits.saturating_add(1);
        } else {
            state.day_visits = state.day_visits.saturating_add(1);
        }
        let now_unix = save::unix_now();
        state.decay_care_heat(now_unix);
        let streak_reward = state.refresh_daily(local_day_from(now_unix, local_secs));
        let theme = state.theme as usize;
        let weather = state.weather;
        let mut g = Game {
            overlay,
            pet,
            scene: Scene::new(theme, Room::Day, weather, seed, 0, local_secs),
            state,
            log,
            rng: Rng::new(seed),
            plan: [Step::Stand(0); PLAN_MAX],
            plan_len: 0,
            plan_at: 0,
            emote: None,
            bubble: None,
            food: None,
            ball: None,
            toy: None,
            preview_toy_bounce: 0,
            minigame: None,
            lamp_off: false,
            chasing: 0,
            clock: 0,
            now: 0,
            last_interact: 0,
            minute_start: 0,
            since_save: 0,
            save_dirty: false,
            last_dirty_save_us: 0,
            wall: Some((0, local_secs % DAY_S)),
            time_preview: TimePreview::Auto,
            brush_mode: false,
            brush_strokes: 0,
            tea_cd_until: 0,
            critter_cd_until: 0,
            musicbox_cd_until: 0,
            rally: 0,
            poke_streak: 0,
            poke_decay: 0,
            toast: None,
            drag: None,
            cursor: None,
            pending_url: None,
            net: NetManager::new(seed),
            visitor: None,
            visitor_pet_cd_until: 0,
            postcard_cd_until: 0,
            social_react_cd: 0,
            ball_pass_cd: 0,
            mp_next_pet_us: 0,
            mp_next_gift_us: 0,
            mp_next_postcard_us: 0,
            mp_next_wave_us: 0,
            mp_next_ball_pass_us: 0,
            mp_next_music_jam_us: 0,
            aod_interval_ms: 1_000,
            aod_serial: 0,
            text_buf: String::new(),
            sound_queue: Vec::with_capacity(16),
            pending_haptic: None,
            canvas: Canvas::new(ROOM_W, ROOM_H),
        };
        if let Some((days, bonus)) = streak_reward {
            g.show_toast(format!("DAY {days} STREAK! +{bonus}*"));
            g.log_memory(format!("DAY {days} CHECK-IN (+{bonus}*)"));
            g.play_sfx(SoundCue::CoinChime);
            g.save_now();
        }
        if let Some(at) = saved_at {
            let mins = (save::unix_now().saturating_sub(at) / 60) as u32;
            g.away(mins, seed);
            // Learned habit greeting: if you love Ball Rally and return after 20+ min, pet nudges the ball!
            if mins >= 20 && !g.state.asleep && g.state.ball_plays >= 5 && g.ball.is_none() {
                g.toss_ball();
                g.show_toast(format!("{} MISSED BALL RALLY!", g.state.display_name()));
            }
        } else {
            g.settle(seed);
        }
        g
    }

    fn play_sfx(&mut self, cue: SoundCue) {
        if !self.state.muted && self.sound_queue.len() < 32 {
            self.sound_queue.push(cue);
        }
    }

    fn trigger_haptic(&mut self, cue: HapticCue) {
        self.pending_haptic = Some(cue);
    }

    pub fn drain_sounds(&mut self) -> Vec<SoundCue> {
        std::mem::take(&mut self.sound_queue)
    }

    pub fn take_haptic(&mut self) -> Option<HapticCue> {
        self.pending_haptic.take()
    }

    pub fn is_muted(&self) -> bool {
        self.state.muted
    }

    pub fn is_raining(&self) -> bool {
        self.state.weather == Weather::Rain
    }

    pub fn set_aod_interval_ms(&mut self, interval_ms: u32) {
        self.aod_interval_ms = interval_ms.max(100);
    }

    /// Apply external live weather (e.g. Denial OS `org.denialwm.Weather1`) when Auto Weather is enabled.
    pub fn apply_external_weather(&mut self, weather: Weather) {
        if !self.state.auto_weather {
            return;
        }
        if self.state.weather != weather {
            self.state.weather = weather;
            self.scene.weather = weather;
            self.save_now();
        }
    }

    /// Quick home-widget Pet action (for interactive Android Home Screen widget buttons).
    pub fn widget_quick_pet(&mut self) {
        if self.state.asleep {
            self.wake();
        }
        self.pet.stroke();
        self.state.happy = (self.state.happy + 55).min(1000);
        self.state.pets_given = self.state.pets_given.saturating_add(1);
        self.record_quest(QUEST_PET, 1, false);
        self.add_bond(3);
        self.mood();
        self.log_memory("GOT A QUICK WIDGET PET ^");
        self.save_now();
    }

    /// Quick home-widget Snack action (feeds a free Onigiri right from the home widget).
    pub fn widget_quick_snack(&mut self) {
        if self.state.asleep {
            self.wake();
        }
        let treat = &TREATS[0];
        self.state.hunger = (self.state.hunger + treat.hunger).min(1000);
        self.state.happy = (self.state.happy + treat.happy).min(1000);
        self.state.energy = (self.state.energy + treat.energy).min(1000);
        self.record_quest(QUEST_FEED, 1, false);
        self.add_bond(4);
        self.mood();
        self.log_memory("HAD A QUICK WIDGET SNACK");
        self.save_now();
    }

    pub fn force_decor_preview(&mut self, prop_right: Option<u8>, wall_decor: Option<u8>) {
        if let Some(pr) = prop_right {
            self.state.prop_right = pr % PROPS.len() as u8;
            self.state.unlocked_props |= 1 << self.state.prop_right;
        }
        if let Some(wd) = wall_decor {
            self.state.wall_decor = wd % WALL_DECORS.len() as u8;
            self.state.unlocked_wall_decors |= 1 << self.state.wall_decor;
        }
    }

    pub fn force_text_input_preview(&mut self, kind: TextInputKind, text: &str) {
        self.overlay = Overlay::TextInput { kind };
        self.text_buf = text.to_owned();
    }

    pub fn force_shooting_star_preview(&mut self) {
        self.scene.trigger_shooting_star();
    }

    /// Preview helper for headless screenshot verification of every screen & theme!
    #[allow(clippy::too_many_arguments)]
    pub fn force_preview(
        &mut self,
        pet_override: Option<u32>,
        room: Option<Room>,
        weather: Option<Weather>,
        theme: Option<u8>,
        hat: Option<u8>,
        prop: Option<u8>,
        sunset: bool,
        overlay: Option<Overlay>,
        start_game: Option<u8>,
        seed: u32,
    ) {
        if let Some(p) = pet_override {
            let idx = (p as usize) % CREATURES.len();
            self.state.pet = idx as u32;
            self.pet = new_pet(idx);
        }
        if let Some(th) = theme {
            self.state.theme = th % ROOM_THEMES.len() as u8;
            self.state.unlocked_themes |= 1 << self.state.theme;
            self.scene.set_theme(self.state.theme as usize);
        }
        if let Some(h) = hat {
            self.state.hat = h % HATS.len() as u8;
            self.state.unlocked_hats |= 1 << self.state.hat;
        }
        if let Some(p) = prop {
            self.state.prop = p % PROPS.len() as u8;
            self.state.unlocked_props |= 1 << self.state.prop;
        }
        if let Some(w) = weather {
            self.state.weather = w;
            self.scene.weather = w;
        }
        self.overlay = overlay.unwrap_or(Overlay::None);
        if let Some(r) = room {
            match r {
                Room::Day => {
                    self.state.lamp_override = None;
                    self.state.asleep = false;
                    self.lamp_off = false;
                    let secs = if sunset { 18 * 3600 + 15 * 60 } else { 13 * 3600 + 30 * 60 };
                    self.wall = Some((self.now, secs));
                }
                Room::Evening => {
                    self.state.lamp_override = Some(true);
                    self.state.asleep = false;
                    self.lamp_off = false;
                    self.wall = Some((self.now, 20 * 3600 + 30 * 60));
                }
                Room::Dark => {
                    self.state.lamp_override = Some(false);
                    self.state.asleep = true;
                    self.lamp_off = true;
                    self.wall = Some((self.now, 23 * 3600 + 15 * 60));
                }
            }
            self.settle(seed);
        }
        if matches!(self.overlay, Overlay::Pets { .. } | Overlay::Wardrobe { .. } | Overlay::PurchaseConfirm { .. })
            && !self.state.asleep
        {
            self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
            self.pet.stand(None);
        }
        match start_game {
            Some(1) => self.start_catch_game(),
            Some(2) => self.start_melody_game(),
            Some(3) => self.start_battle(),
            _ => {}
        }
    }

    /// Preview helper for rendering a mid-eat bite stage on the floor.
    pub fn force_bite_preview(&mut self, treat_idx: usize, bites: u8) {
        self.state.asleep = false;
        self.pet.place(104, RUG.1);
        self.pet.eat(FOOD_FRAMES);
        self.food = Some(FloorFood {
            treat_idx: treat_idx % TREATS.len(),
            x: 136,
            y: RUG.1,
            timer: FOOD_FRAMES,
            bites: bites.min(3),
            bite_clock: 0,
            from_right: false,
            chomp_hop: 0,
        });
    }

    /// Preview helper for visual verification of a pet admiring & playing with a floor toy.
    pub fn force_toy_preview(&mut self, toy_idx: usize) {
        let idx = toy_idx % TOYS.len();
        self.state.unlocked_toys |= 1 << idx;
        self.state.asleep = false;
        self.ball = None;
        self.food = None;
        self.toy = Some(FloorToy { toy_idx: idx, x: 132, y: RUG.1 + 5, bounce: 10 });
        self.pet.place(108, RUG.1 + 3);
        let flip = self.pet.flip_for_target(132);
        self.pet.pose(HAPPY, Some(180), flip);
        self.emote = Some((Emote::Heart, 180));
        self.scene.spawn(ParticleKind::Sparkle, 132, RUG.1 - 12, 5);
        self.scene.spawn(ParticleKind::Heart, 120, RUG.1 - 28, 4);
    }

    pub fn active_toy(&self) -> Option<usize> {
        self.toy.as_ref().map(|t| t.toy_idx)
    }

    pub fn is_ball_game(&self) -> bool {
        self.ball.as_ref().is_some_and(|b| b.interactive)
    }

    pub fn is_brush_mode(&self) -> bool {
        self.brush_mode
    }

    pub fn is_pet_hopping(&self) -> bool {
        self.pet.hopping()
    }

    fn disable_brush(&mut self) {
        self.brush_mode = false;
        self.brush_strokes = 0;
    }

    /// Preview helper for visual verification of a live two-pet playdate.
    pub fn force_playdate_preview(&mut self, friend_species: usize, friend_hat: u8) {
        let sp_idx = friend_species % CREATURES.len();
        let name = SPECIES[sp_idx].name.to_owned();
        self.pet.place(84, CORE_Y + 202);
        self.pet.pose(HAPPY, Some(120), false);
        self.emote = Some((Emote::Heart, 120));
        let mut vis = VisitorPet::new(name, sp_idx, friend_hat, 4, 156, CORE_Y + 206);
        vis.cheer(0);
        self.visitor = Some(vis);
    }

    /// Preview helper for visual verification of the live shop preview & confirm purchase dialog.
    pub fn force_purchase_preview(&mut self, item: PurchaseItem, preview_light: Option<Room>) {
        // Ensure the targeted item is locked so the confirm dialog renders authentically.
        match item {
            PurchaseItem::Hat(idx) => self.state.unlocked_hats &= !(1u16 << (idx % HATS.len())),
            PurchaseItem::Room(idx) => self.state.unlocked_themes &= !(1u8 << (idx % ROOM_THEMES.len())),
            PurchaseItem::Prop { idx, .. } => self.state.unlocked_props &= !(1u8 << (idx % PROPS.len())),
            PurchaseItem::WallDecor(idx) => self.state.unlocked_wall_decors &= !(1u8 << (idx % WALL_DECORS.len())),
            PurchaseItem::Toy(idx) => self.state.unlocked_toys &= !(1u8 << (idx % TOYS.len())),
        }
        self.ball = None;
        self.food = None;
        self.open_purchase_preview(item, preview_light);
    }

    /// Cleanly stop multiplayer sockets (called when closing the interactive window
    /// to return to the 0% CPU AOD daemon, or when pausing the Android Activity).
    pub fn pause_multiplayer(&mut self) {
        if self.save_dirty {
            self.save_now();
        }
        self.net.stop();
        self.visitor = None;
        if matches!(self.overlay, Overlay::Friends { .. } | Overlay::PurchaseConfirm { .. }) {
            self.overlay = Overlay::None;
            if self.scene.theme != self.state.theme as usize {
                self.scene.set_theme(self.state.theme as usize);
            }
        }
    }

    pub fn is_multiplayer_active(&self) -> bool {
        self.net.is_active()
    }

    pub fn is_lan_active(&self) -> bool {
        self.net.is_active() && !self.net.is_relay()
    }

    /// Handle system Back navigation (Android Back button / Escape).
    /// Exits an active minigame or closes the current overlay cleanly (restoring
    /// previewed pet/room/brush state) and returns `true` when consumed, or
    /// `false` if already on the main room (or mandatory first-time adoption).
    pub fn handle_back(&mut self) -> bool {
        if self.minigame.is_some() {
            self.play_sfx(SoundCue::UiBack);
            self.minigame = None;
            self.drag = None;
            self.next_step();
            return true;
        }
        match self.overlay {
            Overlay::None => {
                if self.brush_mode {
                    self.disable_brush();
                    self.play_sfx(SoundCue::UiBack);
                    true
                } else {
                    false
                }
            }
            Overlay::PurchaseConfirm { .. } => {
                self.handle_hud(Hit::PurchaseCancel);
                true
            }
            Overlay::TextInput { .. } => {
                self.handle_hud(Hit::TextCancel);
                true
            }
            Overlay::Pets { first_time: true, .. } => false,
            Overlay::Pets { first_time: false, .. } => {
                self.play_sfx(SoundCue::UiBack);
                self.handle_hud(Hit::AdoptClose);
                true
            }
            Overlay::Wardrobe { .. } => {
                self.play_sfx(SoundCue::UiBack);
                if self.scene.theme != self.state.theme as usize {
                    self.scene.set_theme(self.state.theme as usize);
                }
                self.handle_hud(Hit::WardrobeClose);
                true
            }
            Overlay::Toys => {
                self.handle_hud(Hit::ToysClose);
                true
            }
            Overlay::Friends { .. } => {
                self.play_sfx(SoundCue::UiBack);
                self.handle_hud(Hit::FriendsClose);
                true
            }
            Overlay::Treats { .. } | Overlay::Games | Overlay::Care => {
                self.play_sfx(SoundCue::UiBack);
                self.disable_brush();
                self.overlay = Overlay::None;
                true
            }
        }
    }

    /// Check if the save file on disk was modified externally since our last
    /// load/save (e.g. by the Android Home Screen widget). If newer, reload
    /// `State` and refresh pet, scene, mood, and overlay sanity cleanly.
    pub fn reload_save_if_newer(&mut self) -> bool {
        let Some((mut state, _saved_at)) = self.log.reload_if_newer() else {
            return false;
        };
        self.save_dirty = false;
        self.since_save = 0;
        let now_unix = save::unix_now();
        state.decay_care_heat(now_unix);
        let streak_reward = state.refresh_daily(self.local_day());

        let pet_changed = state.pet != self.state.pet;
        let theme_changed = state.theme != self.state.theme;
        let weather_changed = state.weather != self.state.weather;
        let sleep_changed = state.asleep != self.state.asleep;
        self.state = state;

        if pet_changed {
            let (cx, feet) = (self.pet.cx(), self.pet.feet());
            self.pet = new_pet(self.state.pet as usize);
            if self.state.asleep {
                self.pet.place(CUSHION.0, CUSHION.1);
                self.pet.sleep(None);
                self.lamp_off = true;
            } else {
                self.pet.place(cx, feet);
            }
        } else if sleep_changed {
            if self.state.asleep {
                self.pet.place(CUSHION.0, CUSHION.1);
                self.pet.sleep(None);
                self.lamp_off = true;
            } else {
                self.wake();
            }
        }

        if theme_changed
            && !matches!(
                self.overlay,
                Overlay::PurchaseConfirm { item: PurchaseItem::Room(_), peek_orig: false, .. }
            )
        {
            self.scene.set_theme(self.state.theme as usize);
        }
        if weather_changed {
            self.scene.weather = self.state.weather;
        }
        match self.state.lamp_override {
            Some(false) => self.lamp_off = true,
            Some(true) => self.lamp_off = false,
            None => {}
        }

        match self.overlay {
            Overlay::Pets { first_time: true, .. } => {
                self.overlay = Overlay::None;
                if !self.state.asleep {
                    self.next_step();
                }
            }
            Overlay::Pets { first_time: false, tab, page, .. } if pet_changed => {
                self.overlay = Overlay::Pets {
                    browsing: self.state.pet as usize,
                    first_time: false,
                    tab,
                    page,
                };
            }
            Overlay::PurchaseConfirm { item, .. } if item.is_owned(&self.state) => {
                if self.scene.theme != self.state.theme as usize {
                    self.scene.set_theme(self.state.theme as usize);
                }
                self.overlay = item.return_overlay();
            }
            _ => {}
        }

        self.mood();
        if let Some((days, bonus)) = streak_reward {
            self.show_toast(format!("DAY {days} STREAK! +{bonus}*"));
            self.log_memory(format!("DAY {days} CHECK-IN (+{bonus}*)"));
            self.play_sfx(SoundCue::CoinChime);
            self.save_now();
        }
        true
    }

    fn local_profile(&self) -> LocalProfile {
        let sp = self.state.pet as usize % SPECIES.len();
        LocalProfile {
            species: sp as u8,
            hat: self.state.hat,
            theme: self.state.theme,
            bond_level: self.state.bond_level().min(u16::MAX as u32) as u16,
            name: self.state.display_name().to_owned(),
        }
    }

    fn mp_hit_state(&self) -> MpHitState {
        let banner = if self.net.incoming_invite().is_some() {
            BannerKind::Invite
        } else if self.visitor.is_some() {
            BannerKind::Playing
        } else {
            BannerKind::None
        };
        MpHitState {
            banner,
            peer_count: self.net.peers().len(),
            connected: self.visitor.is_some(),
            outgoing: self.net.outgoing_invite_name().is_some(),
        }
    }

    fn hud_multiplayer<'a>(net: &'a NetManager, visitor: &'a Option<VisitorPet>) -> HudMultiplayer<'a> {
        let (visitor_name, visitor_species, visitor_hat, visitor_bond) = match visitor {
            Some(v) => (Some(v.name.as_str()), v.species, v.hat, v.bond_level),
            None => (None, 0, 0, 1),
        };
        HudMultiplayer {
            active: net.is_active(),
            via_relay: net.is_relay(),
            relay_status: net.relay_status(),
            room_code: net.room_code(),
            peers: net.peers(),
            incoming_invite: net.incoming_invite().map(|i| &i.peer),
            outgoing_name: net.outgoing_invite_name(),
            visitor_name,
            visitor_species,
            visitor_hat,
            visitor_bond,
            rtt_ms: net.session().and_then(|s| s.rtt_ms),
            error: net.last_error(),
        }
    }

    fn begin_playdate(&mut self, peer: crate::net::PeerInfo, is_host: bool) {
        let (my_x, vis_x) = if is_host { (86, 156) } else { (156, 86) };
        self.state.record_guest(peer.species);
        let vis = VisitorPet::new(
            peer.name.clone(),
            peer.species as usize,
            peer.hat,
            peer.bond_level,
            vis_x,
            CORE_Y + 202,
        );
        self.visitor = Some(vis);
        if self.state.asleep {
            self.wake();
        }
        if !self.is_eating() && self.minigame.is_none() {
            self.start_plan(&[
                Step::Walk(my_x, CORE_Y + 202, true),
                Step::Emote(Emote::Heart, 80),
                Step::Hop(2, 12, 22),
                Step::Stand(80),
            ]);
        }
        self.play_sfx(SoundCue::FriendArrival);
        self.trigger_haptic(HapticCue::Chime);
        self.scene.spawn(ParticleKind::Heart, vis_x, CORE_Y + 170, 8);
        self.scene.spawn(ParticleKind::Sparkle, vis_x, CORE_Y + 172, 10);
        self.show_toast(format!("^ {} VISITED!", peer.name));
        self.log_memory(format!("PLAYDATE WITH {}!", peer.name));
        self.save_now();
    }

    fn mark_save_dirty(&mut self) {
        self.save_dirty = true;
    }

    fn handle_net_event(&mut self, ev: NetEvent) {
        match ev {
            NetEvent::InviteReceived(peer) => {
                self.play_sfx(SoundCue::FriendArrival);
                self.trigger_haptic(HapticCue::Chime);
                self.scene.spawn(ParticleKind::Sparkle, 120, CORE_Y + 80, 8);
                self.show_toast(format!("^ {} INVITES YOU!", peer.name));
            }
            NetEvent::Connected { peer, is_host } => {
                self.overlay = Overlay::None;
                self.begin_playdate(peer, is_host);
            }
            NetEvent::Disconnected { name, reason } => {
                if self.save_dirty {
                    self.save_now();
                }
                if let Some(vis) = self.visitor.take() {
                    self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 8);
                }
                let msg = match reason {
                    DisconnectReason::Left => format!("{name} HEADED HOME!"),
                    DisconnectReason::Declined => format!("{name} IS BUSY NOW"),
                    DisconnectReason::Busy => format!("{name} IS IN A VISIT"),
                    DisconnectReason::TimedOut => format!("{name} LOST SIGNAL"),
                };
                self.show_toast(msg);
            }
            NetEvent::RemoteState(sync) => {
                if let Some(vis) = self.visitor.as_mut() {
                    vis.apply_sync(&sync);
                }
            }
            NetEvent::FriendPettedMe { from_name } => {
                if self.now < self.mp_next_pet_us {
                    return;
                }
                self.mp_next_pet_us = self.now.saturating_add(MP_CD_PET_US);
                if self.state.asleep {
                    self.wake();
                }
                self.pet.stroke();
                if !self.is_eating() && !self.pet.walking() {
                    self.pet.hop(1, 10, 22);
                }
                self.state.happy = (self.state.happy + 24).min(1000);
                self.add_bond(3);
                self.mood();
                self.play_sfx(SoundCue::PetChirp { species: self.state.pet as u8, variant: (self.clock % 3) as u8 });
                self.trigger_haptic(HapticCue::SoftPurr);
                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 5);
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 4);
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "+PAL PET ^", rgb(255, 128, 180));
                self.show_toast(format!("{from_name} PETTED YOU ^"));
            }
            NetEvent::GiftReceived { from_name, treat_idx, card_idx: _ } => {
                if self.now < self.mp_next_gift_us {
                    return;
                }
                self.mp_next_gift_us = self.now.saturating_add(MP_CD_GIFT_US);
                let idx = treat_idx % TREATS.len();
                let treat = &TREATS[idx];
                self.add_bond(6);
                self.state.happy = (self.state.happy + 45).min(1000);
                self.mood();
                if !self.is_eating() && self.minigame.is_none() {
                    if self.state.asleep {
                        self.wake();
                    }
                    self.state.hunger = (self.state.hunger + treat.hunger).min(1000);
                    self.state.energy = (self.state.energy + treat.energy).min(1000);
                    self.state.treats_tried |= 1u16 << idx;
                    let px = self.pet.cx();
                    let py = self.pet.feet().clamp(AOD_FLOOR_Y.0, APP_FLOOR_Y.1 - 10);
                    let fx = if px > 120 { px - 34 } else { px + 34 };
                    let from_right = fx < px;
                    self.food = Some(FloorFood {
                        treat_idx: idx,
                        x: fx,
                        y: py,
                        timer: FOOD_FRAMES + 90,
                        bites: 0,
                        bite_clock: 0,
                        from_right,
                        chomp_hop: 0,
                    });
                    let stand_x = if from_right { fx + 20 } else { fx - 20 };
                    self.start_plan(&[
                        Step::Emote(Emote::Heart, 45),
                        Step::Walk(stand_x, py, true),
                        Step::Eat(FOOD_FRAMES),
                        Step::Emote(Emote::Heart, 65),
                        Step::Hop(2, 12, 22),
                        Step::Stand(50),
                    ]);
                } else if treat.cost > 0 {
                    self.state.pantry[idx] = self.state.pantry[idx].saturating_add(1);
                }
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 10);
                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 6);
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "GIFT! +6^", rgb(255, 206, 86));
                self.show_toast(format!("{from_name} SENT {}!", treat.name));
                self.log_memory(format!("GOT {} FROM {}!", treat.name, from_name));
                self.mark_save_dirty();
            }
            NetEvent::PostcardReceived { from_name, card_idx } => {
                if self.now < self.mp_next_postcard_us {
                    return;
                }
                self.mp_next_postcard_us = self.now.saturating_add(MP_CD_POSTCARD_US);
                let card = &POSTCARDS[card_idx % POSTCARDS.len()];
                if let Some(vis) = self.visitor.as_mut() {
                    vis.cheer(card.emote);
                    self.scene.spawn(ParticleKind::Heart, vis.cx(), vis.head(), 5);
                    self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 6);
                }
                self.state.happy = (self.state.happy + 20).min(1000);
                self.add_bond(3);
                self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 4);
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "POSTCARD ^", rgb(135, 224, 255));
                self.show_toast(format!("{from_name}: {}", card.toast));
                self.log_memory(format!("{from_name} {}", card.diary));
                self.mark_save_dirty();
            }
            NetEvent::WaveReceived { from_name, emote } => {
                if self.now < self.mp_next_wave_us {
                    return;
                }
                self.mp_next_wave_us = self.now.saturating_add(MP_CD_WAVE_US);
                if let Some(vis) = self.visitor.as_mut() {
                    vis.cheer(emote % 5);
                    self.scene.spawn(ParticleKind::Heart, vis.cx(), vis.head(), 5);
                }
                if !self.state.asleep && !self.is_eating() {
                    self.pet.hop(1, 10, 22);
                    self.emote = Some((Emote::Heart, 65));
                }
                self.play_sfx(SoundCue::PostcardChime);
                self.trigger_haptic(HapticCue::LightTick);
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 5);
                self.show_toast(format!("{from_name} WAVED ^"));
            }
            NetEvent::BallPassed { from_name, x, y, vx, vy, rally } => {
                if self.now < self.mp_next_ball_pass_us {
                    return;
                }
                self.mp_next_ball_pass_us = self.now.saturating_add(MP_CD_BALL_PASS_US);
                if self.state.asleep {
                    self.wake();
                }
                let bx = (x as i32).clamp(BALL_X.0 + 4, BALL_X.1 - 4);
                let by = (y as i32).clamp(CORE_Y + 60, APP_FLOOR_Y.1);
                let floor_y = (by + 24).clamp(CORE_Y + 196, CORE_Y + 236);
                let ring = (self.rng.range(64, 176), CORE_Y + self.rng.range(92, 138));
                self.rally = self.rally.max(rally as u32);
                self.ball = Some(Ball {
                    x: bx * 16,
                    y: by * 16,
                    vx: (vx as i32).clamp(-120, 120),
                    vy: (vy as i32).clamp(-115, 40),
                    floor_y,
                    interactive: true,
                    life: 1500,
                    kick_cooldown: 16,
                    bonus_ring: Some(ring),
                    coins_earned: 0,
                    trail: [(bx, by - 12); 4],
                });
                self.plan_len = 0;
                self.plan_at = 0;
                self.bubble = None;
                self.scene.gather(None);
                self.food = None;
                self.toy = None;
                self.pet.stand(None);
                self.ball_pass_cd = 45;
                self.play_sfx(SoundCue::BallBounce { rally: self.rally });
                self.trigger_haptic(HapticCue::Bounce);
                self.scene.spawn(ParticleKind::Sparkle, bx, by - 12, 8);
                self.show_toast(format!("{from_name} PASSED THE BALL!"));
            }
            NetEvent::MusicJamReceived { from_name } => {
                if self.now < self.mp_next_music_jam_us {
                    return;
                }
                self.mp_next_music_jam_us = self.now.saturating_add(MP_CD_MUSIC_JAM_US);
                self.play_sfx(SoundCue::MusicBoxLullaby);
                self.trigger_haptic(HapticCue::Sparkle);
                if let Some(vis) = self.visitor.as_mut() {
                    vis.cheer(1);
                    self.scene.spawn(ParticleKind::Note, vis.cx(), vis.head(), 6);
                }
                if !self.state.asleep && !self.is_eating() && self.minigame.is_none() {
                    self.start_plan(&[
                        Step::Emote(Emote::Note, 180),
                        Step::Dance(180),
                        Step::Emote(Emote::Heart, 60),
                        Step::Stand(40),
                    ]);
                }
                self.state.happy = (self.state.happy + 35).min(1000);
                self.add_bond(4);
                self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 6);
                self.show_toast(format!("DUO JAM WITH {from_name} *"));
                self.log_memory(format!("DANCED WITH {}!", from_name));
                self.mark_save_dirty();
            }
        }
    }

    fn poll_multiplayer(&mut self) {
        if !self.net.is_active() {
            if let Some(vis) = self.visitor.as_mut() {
                vis.tick();
            }
            return;
        }
        let now_ms = self.now / 1_000;
        let profile = self.local_profile();
        let events = self.net.poll(now_ms, &profile);
        for ev in events {
            self.handle_net_event(ev);
        }

        if let Some(vis) = self.visitor.as_mut() {
            vis.tick();
            if self.social_react_cd > 0 {
                self.social_react_cd -= 1;
            } else if !self.state.asleep
                && !vis.asleep()
                && self.food.is_none()
                && (self.pet.cx() - vis.cx()).abs() < 54
                && (self.pet.feet() - vis.feet()).abs() < 24
            {
                self.social_react_cd = 260;
                self.emote = Some((Emote::Heart, 60));
                self.scene.spawn(ParticleKind::Heart, (self.pet.cx() + vis.cx()) / 2, self.pet.head() - 6, 3);
            }
        }

        if self.net.session().is_some() {
            let v = self.pet.shown();
            let emote = self.emote.map_or(0, |(e, _)| e as u8 + 1);
            let sync = PetSync {
                cx: v.cx as i16,
                feet: v.feet as i16,
                lift: v.lift as i16,
                frame: v.frame as u8,
                flip: v.flip,
                squash: v.squash as i8,
                species: (self.state.pet as usize % CREATURES.len()) as u8,
                hat: self.state.hat,
                asleep: self.pet.asleep(),
                petted: self.pet.is_petted(),
                emote,
            };
            self.net.send_state_if_due(now_ms, sync);
        }
    }

    fn gift_treat_to_friend(&mut self, idx: usize) {
        let Some(friend_name) = self.visitor.as_ref().map(|v| v.name.clone()) else {
            self.show_toast("JOIN A PLAYDATE FIRST!");
            return;
        };
        let idx = idx % TREATS.len();
        let treat = &TREATS[idx];
        if treat.cost == 0 {
            // Onigiri is always free to share!
        } else if self.state.pantry[idx] > 0 {
            self.state.pantry[idx] -= 1;
        } else if self.state.coins >= treat.cost {
            self.state.coins -= treat.cost;
        } else {
            self.show_toast(format!("NEED *{} (ONIGIRI IS FREE!)", treat.cost));
            return;
        }

        self.net.send_gift_treat(idx as u8, 0);
        self.add_bond(6);
        self.state.happy = (self.state.happy + 30).min(1000);
        self.record_quest(QUEST_FEED, 1, false);
        if let Some(vis) = self.visitor.as_mut() {
            vis.cheer(0);
            self.scene.spawn(ParticleKind::Heart, vis.cx(), vis.head(), 7);
            self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 8);
            self.scene.spawn_popup(vis.cx(), vis.head() - 8, "GIFT! +6^", rgb(255, 206, 86));
        }
        self.show_toast(format!("GIFTED {} TO {}!", treat.name, friend_name));
        self.log_memory(format!("GIFTED {} TO {}!", treat.name, friend_name));
        self.overlay = Overlay::None;
        self.save_now();
    }

    fn send_postcard_to_friend(&mut self, idx: usize) {
        let Some(friend_name) = self.visitor.as_ref().map(|v| v.name.clone()) else {
            self.show_toast("JOIN A PLAYDATE FIRST!");
            return;
        };
        let now_unix = save::unix_now();
        if now_unix < self.postcard_cd_until {
            self.show_toast("POSTCARD SENT! WAIT A SEC");
            return;
        }
        self.postcard_cd_until = now_unix + 2;
        let idx = idx % POSTCARDS.len();
        let card = &POSTCARDS[idx];
        self.net.send_postcard(idx as u8);
        self.add_bond(2);
        if let Some(vis) = self.visitor.as_mut() {
            vis.cheer(card.emote);
            self.scene.spawn(ParticleKind::Heart, vis.cx(), vis.head(), 5);
        }
        self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 4);
        self.show_toast(format!("SENT: {}", card.toast));
        self.log_memory(format!("SENT CARD TO {}!", friend_name));
        self.overlay = Overlay::None;
        self.save_now();
    }

    pub fn seed_demo_data(&mut self) {
        self.state.trinkets = 0b0011_1111;
        self.state.bond = 340;
        self.state.coins = 385;
        self.state.pantry = [0, 2, 1, 3, 1, 2, 0, 1, 0];
        self.state.unlocked_hats = 0b0000_0111_1111;
        self.state.unlocked_themes = 0b0011_1111;
        self.state.unlocked_props = 0b0001_1111;
        self.state.unlocked_wall_decors = 0b0001_1111;
        self.state.unlocked_toys = 0b0001_0111;
        self.state.guest_species = vec![15, 7, 14, 19];
        self.state.plant_stage = 3;
        self.state.streak_days = 4;
        self.state.quest_ids = [QUEST_PET, QUEST_FEED, QUEST_RALLY];
        self.state.quest_prog = [5, 1, 2];
        self.state.quest_done = 0b001;
        self.state.best_rally = 7;
        self.state.best_catch = 180;
        self.state.best_melody = 4;
        self.state.diary.clear();
        self.state.log_diary(7 * 3600 + 40 * 60, "WATERED THE POTTED PLANT");
        self.state.log_diary(8 * 3600 + 15 * 60, "HARVESTED A BERRY TART!");
        self.state.log_diary(9 * 3600 + 15 * 60, "SUNBATHED IN A WARM BEAM");
        self.state.log_diary(12 * 3600 + 30 * 60, "ATE FAVORITE TREAT!");
        self.state.log_diary(14 * 3600 + 5 * 60, "CHASED A SUNNY BUTTERFLY");
        self.state.log_diary(19 * 3600 + 45 * 60, "PLAYED SHADOW PUPPETS");
        self.state.log_diary(20 * 3600 + 20 * 60, "HIT A 7X BALL RALLY!");
        self.state.log_diary(21 * 3600 + 10 * 60, "WISHED ON A SHOOTING STAR!");
    }

    pub fn recommended_aod_hint_ms(&self) -> u32 {
        if self.state.asleep && self.lamp_off { 15_000 } else { 1_000 }
    }

    pub fn is_sick(&self) -> bool {
        let s = &self.state;
        [s.hunger, s.happy, s.energy].iter().filter(|&&v| v < EMPTY).count() >= 2
    }

    pub fn save_now(&mut self) {
        self.since_save = 0;
        self.save_dirty = false;
        self.last_dirty_save_us = self.now;
        self.log.save(&self.state);
    }

    fn log_memory(&mut self, text: impl Into<String>) {
        let secs = self.time_of_day().unwrap_or(12 * 3600);
        self.state.log_diary(secs, text);
    }

    fn settle(&mut self, seed: u32) {
        self.plan_len = 0;
        self.plan_at = 0;
        self.food = None;
        self.ball = None;
        self.toy = None;
        self.lamp_off = matches!(self.state.lamp_override, Some(false));
        if self.state.asleep && !matches!(self.overlay, Overlay::Pets { first_time: true, .. }) {
            self.pet.place(CUSHION.0, CUSHION.1);
            self.pet.sleep(None);
            self.lamp_off = true;
        }
        let local = self.time_of_day().unwrap_or(12 * 3600);
        self.scene = Scene::new(self.state.theme as usize, self.room(), self.state.weather, seed, self.sky(), local);
        self.mood();
        if !matches!(self.overlay, Overlay::Pets { first_time: true, .. }) && !self.state.asleep {
            self.next_step();
        }
    }

    pub fn set_time_of_day(&mut self, now: u64, seconds: u32) {
        self.wall = Some((now, seconds % DAY_S));
    }

    fn real_local_secs(&self) -> Option<u32> {
        self.wall.map(|(at, seconds)| {
            let since = (self.now as i64 - at as i64).div_euclid(1_000_000);
            (seconds as i64 + since).rem_euclid(DAY_S as i64) as u32
        })
    }

    fn local_day(&self) -> u64 {
        let unix = save::unix_now();
        match self.real_local_secs() {
            Some(local_secs) => local_day_from(unix, local_secs),
            None => unix / 86_400,
        }
    }

    fn time_of_day(&self) -> Option<u32> {
        if let Some(s) = self.time_preview.secs() {
            return Some(s);
        }
        self.real_local_secs()
    }

    fn night(&self) -> bool {
        self.time_of_day().is_some_and(|t| !(SUNRISE..SUNSET).contains(&t))
    }

    fn bed(&self) -> bool {
        let quirk = species_quirk(self.state.pet as usize);
        let late_bed = if quirk == Quirk::Nocturnal || self.state.is_night_owl() {
            23 * 3600 + 30 * 60
        } else {
            BEDTIME
        };
        self.time_of_day().is_some_and(|t| !(SUNRISE..late_bed).contains(&t))
    }

    pub fn away(&mut self, minutes: u32, seed: u32) {
        if matches!(self.overlay, Overlay::Pets { first_time: true, .. }) || minutes == 0 {
            self.settle(seed);
            return;
        }
        let wall = self.wall;
        for m in (0..minutes.min(AWAY_MAX_MINUTES)).rev() {
            let back = (m as u64 * 60 % DAY_S as u64) as u32;
            self.wall = wall.map(|(at, seconds)| (at, (seconds + DAY_S - back) % DAY_S));
            self.minute();
        }
        self.wall = wall;
        if minutes >= 30 {
            self.log_memory("WAITED FOR YOU ON THE RUG");
        }
        self.save_now();
        self.settle(seed);
    }

    fn room(&self) -> Room {
        if matches!(self.overlay, Overlay::Pets { first_time: true, .. }) {
            return Room::Day;
        }
        if self.time_preview == TimePreview::Dark {
            return Room::Dark;
        }
        if let Some(lamp_on) = self.state.lamp_override {
            if self.night() || self.state.asleep || self.state.energy < LOW {
                return if lamp_on { Room::Evening } else { Room::Dark };
            }
            if !lamp_on {
                return Room::Dark;
            }
        }
        if self.state.asleep && self.lamp_off {
            Room::Dark
        } else if self.state.asleep || self.state.energy < LOW || self.night() {
            Room::Evening
        } else {
            Room::Day
        }
    }

    fn sky(&self) -> u32 {
        if let Some(t) = self.time_of_day() {
            let (start, length) =
                if self.night() { (SUNSET, DAY_S - SUNSET + SUNRISE) } else { (SUNRISE, SUNSET - SUNRISE) };
            let into = (t + DAY_S - start) % DAY_S;
            return (into as u64 * SKY_PERIOD as u64 / length as u64) as u32;
        }
        self.state.age * 60 + ((self.now - self.minute_start) / 1_000_000) as u32
    }

    fn mood(&mut self) {
        let s = &self.state;
        let needs = [(s.hunger, HUNGRY), (s.happy, SAD), (s.energy, TIRED)];
        let (lowest, face) = needs.into_iter().min_by_key(|(level, _)| *level).unwrap();
        let mood = if self.is_sick() {
            SICK
        } else if lowest < LOW && !matches!(self.overlay, Overlay::Pets { first_time: true, .. }) {
            face
        } else {
            IDLE
        };
        self.pet.set_mood(mood);
    }

    fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), 150));
    }

    fn add_bond(&mut self, amount: u32) {
        let prev_lvl = self.state.bond_level();
        self.state.bond = self.state.bond.saturating_add(amount);
        let new_lvl = self.state.bond_level();
        if new_lvl > prev_lvl {
            self.play_sfx(SoundCue::LevelUp);
            self.trigger_haptic(HapticCue::Sparkle);
            self.show_toast(format!("BOND LV.{new_lvl}: {}!", self.state.bond_title()));
            self.log_memory(format!("REACHED BOND LV.{new_lvl}!"));
            self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 8);
            self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 8);
        }
        self.check_trinkets();
    }

    fn record_quest(&mut self, quest_id: u8, amount: u32, highwater: bool) {
        if let Some((spec, sweep)) = self.state.advance_quest(quest_id, amount, highwater) {
            self.play_sfx(SoundCue::QuestComplete);
            self.trigger_haptic(HapticCue::Chime);
            self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 12);
            self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 6);
            if sweep {
                self.show_toast(format!("ALL QUESTS DONE! +{}*", spec.coins + 25));
                self.log_memory("CLEARED ALL DAILY QUESTS!");
            } else {
                self.show_toast(format!("QUEST DONE! +{}*", spec.coins));
                self.log_memory(format!("QUEST: {}!", spec.title));
            }
            self.add_bond(spec.bond);
        }
    }

    fn unlock_trinket(&mut self, idx: usize) {
        let bit = 1u8 << idx;
        if (self.state.trinkets & bit) == 0 {
            self.state.trinkets |= bit;
            self.state.coins += 15;
            self.show_toast(format!("SHELF: {} (+15*)", TRINKETS[idx].name));
            self.log_memory(format!("EARNED {}!", TRINKETS[idx].name));
            self.scene.spawn(ParticleKind::Sparkle, 120, 112, 12);
            self.save_now();
        }
    }

    fn check_trinkets(&mut self) {
        if self.state.pets_given >= 5 {
            self.unlock_trinket(0);
        }
        if self.state.treats_tried.count_ones() >= 5 {
            self.unlock_trinket(1);
        }
        if self.scene.room == Room::Evening {
            self.unlock_trinket(2);
        }
        if self.state.bond_level() >= 3 {
            self.unlock_trinket(3);
        }
        if self.state.best_rally >= 5 || self.state.best_catch >= 120 || self.state.best_melody >= 3 {
            self.unlock_trinket(5);
        }
    }

    // ---- autonomous plans ---------------------------------------------------

    fn start_plan(&mut self, steps: &[Step]) {
        let n = steps.len().min(PLAN_MAX);
        self.plan[..n].copy_from_slice(&steps[..n]);
        self.plan_len = n;
        self.plan_at = 0;
        self.bubble = None;
        self.emote = None;
        self.scene.gather(None);
        self.next_step();
    }

    fn next_step(&mut self) {
        loop {
            if self.plan_at == self.plan_len {
                if self.state.asleep
                    || self.minigame.is_some()
                    || self.is_ball_game()
                    || matches!(
                        self.overlay,
                        Overlay::Pets { .. } | Overlay::Wardrobe { .. } | Overlay::PurchaseConfirm { .. }
                    )
                {
                    return;
                }
                self.choose_plan();
            }
            let step = self.plan[self.plan_at];
            self.plan_at += 1;
            let p = &mut self.pet;
            match step {
                Step::Walk(x, y, fast) => p.walk_to(x, y, fast),
                Step::Stand(n) => p.stand(Some(n)),
                Step::Pose(f, n) => p.pose(f, Some(n), false),
                Step::Hop(count, height, period) => p.hop(count, height, period),
                Step::Dance(n) => p.dance(n),
                Step::Eat(n) => p.eat(n),
                Step::Nap(n) => p.sleep(Some(n)),
                Step::Sleep => p.sleep(None),
                Step::ToBall => {
                    let Some(b) = &self.ball else { continue };
                    let bx = b.x >> 4;
                    let side = if p.cx() <= bx { -1 } else { 1 };
                    p.walk_to((bx + side * 28).clamp(AOD_FLOOR_X.0, AOD_FLOOR_X.1), b.floor_y, false);
                }
                Step::ToFly => {
                    let (x, y) = self.scene.fly(self.chasing);
                    p.walk_to(x.clamp(AOD_FLOOR_X.0, AOD_FLOOR_X.1), (y + 40).clamp(AOD_FLOOR_Y.0, AOD_FLOOR_Y.1), true);
                }
                Step::ToLight => {
                    let Some((x, feet)) = self.scene.sunny_spot(PET_MIDDLE * 2, AOD_FLOOR_X, AOD_FLOOR_Y) else {
                        continue;
                    };
                    p.walk_to(x, feet, false);
                }
                Step::Gather => {
                    self.scene.gather(Some((p.cx(), p.feet() - PET_MIDDLE)));
                    continue;
                }
                Step::Release => {
                    self.scene.gather(None);
                    continue;
                }
                Step::Kick => {
                    if let Some(b) = &mut self.ball {
                        let dir = if (b.x >> 4) >= p.cx() { 1 } else { -1 };
                        b.vx = dir * self.rng.range(42, 68);
                        b.vy = -self.rng.range(24, 40);
                    }
                    continue;
                }
                Step::BallIn => {
                    let x = self.rng.range(86, 154);
                    self.ball = Some(Ball {
                        x: x * 16,
                        y: BALL_FLOOR_DEFAULT * 16,
                        vx: 0,
                        vy: 0,
                        floor_y: BALL_FLOOR_DEFAULT,
                        interactive: false,
                        life: 900,
                        kick_cooldown: 0,
                        bonus_ring: None,
                        coins_earned: 0,
                        trail: [(x, BALL_FLOOR_DEFAULT - 12); 4],
                    });
                    continue;
                }
                Step::BallAway => {
                    if self.ball.as_ref().is_some_and(|b| !b.interactive) {
                        self.ball = None;
                    }
                    continue;
                }
                Step::ToyIn(toy_idx) => {
                    let idx = (toy_idx as usize) % TOYS.len();
                    let toward_center = if p.cx() >= 120 { -1 } else { 1 };
                    let tx = (p.cx() + toward_center * 24).clamp(80, 160);
                    let ty = (p.feet().clamp(CORE_Y + 194, CORE_Y + 214) + 2).min(CORE_Y + 216);
                    self.toy = Some(FloorToy { toy_idx: idx, x: tx, y: ty, bounce: 20 });
                    self.scene.spawn(ParticleKind::Sparkle, tx, ty - 14, 5);
                    self.scene.spawn(ParticleKind::DustPuff, tx, ty - 1, 3);
                    self.play_sfx(SoundCue::ToyPlay { toy: idx as u8 });
                    continue;
                }
                Step::ToToy => {
                    let Some(t) = &self.toy else { continue };
                    let side = if p.cx() <= t.x { -1 } else { 1 };
                    let target_x = (t.x + side * 22).clamp(AOD_FLOOR_X.0, AOD_FLOOR_X.1);
                    let target_y = (t.y - 2).clamp(AOD_FLOOR_Y.0, AOD_FLOOR_Y.1);
                    p.walk_to(target_x, target_y, false);
                }
                Step::LookHappyToy(n) => {
                    if let Some(t) = &mut self.toy {
                        t.bounce = t.bounce.max(14);
                        let flip = p.flip_for_target(t.x);
                        p.pose(HAPPY, Some(n), flip);
                        self.scene.spawn(ParticleKind::Heart, (p.cx() + t.x) / 2, p.head() - 4, 2);
                    } else {
                        p.pose(HAPPY, Some(n), false);
                    }
                }
                Step::HopAtToy(count, height, period) => {
                    if let Some(t) = &mut self.toy {
                        t.bounce = 22;
                        let toy_idx = t.toy_idx as u8;
                        let tx = t.x;
                        let ty = t.y;
                        let flip = p.flip_for_target(tx);
                        p.hop_facing(count, height, period, flip);
                        self.scene.spawn(ParticleKind::Sparkle, tx, ty - 16, 4);
                        self.scene.spawn(ParticleKind::Heart, p.cx(), p.head() - 4, 3);
                        self.play_sfx(SoundCue::ToyPlay { toy: toy_idx });
                    } else {
                        p.hop(count, height, period);
                    }
                }
                Step::ToyAway => {
                    if let Some(t) = self.toy.take() {
                        self.scene.spawn(ParticleKind::DustPuff, t.x, t.y - 2, 3);
                    }
                    continue;
                }
                Step::Emote(e, n) => {
                    self.emote = Some((e, n));
                    continue;
                }
                Step::Bubble(kind, n) => {
                    self.bubble = Some((kind, n));
                    continue;
                }
                Step::LampOff => {
                    self.lamp_off = true;
                    continue;
                }
            }
            return;
        }
    }

    fn floor_spot(&mut self) -> (i32, i32) {
        (self.rng.range(AOD_FLOOR_X.0, AOD_FLOOR_X.1), self.rng.range(AOD_FLOOR_Y.0, AOD_FLOOR_Y.1))
    }

    fn choose_plan(&mut self) {
        let s = &self.state;
        let (hunger, happy, energy) = (s.hunger, s.happy, s.energy);
        let ignored = self.now.saturating_sub(self.last_interact) >= IGNORED_US;
        let r = self.rng.range(0, 100);
        let affinity = SPECIES[s.pet as usize % SPECIES.len()].affinity;
        let quirk = species_quirk(s.pet as usize);
        let (wx, wy) = self.floor_spot();
        let wander = [Step::Walk(wx, wy, false), Step::Stand(self.rng.range(120, 340) as u32)];
        let window = [
            Step::Walk(WINDOW.0, WINDOW.1, false),
            Step::Pose(BACK, self.rng.range(300, 560) as u32),
            Step::Stand(60),
        ];

        // Species quirk signature moments!
        if quirk == Quirk::Acrobat && !self.room().night() && happy > 550 && energy > 350 && r < 14 {
            self.log_memory("DID PLAYFUL ACROBAT HOPS!");
            self.start_plan(&[
                Step::Walk(RUG.0, RUG.1, true),
                Step::Hop(3, 18, 22),
                Step::Emote(Emote::Heart, 55),
                Step::Stand(50),
            ]);
            return;
        }
        if quirk == Quirk::Lounger && energy < 700 && r < 22 {
            self.log_memory("LOUNGED COZILY ON CUSHION");
            let n = self.rng.range(360, 620) as u32;
            self.start_plan(&[
                Step::Walk(CUSHION.0, CUSHION.1, false),
                Step::Pose(SIT, n),
                Step::Stand(50),
            ]);
            return;
        }
        if quirk == Quirk::Melodic && happy > 500 && r < 18 {
            self.log_memory("HUMMED A COZY MELODY");
            self.start_plan(&[
                Step::Walk(RUG.0, RUG.1, false),
                Step::Emote(Emote::Note, 190),
                Step::Dance(190),
                Step::Stand(50),
            ]);
            return;
        }
        if quirk == Quirk::Nocturnal && self.room().night() && r < 24 {
            self.log_memory("CHIRPED AT NIGHT FIREFLIES");
            self.chasing = self.rng.range(0, 7) as usize;
            self.start_plan(&[
                Step::Emote(Emote::Note, 50),
                Step::ToFly,
                Step::Hop(2, 14, 24),
                Step::Emote(Emote::Heart, 55),
                Step::Stand(60),
            ]);
            return;
        }

        if self.is_sick() && r < 75 {
            self.log_memory("FELT UNWELL, WANTED TEA");
            self.start_plan(&[Step::Walk(RUG.0, RUG.1, false), Step::Bubble(2, 320), Step::Stand(320)]);
            return;
        }
        if hunger < LOW && r < 68 {
            self.log_memory("DAYDREAMED ABOUT SNACKS");
            self.start_plan(&[Step::Walk(RUG.0, RUG.1 - 4, false), Step::Bubble(0, 300), Step::Stand(300)]);
            return;
        }
        if happy < LOW && r < 62 {
            self.log_memory("HOPED YOU WOULD PLAY");
            self.start_plan(&[Step::Walk(RUG.0, RUG.1, false), Step::Bubble(1, 280), Step::Stand(280)]);
            return;
        }

        // Autonomous Toy Play: pet decides to bring out one of the player's bought toys,
        // looks at it happily, and bounces with joy (visible in both App and AOD)!
        if self.state.unlocked_toys != 0 && energy > 200 {
            let toy_chance = if self.room() == Room::Evening { 24 } else { 28 };
            if self.rng.range(0, 100) < toy_chance
                && let Some(toy_idx) = self.pick_owned_toy()
            {
                self.start_toy_play_plan(toy_idx, false);
                return;
            }
        }

        if self.scene.weather != Weather::Clear && r < 34 {
            let w_msg = if self.scene.weather == Weather::Rain { "WATCHED RAIN AT WINDOW" } else { "WATCHED SNOWFLAKES FALL" };
            self.log_memory(w_msg);
            self.start_plan(&window);
            return;
        }

        if self.room() == Room::Evening {
            let moonlit = self.scene.sunny_spot(PET_MIDDLE * 2, AOD_FLOOR_X, AOD_FLOOR_Y).is_some();
            let r_adj = if affinity == 4 && moonlit && r < 30 { 5 } else { r };
            match r_adj {
                0..14 if moonlit => {
                    self.log_memory("GAZED AT THE MOONLIGHT");
                    let n = self.rng.range(380, 680) as u32;
                    self.start_plan(&[Step::ToLight, Step::Pose(BACK, n), Step::Pose(SIT, 280), Step::Stand(30)]);
                }
                14..26 => {
                    self.log_memory("PLAYED SHADOW PUPPETS");
                    self.start_plan(&[
                        Step::Walk(PUPPETS.0, PUPPETS.1, false),
                        Step::Pose(REACH, 90),
                        Step::Pose(HAPPY, 70),
                        Step::Hop(2, 10, 24),
                        Step::Pose(WALK[1], 60),
                        Step::Dance(150),
                        Step::Pose(SIT, 120),
                        Step::Emote(Emote::Heart, 60),
                        Step::Stand(30),
                    ]);
                }
                26..38 => {
                    self.log_memory("HOSTED A FIREFLY VISIT");
                    let n = self.rng.range(460, 740) as u32;
                    self.start_plan(&[
                        Step::Walk(RUG.0, RUG.1, false),
                        Step::Gather,
                        Step::Pose(SIT, n),
                        Step::Emote(Emote::Heart, 60),
                        Step::Release,
                        Step::Stand(30),
                    ]);
                }
                38..56 => {
                    let x = BY_LAMP.0 + self.rng.range(-4, 5);
                    let n = self.rng.range(280, 480) as u32;
                    self.start_plan(&[Step::Walk(x, BY_LAMP.1, false), Step::Pose(SIT, n), Step::Stand(60)]);
                }
                56..66 => {
                    let n = self.rng.range(120, 240) as u32;
                    self.start_plan(&[Step::Pose(YAWN, 70), Step::Emote(Emote::Dots, 90), Step::Stand(n)]);
                }
                66..84 => {
                    self.log_memory("CHASED GLOWING FIREFLIES");
                    self.chasing = self.rng.range(0, 7) as usize;
                    self.start_plan(&[
                        Step::Emote(Emote::Alert, 50),
                        Step::Stand(25),
                        Step::ToFly,
                        Step::Hop(2, 14, 26),
                        Step::Emote(Emote::Question, 60),
                        Step::Stand(60),
                    ]);
                }
                _ => self.start_plan(&window),
            }
        } else if happy < 300 && ignored {
            self.start_plan(&[
                Step::Walk(CORNER.0, CORNER.1, false),
                Step::Emote(Emote::Dots, 180),
                Step::Pose(BACK, 540),
                Step::Stand(60),
            ]);
        } else if energy < 450 && r < 40 {
            self.log_memory("TOOK A COZY CUSHION NAP");
            let n = self.rng.range(540, 1300) as u32;
            self.start_plan(&[
                Step::Walk(CUSHION.0, CUSHION.1, false),
                Step::Pose(YAWN, 60),
                Step::Nap(n),
                Step::Stand(30),
            ]);
        } else {
            let content = hunger > 500 && happy > 500 && energy > 500;
            let sunny = self.scene.sunny_spot(PET_MIDDLE * 2, AOD_FLOOR_X, AOD_FLOOR_Y).is_some();
            let w_window = if content { 18 } else { 8 };
            let w_dance = if happy > 650 { if affinity == 2 { 22 } else { 12 } } else { 0 };
            let w_ball = if happy < 600 || affinity == 3 { 26 } else { 12 };
            let w_sun = if sunny {
                if energy < 600 || affinity == 0 { 24 } else { 12 }
            } else {
                0
            };
            let w_dust = if sunny { 10 } else { 0 };
            let r2 = r - w_window - w_dance - w_ball;
            if (0..w_sun).contains(&r2) {
                self.log_memory("SUNBATHED IN A WARM BEAM");
                let n = self.rng.range(380, 660) as u32;
                let nap = self.rng.range(540, 1000) as u32;
                self.start_plan(&[
                    Step::ToLight,
                    Step::Pose(SIT, n),
                    Step::ToLight,
                    Step::Pose(YAWN, 60),
                    Step::Nap(nap),
                    Step::Stand(30),
                ]);
            } else if (w_sun..w_sun + w_dust).contains(&r2) {
                self.log_memory("HOPPED AT SUNBEAM DUST");
                self.start_plan(&[
                    Step::ToLight,
                    Step::Emote(Emote::Alert, 40),
                    Step::Stand(20),
                    Step::Hop(3, 16, 26),
                    Step::Pose(REACH, 40),
                    Step::Hop(1, 16, 26),
                    Step::Emote(Emote::Heart, 60),
                    Step::Stand(60),
                ]);
            } else if r < w_window {
                self.start_plan(&window);
            } else if r < w_window + w_dance {
                self.log_memory("DANCED HAPPILY ON THE RUG");
                self.start_plan(&[
                    Step::Walk(RUG.0, RUG.1, false),
                    Step::Emote(Emote::Note, 240),
                    Step::Dance(240),
                    Step::Emote(Emote::Heart, 60),
                    Step::Stand(60),
                ]);
            } else if r < w_window + w_dance + w_ball {
                self.log_memory("KICKED THE BALL AROUND");
                let kick = [Step::ToBall, Step::Kick, Step::Hop(1, 6, 18)];
                let mut steps = [Step::BallIn; 12];
                for (i, k) in kick.iter().cycle().take(9).enumerate() {
                    steps[1 + i] = *k;
                }
                steps[10] = Step::Stand(60);
                steps[11] = Step::BallAway;
                self.start_plan(&steps);
            } else {
                self.start_plan(&wander);
            }
        }
    }

    fn pick_owned_toy(&mut self) -> Option<usize> {
        let mut owned = [0usize; TOYS.len()];
        let mut n = 0usize;
        for i in 0..TOYS.len() {
            if (self.state.unlocked_toys & (1 << i)) != 0 {
                owned[n] = i;
                n += 1;
            }
        }
        if n == 0 {
            return None;
        }
        let fav = species_fav_toy(self.state.pet as usize);
        if (self.state.unlocked_toys & (1 << fav)) != 0 && self.rng.range(0, 100) < 40 {
            return Some(fav);
        }
        Some(owned[self.rng.range(0, n as i32) as usize])
    }

    fn start_toy_play_plan(&mut self, toy_idx: usize, manual: bool) {
        let idx = toy_idx % TOYS.len();
        let toy = &TOYS[idx];
        let is_fav = species_fav_toy(self.state.pet as usize) == idx;
        self.food = None;
        self.ball = None;
        self.toy = None;
        self.rally = 0;
        let boost = if manual { 22 } else { 14 } + if is_fav { 10 } else { 0 };
        self.state.happy = (self.state.happy + boost).min(1000);
        self.mood();
        self.log_memory(format!("PLAYED WITH {}!", toy.name));
        self.start_plan(&[
            Step::ToyIn(idx as u8),
            Step::Emote(Emote::Alert, 35),
            Step::ToToy,
            Step::Emote(Emote::Heart, 95),
            Step::LookHappyToy(110),
            Step::HopAtToy(2, 12, 22),
            Step::Emote(Emote::Note, 110),
            Step::LookHappyToy(120),
            Step::HopAtToy(1, 14, 24),
            Step::Emote(Emote::Heart, 85),
            Step::LookHappyToy(95),
            Step::ToyAway,
            Step::Stand(40),
        ]);
    }

    /// Buy an unowned toy (if enough Star Coins) or pull out an owned toy for immediate play.
    pub fn buy_or_play_toy(&mut self, idx: usize) -> bool {
        let idx = idx % TOYS.len();
        let toy = &TOYS[idx];
        let bit = 1u8 << idx;
        let owned = (self.state.unlocked_toys & bit) != 0;
        if !owned {
            if self.state.coins < toy.cost {
                self.play_sfx(SoundCue::UiBack);
                self.show_toast(format!("NEED {}* (PLAY OR QUESTS!)", toy.cost));
                return false;
            }
            self.state.coins -= toy.cost;
            self.state.unlocked_toys |= bit;
            self.play_sfx(SoundCue::CoinChime);
            self.trigger_haptic(HapticCue::Sparkle);
            self.log_memory(format!("BOUGHT {}!", toy.name));
            self.show_toast(format!("BOUGHT {}!", toy.name));
        } else {
            let is_fav = species_fav_toy(self.state.pet as usize) == idx;
            self.trigger_haptic(HapticCue::LightTick);
            self.show_toast(if is_fav {
                format!("FAV TOY: {}!", toy.name)
            } else {
                format!("PLAYING WITH {}!", toy.name)
            });
        }
        self.disable_brush();
        self.overlay = Overlay::None;
        if self.state.asleep {
            self.wake();
        }
        if !self.is_eating() {
            self.start_toy_play_plan(idx, true);
        }
        self.save_now();
        true
    }

    fn bedtime(&mut self) {
        self.food = None;
        self.ball = None;
        self.toy = None;
        self.rally = 0;
        self.brush_mode = false;
        self.log_memory("TUCKED IN FOR THE NIGHT");
        self.start_plan(&[
            Step::Walk(BY_LAMP.0, BY_LAMP.1, false),
            Step::Pose(REACH, 50),
            Step::LampOff,
            Step::Stand(20),
            Step::Walk(CUSHION.0, CUSHION.1, false),
            Step::Sleep,
        ]);
    }

    fn wake(&mut self) {
        self.state.asleep = false;
        self.lamp_off = false;
        self.plan_len = 0;
        self.plan_at = 0;
        self.pet.wake();
    }

    // ---- mini-game starters & rewards ---------------------------------------

    fn start_catch_game(&mut self) {
        if self.state.energy < 120 {
            self.overlay = Overlay::None;
            self.show_toast("TOO TIRED TO PLAY! NAP OR SNACK!");
            return;
        }
        if self.state.asleep {
            self.wake();
        }
        self.overlay = Overlay::None;
        self.brush_mode = false;
        self.ball = None;
        self.food = None;
        self.toy = None;
        self.pet.place(120, CORE_Y + 214);
        self.pet.stand(None);
        self.minigame = Some(ActiveMiniGame::Catch(StarCatch::new()));
    }

    fn start_melody_game(&mut self) {
        if self.state.energy < 120 {
            self.overlay = Overlay::None;
            self.show_toast("TOO TIRED TO DANCE! NAP OR SNACK!");
            return;
        }
        if self.state.asleep {
            self.wake();
        }
        self.overlay = Overlay::None;
        self.brush_mode = false;
        self.ball = None;
        self.food = None;
        self.toy = None;
        self.pet.place(RUG.0, RUG.1);
        self.pet.stand(None);
        let m = MelodyOrbs::new(&mut self.rng);
        self.minigame = Some(ActiveMiniGame::Melody(m));
    }

    pub fn active_battle(&self) -> Option<&Battle> {
        match self.minigame.as_ref() {
            Some(ActiveMiniGame::Battle(b)) => Some(b),
            _ => None,
        }
    }

    fn start_battle(&mut self) {
        if self.state.energy < 100 {
            self.minigame = None;
            self.overlay = Overlay::None;
            self.show_toast("TOO TIRED TO BATTLE! NAP OR SNACK!");
            self.next_step();
            return;
        }
        if self.state.asleep {
            self.wake();
        }
        self.overlay = Overlay::None;
        self.disable_brush();
        self.drag = None;
        self.ball = None;
        self.food = None;
        self.toy = None;
        let (lv, xp_into, xp_need) = self.state.battle_level_progress();
        let b = Battle::new(
            self.state.pet as usize,
            self.state.display_name().to_owned(),
            self.state.hat,
            lv,
            xp_into,
            xp_need,
            self.state.battle_wins,
            &mut self.rng,
        );
        self.play_sfx(SoundCue::UiTap);
        self.minigame = Some(ActiveMiniGame::Battle(b));
    }

    fn apply_mini_reward(&mut self, reward: MiniReward, kind: u8) {
        self.state.coins = self.state.coins.saturating_add(reward.coins);
        self.state.happy = (self.state.happy + reward.happy).min(1000);
        self.state.energy = (self.state.energy - if kind == 1 { 60 } else { 50 }).max(0);
        if let Some(sc) = reward.best_catch {
            if sc > self.state.best_catch {
                self.state.best_catch = sc;
            }
            self.record_quest(QUEST_CATCH, sc, true);
        }
        if let Some(rd) = reward.best_melody {
            if rd > self.state.best_melody {
                self.state.best_melody = rd;
            }
            self.record_quest(QUEST_MELODY, rd, true);
        }
        // Strong mini-game runs drop a bonus gourmet treat into the pantry!
        if reward.score >= 160 || reward.best_melody.is_some_and(|r| r >= 4) {
            let prize = self.rng.range(1, TREATS.len() as i32 - 1) as usize;
            self.state.pantry[prize] = self.state.pantry[prize].saturating_add(1);
            self.show_toast(format!("PRIZE: +1 {} IN PANTRY!", TREATS[prize].short));
        }
        self.log_memory(format!("{} PTS:{} (+{}*)", reward.title, reward.score, reward.coins));
        self.add_bond(reward.bond);
        self.mood();
        self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 8);
        self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 10);
        self.pet.hop(2, 14, 24);
        self.save_now();
        self.minigame = Some(ActiveMiniGame::Summary { reward, kind });
    }

    // ---- direct input handling ----------------------------------------------

    pub fn pointer_down(&mut self, vp: Viewport, wx: f64, wy: f64) {
        let Some((rx, ry)) = vp.to_room(wx, wy) else { return };
        self.cursor = Some((rx, ry));
        self.last_interact = self.now;

        // Active mini-game input takes priority!
        if let Some(mg) = self.minigame.as_mut() {
            match mg {
                ActiveMiniGame::Summary { kind, .. } => {
                    let (again, done) = minigame::summary_rects(vp);
                    let k = *kind;
                    if again.contains(rx, ry) {
                        if k == 1 { self.start_catch_game() } else { self.start_melody_game() }
                    } else if done.contains(rx, ry) {
                        self.minigame = None;
                        self.next_step();
                    }
                    return;
                }
                ActiveMiniGame::Catch(sc) => {
                    if minigame::exit_rect(vp).contains(rx, ry) {
                        self.minigame = None;
                        self.next_step();
                        return;
                    }
                    sc.target_x = rx.clamp(28, ROOM_W - 28);
                    self.drag = Some(DragState {
                        start_x: rx,
                        last_x: rx,
                        last_y: ry,
                        moved: 0,
                        pet_rubs: 0,
                        grabbed_ball: false,
                        pressed_hit: None,
                    });
                    return;
                }
                ActiveMiniGame::Melody(m) => {
                    if minigame::exit_rect(vp).contains(rx, ry) {
                        self.minigame = None;
                        self.next_step();
                        return;
                    }
                    let (tapped, finished) = m.tap(rx, ry);
                    if let Some((orb, ok)) = tapped {
                        let (ox, oy) = MelodyOrbs::orb_center(orb);
                        if ok {
                            self.play_sfx(SoundCue::MelodyNote { orb: orb as u8 });
                            self.trigger_haptic(HapticCue::Chime);
                            self.scene.spawn(ParticleKind::Note, ox, oy, 4);
                            self.scene.spawn(ParticleKind::Sparkle, ox, oy, 5);
                            self.pet.pose(ORB_POSES[orb], Some(22), false);
                        } else {
                            self.play_sfx(SoundCue::MelodyWrong);
                            self.trigger_haptic(HapticCue::Bonk);
                            self.emote = Some((Emote::Question, 40));
                        }
                    }
                    if let Some(reward) = finished {
                        self.apply_mini_reward(reward, 2);
                    }
                    return;
                }
                ActiveMiniGame::Battle(b) => {
                    let tap = b.tap(vp, rx, ry);
                    let move_ok = match tap {
                        BattleTap::Move(i) => Some(b.choose_move(i)),
                        BattleTap::SpeedUp => {
                            b.speed_up();
                            None
                        }
                        _ => None,
                    };
                    match tap {
                        BattleTap::Run | BattleTap::Done => {
                            self.play_sfx(SoundCue::UiBack);
                            self.minigame = None;
                            self.next_step();
                        }
                        BattleTap::Move(_) => {
                            if move_ok == Some(true) {
                                self.play_sfx(SoundCue::UiTap);
                                self.trigger_haptic(HapticCue::LightTick);
                            } else {
                                self.play_sfx(SoundCue::UiBack);
                            }
                        }
                        BattleTap::Rematch => {
                            self.start_battle();
                        }
                        BattleTap::SpeedUp | BattleTap::None => {}
                    }
                    return;
                }
            }
        }

        // Check HUD hit first!
        if let Some(hit) = hud::hit_test(vp, self.overlay, self.mp_hit_state(), rx, ry) {
            self.drag = Some(DragState {
                start_x: rx,
                last_x: rx,
                last_y: ry,
                moved: 0,
                pet_rubs: 0,
                grabbed_ball: false,
                pressed_hit: Some(hit),
            });
            return;
        }

        // Close lightweight trays when tapping outside them in the room
        if matches!(self.overlay, Overlay::Treats { .. } | Overlay::Games | Overlay::Care) {
            self.overlay = Overlay::None;
        }

        if matches!(
            self.overlay,
            Overlay::Pets { .. }
                | Overlay::Wardrobe { .. }
                | Overlay::PurchaseConfirm { .. }
                | Overlay::Toys
                | Overlay::Friends { .. }
                | Overlay::TextInput { .. }
        ) {
            self.drag = Some(DragState {
                start_x: rx,
                last_x: rx,
                last_y: ry,
                moved: 0,
                pet_rubs: 0,
                grabbed_ball: false,
                pressed_hit: None,
            });
            return;
        }

        let grabbed_ball = self.ball.as_ref().is_some_and(|b| {
            let bx = b.x >> 4;
            let by = (b.y >> 4) - 12;
            (rx - bx).abs() <= 24 && (ry - by).abs() <= 24
        });

        self.drag = Some(DragState {
            start_x: rx,
            last_x: rx,
            last_y: ry,
            moved: 0,
            pet_rubs: 0,
            grabbed_ball,
            pressed_hit: None,
        });
    }

    pub fn pointer_move(&mut self, vp: Viewport, wx: f64, wy: f64) {
        let Some((rx, ry)) = vp.to_room(wx, wy) else { return };
        self.cursor = Some((rx, ry));

        if let Some(ActiveMiniGame::Catch(sc)) = self.minigame.as_mut() {
            if self.drag.is_some() {
                sc.target_x = rx.clamp(28, ROOM_W - 28);
            }
            return;
        }

        let Some(mut d) = self.drag.take() else { return };
        let dx = rx - d.last_x;
        let dy = ry - d.last_y;
        d.moved += dx.abs() + dy.abs();
        d.last_x = rx;
        d.last_y = ry;

        if d.pressed_hit.is_some()
            || matches!(
                self.overlay,
                Overlay::Pets { .. }
                    | Overlay::Wardrobe { .. }
                    | Overlay::PurchaseConfirm { .. }
                    | Overlay::Toys
                    | Overlay::Friends { .. }
                    | Overlay::TextInput { .. }
            )
        {
            self.drag = Some(d);
            return;
        }

        if d.grabbed_ball {
            self.disable_brush();
            if let Some(b) = &mut self.ball {
                if !b.interactive {
                    self.plan_len = 0;
                    self.plan_at = 0;
                    self.bubble = None;
                    self.scene.gather(None);
                    self.toy = None;
                }
                b.interactive = true;
                b.x = rx.clamp(BALL_X.0, BALL_X.1) * 16;
                b.y = (ry + 10).clamp(CORE_Y + 60, APP_FLOOR_Y.1) * 16;
                b.vx = (dx * 12).clamp(-140, 140);
                b.vy = (dy * 12).clamp(-140, 140);
                b.floor_y = ry.clamp(AOD_FLOOR_Y.0, APP_FLOOR_Y.1);
                b.life = 1400;
            }
            self.drag = Some(d);
            return;
        }

        // Petting or Sparkle-Brushing while dragging across the pet!
        if self.pet.hit_rect().contains(rx, ry) && d.moved >= 8 {
            if self.state.asleep {
                self.wake();
                self.show_toast("GOOD MORNING!");
            }
            self.pet.stroke();
            d.pet_rubs += 1;
            let now_unix = save::unix_now();
            if self.brush_mode {
                if d.pet_rubs.is_multiple_of(3) {
                    self.trigger_haptic(HapticCue::SoftPurr);
                    self.scene.spawn(ParticleKind::Bubble, rx, ry, 2);
                    self.scene.spawn(ParticleKind::Sparkle, rx, ry, 1);
                    self.brush_strokes += 1;
                    if self.brush_strokes >= 10 {
                        self.brush_strokes = 0;
                        match self.state.try_brush_reward(now_unix) {
                            Ok(_cd) => {
                                self.state.happy = (self.state.happy + 55).min(1000);
                                self.state.coins = self.state.coins.saturating_add(3);
                                self.add_bond(6);
                                self.mood();
                                self.play_sfx(SoundCue::CoinChime);
                                self.trigger_haptic(HapticCue::Sparkle);
                                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 8);
                                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 4);
                                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "SPARKLY! +3*", rgb(135, 232, 255));
                                self.show_toast("SO FLUFFY & SPARKLY! (+3*)");
                                self.save_now();
                            }
                            Err(rem) => {
                                self.show_toast(format!("ALL CLEAN! GROOM AGAIN IN {}S", rem));
                            }
                        }
                    }
                }
            } else if d.pet_rubs.is_multiple_of(5) {
                self.play_sfx(SoundCue::PetChirp { species: self.state.pet as u8, variant: (d.pet_rubs % 3) as u8 });
                self.trigger_haptic(HapticCue::SoftPurr);
                self.scene.spawn(ParticleKind::Heart, rx, ry - 8, 1);
                self.state.pets_given += 1;
                self.record_quest(QUEST_PET, 1, false);
                if let Ok((bond, coins, _cd)) = self.state.try_pet_reward(now_unix) {
                    self.state.happy = (self.state.happy + 22).min(1000);
                    self.state.coins = self.state.coins.saturating_add(coins);
                    self.add_bond(bond);
                    self.mood();
                    self.scene.spawn(ParticleKind::Sparkle, rx, ry, 1);
                    if coins > 0 {
                        self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "+^ +1*", rgb(255, 130, 180));
                    }
                }
            }
        } else if self.visitor.as_ref().is_some_and(|v| v.hit_rect().contains(rx, ry)) && d.moved >= 8 {
            self.disable_brush();
            if let Some(vis) = self.visitor.as_mut() {
                vis.stroke();
                d.pet_rubs += 1;
                if d.pet_rubs.is_multiple_of(5) {
                    let vx = vis.cx();
                    let vh = vis.head();
                    self.scene.spawn(ParticleKind::Heart, rx, ry - 8, 2);
                    let now_unix = save::unix_now();
                    if now_unix >= self.visitor_pet_cd_until {
                        self.visitor_pet_cd_until = now_unix + 2;
                        self.net.send_pet_friend();
                        self.add_bond(2);
                        self.scene.spawn_popup(vx, vh - 8, "+PAL ^", rgb(255, 130, 180));
                    }
                }
            }
        } else if self.brush_mode && d.moved % 12 == 0 {
            self.scene.spawn(ParticleKind::Bubble, rx, ry, 1);
        }

        self.drag = Some(d);
    }

    pub fn pointer_up(&mut self, vp: Viewport, wx: f64, wy: f64) {
        let pos = vp.to_room(wx, wy);
        let Some(d) = self.drag.take() else { return };
        let (rx, ry) = pos.unwrap_or((d.last_x, d.last_y));

        if let Some(hit) = d.pressed_hit {
            // Confirm release still near or on HUD button!
            if d.moved < 32 {
                self.handle_hud(hit);
            }
            return;
        }

        if let Overlay::Pets { browsing, first_time, tab: PetsTab::Pets, .. } = self.overlay {
            let swipe = rx - d.start_x;
            if swipe.abs() >= 28 {
                let n = CREATURES.len();
                let next = if swipe < 0 { (browsing + 1) % n } else { (browsing + n - 1) % n };
                self.select_browsing(next, first_time);
            }
            return;
        }

        if matches!(self.overlay, Overlay::PurchaseConfirm { .. }) {
            let swipe = rx - d.start_x;
            if swipe.abs() >= 28 {
                self.handle_hud(Hit::PurchaseCycle(if swipe < 0 { 1 } else { -1 }));
            }
            return;
        }

        if self.minigame.is_some()
            || matches!(
                self.overlay,
                Overlay::Wardrobe { .. }
                    | Overlay::PurchaseConfirm { .. }
                    | Overlay::Toys
                    | Overlay::Pets { .. }
                    | Overlay::Friends { .. }
                    | Overlay::TextInput { .. }
            )
        {
            return;
        }

        if d.grabbed_ball {
            self.disable_brush();
            if let Some(b) = &mut self.ball {
                if b.vx.abs() < 12 && b.vy.abs() < 12 {
                    b.vx = self.rng.range(-55, 56);
                    b.vy = -88;
                }
                b.life = 1400;
            }
            return;
        }

        if d.pet_rubs > 0 {
            self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "+HAPPY ^", rgb(255, 118, 174));
            self.save_now();
            return;
        }

        if d.moved < 18 {
            self.scene.spawn_ripple(rx, ry);
            self.handle_room_tap(rx, ry);
        }
    }

    pub fn key_press(&mut self, key: u32) {
        // Linux evdev keycodes:
        // Esc=1, 1..5=2..6, W=17, T=20, Enter=28, A=30, D=32, L=38, Space=57, Left=105, Right=106
        if let Some(ActiveMiniGame::Catch(sc)) = self.minigame.as_mut() {
            match key {
                105 | 30 => sc.target_x = (sc.target_x - 24).clamp(28, ROOM_W - 28),
                106 | 32 => sc.target_x = (sc.target_x + 24).clamp(28, ROOM_W - 28),
                1 => {
                    self.minigame = None;
                    self.next_step();
                }
                _ => {}
            }
            return;
        }
        if let Some(ActiveMiniGame::Battle(b)) = self.minigame.as_mut() {
            enum BattleKey {
                None,
                Exit,
                Rematch,
                MoveOk(bool),
            }
            let act = match key {
                1 => BattleKey::Exit,
                2..=5 => BattleKey::MoveOk(b.choose_move((key - 2) as usize)),
                28 | 57 => {
                    if matches!(b.phase, BattlePhase::Finished { .. }) {
                        BattleKey::Rematch
                    } else {
                        b.speed_up();
                        BattleKey::None
                    }
                }
                _ => BattleKey::None,
            };
            match act {
                BattleKey::Exit => {
                    self.play_sfx(SoundCue::UiBack);
                    self.minigame = None;
                    self.next_step();
                }
                BattleKey::Rematch => self.start_battle(),
                BattleKey::MoveOk(true) => {
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                }
                BattleKey::MoveOk(false) => self.play_sfx(SoundCue::UiBack),
                BattleKey::None => {}
            }
            return;
        }
        if self.minigame.is_some() {
            if key == 1 {
                self.minigame = None;
                self.next_step();
            }
            return;
        }
        match self.overlay {
            Overlay::PurchaseConfirm { .. } => {
                match key {
                    1 => self.handle_hud(Hit::PurchaseCancel),
                    28 | 57 => self.handle_hud(Hit::PurchaseConfirm),
                    105 | 30 => self.handle_hud(Hit::PurchaseCycle(-1)),
                    106 | 32 => self.handle_hud(Hit::PurchaseCycle(1)),
                    38 => self.handle_hud(Hit::PurchaseCycleLight),
                    _ => {}
                }
            }
            Overlay::TextInput { .. } => {
                match key {
                    1 => self.handle_hud(Hit::TextCancel),
                    14 => self.handle_hud(Hit::TextBackspace),
                    28 => self.handle_hud(Hit::TextConfirm),
                    57 => self.handle_hud(Hit::TextKey(' ')),
                    _ => {
                        if let Some(ch) = evdev_keycode_to_char(key) {
                            self.handle_hud(Hit::TextKey(ch));
                        }
                    }
                }
            }
            Overlay::Pets { browsing, first_time, tab: PetsTab::Pets, .. } => {
                let n = CREATURES.len();
                match key {
                    105 | 30 => self.select_browsing((browsing + n - 1) % n, first_time),
                    106 | 32 => self.select_browsing((browsing + 1) % n, first_time),
                    28 | 57 => self.handle_hud(Hit::AdoptConfirm),
                    1 if !first_time => self.handle_hud(Hit::AdoptClose),
                    _ => {}
                }
            }
            _ => match key {
                1 => {
                    self.overlay = Overlay::None;
                    self.disable_brush();
                }
                2 => self.handle_hud(Hit::Dock(0)),
                3 => self.handle_hud(Hit::Dock(1)),
                4 => self.handle_hud(Hit::Dock(2)),
                5 => self.handle_hud(Hit::Dock(3)),
                6 => self.handle_hud(Hit::Dock(4)),
                17 => self.cycle_weather(),
                33 => {
                    self.disable_brush();
                    if matches!(self.overlay, Overlay::Friends { .. }) {
                        self.overlay = Overlay::None;
                    } else {
                        self.overlay = Overlay::Friends { tab: FriendsTab::Nearby, page: 0 };
                        let _ = self.net.start_lan();
                    }
                }
                38 => self.toggle_lamp(),
                50 => self.handle_hud(Hit::TopMute),
                20 => {
                    self.disable_brush();
                    self.time_preview = self.time_preview.next();
                    self.show_toast(self.time_preview.label());
                }
                57 => self.toss_ball(),
                _ => {}
            },
        }
    }

    fn preview_toy_pos(&self) -> (i32, i32) {
        if self.state.asleep {
            (RUG.0, RUG.1 + 5)
        } else if let Some(food) = &self.food {
            let tx = if food.x >= 120 { 88 } else { 152 };
            (tx, RUG.1 + 8)
        } else {
            (138, RUG.1 + 5)
        }
    }

    fn open_purchase_preview(&mut self, item: PurchaseItem, preview_light: Option<Room>) {
        self.overlay = Overlay::PurchaseConfirm { item, preview_light, peek_orig: false };
        self.trigger_haptic(HapticCue::LightTick);
        match item {
            PurchaseItem::Hat(_) => {
                self.play_sfx(SoundCue::UiTap);
                if !self.state.asleep && !self.is_eating() {
                    self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
                    self.pet.hop(1, 8, 20);
                }
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 5);
            }
            PurchaseItem::Room(idx) => {
                self.play_sfx(SoundCue::UiTap);
                self.scene.set_theme(idx % ROOM_THEMES.len());
                self.scene.spawn(ParticleKind::Sparkle, 120, CORE_Y + 120, 10);
            }
            PurchaseItem::Prop { right, .. } => {
                self.play_sfx(SoundCue::UiTap);
                let pos = if right {
                    self.scene.bounce_prop_right();
                    scene::PROP_RIGHT_POS
                } else {
                    self.scene.bounce_prop();
                    scene::PROP_POS
                };
                self.scene.spawn(ParticleKind::Sparkle, pos.0, pos.1 - 12, 8);
            }
            PurchaseItem::WallDecor(_) => {
                self.play_sfx(SoundCue::UiTap);
                self.scene.spawn(ParticleKind::Sparkle, ROOM_W / 2, 146, 8);
            }
            PurchaseItem::Toy(idx) => {
                let idx = idx % TOYS.len();
                self.preview_toy_bounce = 20;
                self.play_sfx(SoundCue::ToyPlay { toy: idx as u8 });
                let (tx, ty) = self.preview_toy_pos();
                if !self.state.asleep && !self.is_eating() {
                    self.pet.place(104, RUG.1 + 2);
                    let flip = self.pet.flip_for_target(tx);
                    self.pet.pose(HAPPY, Some(120), flip);
                }
                self.scene.spawn(ParticleKind::Sparkle, tx, ty - 14, 6);
            }
        }
    }

    fn complete_purchase(&mut self, item: PurchaseItem) {
        if item.is_owned(&self.state) {
            if self.scene.theme != self.state.theme as usize {
                self.scene.set_theme(self.state.theme as usize);
            }
            self.overlay = item.return_overlay();
            return;
        }
        let cost = item.cost();
        if self.state.coins < cost {
            self.play_sfx(SoundCue::UiBack);
            self.show_toast(format!("NEED {}* (PLAY OR QUESTS!)", cost));
            return;
        }

        match item {
            PurchaseItem::Hat(idx) => {
                let idx = idx % HATS.len();
                let hat = &HATS[idx];
                self.state.coins -= hat.cost;
                self.state.unlocked_hats |= 1u16 << idx;
                self.state.hat = idx as u8;
                self.play_sfx(SoundCue::CoinChime);
                self.trigger_haptic(HapticCue::Sparkle);
                if !self.state.asleep && !self.is_eating() {
                    self.pet.hop(2, 14, 24);
                }
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 12);
                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 6);
                self.show_toast(format!("UNLOCKED {}!", hat.name));
                self.log_memory(format!("GOT A NEW {}!", hat.name));
                self.overlay = item.return_overlay();
                self.save_now();
            }
            PurchaseItem::Room(idx) => {
                let idx = idx % ROOM_THEMES.len();
                let th = &ROOM_THEMES[idx];
                self.state.coins -= th.cost;
                self.state.unlocked_themes |= 1u8 << idx;
                self.state.theme = idx as u8;
                self.scene.set_theme(idx);
                self.play_sfx(SoundCue::CoinChime);
                self.trigger_haptic(HapticCue::Sparkle);
                self.scene.spawn(ParticleKind::Sparkle, 120, CORE_Y + 120, 18);
                self.show_toast(format!("UNLOCKED {}!", th.name));
                self.log_memory(format!("DECORATED: {}!", th.name));
                self.overlay = item.return_overlay();
                self.save_now();
            }
            PurchaseItem::Prop { idx, right } => {
                let idx = idx % PROPS.len();
                let prop = &PROPS[idx];
                let pos = if right { scene::PROP_RIGHT_POS } else { scene::PROP_POS };
                self.state.coins -= prop.cost;
                self.state.unlocked_props |= 1u8 << idx;
                if right {
                    self.state.prop_right = idx as u8;
                    self.scene.bounce_prop_right();
                } else {
                    self.state.prop = idx as u8;
                    self.scene.bounce_prop();
                }
                self.play_sfx(SoundCue::CoinChime);
                self.trigger_haptic(HapticCue::Sparkle);
                self.scene.spawn(ParticleKind::Sparkle, pos.0, pos.1 - 12, 14);
                self.show_toast(format!("UNLOCKED {}!", prop.name));
                self.log_memory(format!("PLACED A {}!", prop.name));
                self.overlay = item.return_overlay();
                self.save_now();
            }
            PurchaseItem::WallDecor(idx) => {
                let idx = idx % WALL_DECORS.len();
                let wd = &WALL_DECORS[idx];
                self.state.coins -= wd.cost;
                self.state.unlocked_wall_decors |= 1u8 << idx;
                self.state.wall_decor = idx as u8;
                self.play_sfx(SoundCue::CoinChime);
                self.trigger_haptic(HapticCue::Sparkle);
                self.scene.spawn(ParticleKind::Sparkle, ROOM_W / 2, 146, 14);
                self.show_toast(format!("UNLOCKED {}!", wd.name));
                self.log_memory(format!("HUNG {} ON WALL!", wd.name));
                self.overlay = item.return_overlay();
                self.save_now();
            }
            PurchaseItem::Toy(idx) => {
                self.buy_or_play_toy(idx);
            }
        }
    }

    fn select_browsing(&mut self, idx: usize, first_time: bool) {
        self.overlay = Overlay::Pets { browsing: idx, first_time, tab: PetsTab::Pets, page: 0 };
        self.pet = new_pet(idx);
        self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
        self.pet.hop(1, 10, 22);
        self.play_sfx(SoundCue::PetChirp { species: idx as u8, variant: 0 });
    }

    fn handle_hud(&mut self, hit: Hit) {
        if !matches!(hit, Hit::Dock(2) | Hit::CareChoice(0) | Hit::TopMute) {
            self.disable_brush();
        }
        match hit {
            Hit::Dock(0) => {
                self.brush_mode = false;
                self.overlay = if matches!(self.overlay, Overlay::Treats { .. }) {
                    Overlay::None
                } else {
                    Overlay::Treats { page: 0 }
                };
            }
            Hit::Dock(1) => {
                self.brush_mode = false;
                self.overlay = if self.overlay == Overlay::Games { Overlay::None } else { Overlay::Games };
            }
            Hit::Dock(2) => {
                self.overlay = if self.overlay == Overlay::Care { Overlay::None } else { Overlay::Care };
            }
            Hit::Dock(3) => {
                self.brush_mode = false;
                self.overlay = Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 };
                if !self.state.asleep && !self.is_eating() {
                    self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
                    self.pet.stand(None);
                }
            }
            Hit::Dock(4) => {
                self.brush_mode = false;
                let cur = self.state.pet as usize;
                self.overlay = Overlay::Pets { browsing: cur, first_time: false, tab: PetsTab::Pets, page: 0 };
                if !self.state.asleep && !self.is_eating() {
                    self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
                    self.pet.stand(None);
                }
            }
            Hit::Dock(_) => {}
            Hit::TreatPage(delta) => {
                if let Overlay::Treats { page } = self.overlay {
                    let next = ((page as i8 + delta).rem_euclid(2)) as u8;
                    self.overlay = Overlay::Treats { page: next };
                }
            }
            Hit::Treat(idx) => {
                if self.feed_treat(idx) {
                    self.overlay = Overlay::None;
                }
            }
            Hit::GameChoice(0) => {
                self.overlay = Overlay::None;
                self.toss_ball();
            }
            Hit::GameChoice(1) => {
                self.brush_mode = false;
                self.play_sfx(SoundCue::UiTap);
                self.overlay = Overlay::Toys;
            }
            Hit::GameChoice(2) => self.start_battle(),
            Hit::GameChoice(3) => self.start_catch_game(),
            Hit::GameChoice(4) => self.start_melody_game(),
            Hit::GameChoice(_) => {
                self.brush_mode = false;
                self.overlay = Overlay::Friends { tab: FriendsTab::Nearby, page: 0 };
                if let Err(err) = self.net.start_lan() {
                    self.show_toast(err);
                }
            }
            Hit::ToyItem(idx) => {
                let idx = idx % TOYS.len();
                if (self.state.unlocked_toys & (1u8 << idx)) != 0 {
                    self.buy_or_play_toy(idx);
                } else {
                    self.open_purchase_preview(PurchaseItem::Toy(idx), None);
                }
            }
            Hit::ToysClose => {
                self.play_sfx(SoundCue::UiBack);
                self.overlay = Overlay::None;
            }
            Hit::CareChoice(0) => {
                self.overlay = Overlay::None;
                self.brush_mode = !self.brush_mode;
                self.brush_strokes = 0;
                if self.brush_mode {
                    let now_unix = save::unix_now();
                    self.state.decay_care_heat(now_unix);
                    if now_unix < self.state.brush_ready_at {
                        self.show_toast(format!("ALL CLEAN! READY IN {}S", self.state.brush_ready_at - now_unix));
                    } else {
                        self.show_toast("RUB PET TO GROOM!");
                    }
                }
            }
            Hit::CareChoice(1) => {
                self.overlay = Overlay::None;
                self.give_medicine();
            }
            Hit::CareChoice(2) => {
                self.overlay = Overlay::None;
                self.toggle_lamp();
            }
            Hit::CareChoice(_) => {
                self.overlay = Overlay::None;
                if self.state.asleep {
                    self.wake();
                    self.show_toast("STRETCH & WAKE UP!");
                    self.start_plan(&[Step::Pose(YAWN, 50), Step::Emote(Emote::Heart, 60), Step::Stand(40)]);
                    self.save_now();
                } else {
                    self.state.asleep = true;
                    self.show_toast("SWEET DREAMS...");
                    self.bedtime();
                    self.save_now();
                }
            }
            Hit::WardrobeTab(tab) => {
                self.overlay = Overlay::Wardrobe { tab, page: 0 };
            }
            Hit::WardrobePage(delta) => {
                if let Overlay::Wardrobe { tab, page } = self.overlay {
                    let next = ((page as i8 + delta).rem_euclid(2)) as u8;
                    self.overlay = Overlay::Wardrobe { tab, page: next };
                }
            }
            Hit::WardrobeClose => {
                self.overlay = Overlay::None;
                if !self.state.asleep && !self.is_eating() {
                    self.next_step();
                }
            }
            Hit::HatItem(idx) => {
                let idx = idx % HATS.len();
                let hat = &HATS[idx];
                let bit = 1u16 << idx;
                if (self.state.unlocked_hats & bit) != 0 {
                    self.state.hat = idx as u8;
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                    if !self.state.asleep && !self.is_eating() {
                        self.pet.hop(1, 10, 22);
                    }
                    self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 8);
                    self.show_toast(if idx == 0 { "HAT REMOVED".into() } else { format!("WEARING {}!", hat.name) });
                    self.save_now();
                } else {
                    self.open_purchase_preview(PurchaseItem::Hat(idx), None);
                }
            }
            Hit::ThemeItem(idx) => {
                let idx = idx % ROOM_THEMES.len();
                let th = &ROOM_THEMES[idx];
                let bit = 1u8 << idx;
                if (self.state.unlocked_themes & bit) != 0 {
                    self.state.theme = idx as u8;
                    self.scene.set_theme(idx);
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                    self.scene.spawn(ParticleKind::Sparkle, 120, CORE_Y + 120, 12);
                    self.show_toast(format!("ROOM: {}!", th.name));
                    self.save_now();
                } else {
                    self.open_purchase_preview(PurchaseItem::Room(idx), None);
                }
            }
            Hit::DecorSlot(slot) => {
                self.play_sfx(SoundCue::UiTap);
                self.overlay = Overlay::Wardrobe { tab: WardrobeTab::Decor, page: slot.min(2) };
            }
            Hit::PropItem(idx) => {
                let idx = idx % PROPS.len();
                let is_right = matches!(self.overlay, Overlay::Wardrobe { tab: WardrobeTab::Decor, page: 1 });
                let prop = &PROPS[idx];
                let bit = 1u8 << idx;
                let pos = if is_right { scene::PROP_RIGHT_POS } else { scene::PROP_POS };
                if (self.state.unlocked_props & bit) != 0 {
                    if is_right {
                        self.state.prop_right = idx as u8;
                        self.scene.bounce_prop_right();
                    } else {
                        self.state.prop = idx as u8;
                        self.scene.bounce_prop();
                    }
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                    self.scene.spawn(ParticleKind::Sparkle, pos.0, pos.1 - 12, 8);
                    self.show_toast(if idx == 0 {
                        if is_right { "RIGHT SPOT CLEARED".into() } else { "LEFT SPOT CLEARED".into() }
                    } else {
                        format!("{}: {}", prop.name, prop.desc)
                    });
                    self.save_now();
                } else {
                    self.open_purchase_preview(PurchaseItem::Prop { idx, right: is_right }, None);
                }
            }
            Hit::WallDecorItem(idx) => {
                let idx = idx % WALL_DECORS.len();
                let wd = &WALL_DECORS[idx];
                let bit = 1u8 << idx;
                if (self.state.unlocked_wall_decors & bit) != 0 {
                    self.state.wall_decor = idx as u8;
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                    self.scene.spawn(ParticleKind::Sparkle, ROOM_W / 2, 146, 10);
                    self.show_toast(if idx == 0 {
                        "WALL CLEARED".into()
                    } else {
                        format!("WALL: {}!", wd.name)
                    });
                    self.save_now();
                } else {
                    self.open_purchase_preview(PurchaseItem::WallDecor(idx), None);
                }
            }
            Hit::ShelfItem(idx) => {
                let tr = &TRINKETS[idx % TRINKETS.len()];
                let unlocked = (self.state.trinkets & (1 << idx)) != 0;
                if unlocked {
                    self.show_toast(format!("OWNED: {}", tr.name));
                } else {
                    self.show_toast(tr.hint);
                }
            }
            Hit::TopBond => {
                let cur = self.state.pet as usize;
                self.overlay = Overlay::Pets { browsing: cur, first_time: false, tab: PetsTab::Quests, page: 0 };
            }
            Hit::TopCoins => {
                self.overlay = Overlay::Wardrobe { tab: WardrobeTab::Hats, page: 0 };
                if !self.state.asleep && !self.is_eating() {
                    self.pet.place(CHOOSE_SPOT.0, CHOOSE_SPOT.1);
                    self.pet.stand(None);
                }
            }
            Hit::TopMute => {
                self.state.muted = !self.state.muted;
                if !self.state.muted {
                    self.play_sfx(SoundCue::UiTap);
                }
                self.trigger_haptic(HapticCue::LightTick);
                self.show_toast(if self.state.muted { "SOUND: MUTED" } else { "SOUND: ON *" });
                self.save_now();
            }
            Hit::TopWeather => self.cycle_weather(),
            Hit::PetsTab(tab) => {
                if let Overlay::Pets { browsing, first_time, .. } = self.overlay {
                    self.play_sfx(SoundCue::UiTap);
                    self.overlay = Overlay::Pets { browsing, first_time, tab, page: 0 };
                }
            }
            Hit::DiaryPage(delta) => {
                if let Overlay::Pets { browsing, first_time, tab: PetsTab::Diary, page } = self.overlay {
                    let total = self.state.diary.len().div_ceil(5).max(1) as i8;
                    let next = ((page as i8 + delta).rem_euclid(total)) as u8;
                    self.play_sfx(SoundCue::UiTap);
                    self.overlay = Overlay::Pets { browsing, first_time, tab: PetsTab::Diary, page: next };
                }
            }
            Hit::OpenRename => {
                self.play_sfx(SoundCue::UiTap);
                self.text_buf = self.state.nickname.clone();
                self.overlay = Overlay::TextInput { kind: TextInputKind::RenamePet };
            }
            Hit::OpenSupport => {
                const SUPPORT_URL: &str = "https://ko-fi.com/doctorlogix";
                #[cfg(target_os = "android")]
                let opened = {
                    self.pending_url = Some(SUPPORT_URL);
                    true
                };
                #[cfg(not(target_os = "android"))]
                let opened = {
                    let child = std::process::Command::new("xdg-open")
                        .arg(SUPPORT_URL)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .or_else(|_| {
                            std::process::Command::new("gio")
                                .args(["open", SUPPORT_URL])
                                .stdin(std::process::Stdio::null())
                                .stdout(std::process::Stdio::null())
                                .stderr(std::process::Stdio::null())
                                .spawn()
                        });
                    match child {
                        Ok(mut c) => {
                            let _ = std::thread::Builder::new()
                                .name("upaaod-reaper".into())
                                .spawn(move || {
                                    let _ = c.wait();
                                });
                            true
                        }
                        Err(_) => false,
                    }
                };
                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.feet() - 34, 6);
                self.show_toast(if opened { "OPENING KO-FI ^" } else { "KO-FI.COM/DOCTORLOGIX" });
            }
            Hit::AdoptPrev => {
                if let Overlay::Pets { browsing, first_time, .. } = self.overlay {
                    let n = CREATURES.len();
                    self.select_browsing((browsing + n - 1) % n, first_time);
                }
            }
            Hit::AdoptNext => {
                if let Overlay::Pets { browsing, first_time, .. } = self.overlay {
                    let n = CREATURES.len();
                    self.select_browsing((browsing + 1) % n, first_time);
                }
            }
            Hit::AdoptConfirm => {
                if let Overlay::Pets { browsing, .. } = self.overlay {
                    self.state.pet = browsing as u32;
                    self.pet = new_pet(browsing);
                    self.pet.place(RUG.0, RUG.1);
                    self.overlay = Overlay::None;
                    self.state.asleep = false;
                    self.log_memory(format!("{} MOVED IN!", SPECIES[browsing].name));
                    self.start_plan(&[Step::Emote(Emote::Heart, 90), Step::Hop(2, 14, 26), Step::Stand(60)]);
                    self.scene.spawn(ParticleKind::Heart, RUG.0, RUG.1 - 36, 8);
                    self.scene.spawn(ParticleKind::Sparkle, RUG.0, RUG.1 - 32, 10);
                    self.show_toast(format!("WELCOME {}!", SPECIES[browsing].name));
                    self.mood();
                    self.save_now();
                }
            }
            Hit::AdoptClose => {
                let cur = self.state.pet as usize;
                self.pet = new_pet(cur);
                self.overlay = Overlay::None;
                if self.state.asleep {
                    self.pet.place(CUSHION.0, CUSHION.1);
                    self.pet.sleep(None);
                } else {
                    self.pet.place(RUG.0, RUG.1);
                    self.mood();
                    self.next_step();
                }
            }
            Hit::ToggleLamp => self.toggle_lamp(),
            Hit::CycleWeather => self.cycle_weather(),
            Hit::FriendsTab(tab) => {
                self.overlay = Overlay::Friends { tab, page: 0 };
                if !self.net.is_active() {
                    let _ = self.net.start_lan();
                }
            }
            Hit::FriendsPage(delta) => {
                if let Overlay::Friends { tab, page } = self.overlay {
                    let next = ((page as i8 + delta).rem_euclid(2)) as u8;
                    self.overlay = Overlay::Friends { tab, page: next };
                }
            }
            Hit::FriendsClose => {
                self.overlay = Overlay::None;
            }
            Hit::FriendsToggleLan => {
                if self.net.is_active() && !self.net.is_relay() {
                    self.net.stop();
                    self.visitor = None;
                    self.play_sfx(SoundCue::UiBack);
                    self.show_toast("LAN DISCOVERY OFF");
                } else if let Err(err) = self.net.start_lan() {
                    self.show_toast(err);
                } else {
                    self.play_sfx(SoundCue::UiTap);
                    self.show_toast("SCANNING WI-FI FOR PALS...");
                }
            }
            Hit::FriendsHostRelay => {
                if self.net.is_relay() {
                    self.net.stop();
                    self.visitor = None;
                    self.play_sfx(SoundCue::UiBack);
                    self.show_toast("RELAY ROOM CLOSED");
                } else {
                    let code = self.net.own_room_code().to_owned();
                    let ep = self.state.relay_endpoint.clone();
                    match self.net.start_relay(&ep, &code, false) {
                        Ok(()) => {
                            self.play_sfx(SoundCue::CoinChime);
                            self.show_toast(format!("HOSTING ROOM {code}!"));
                        }
                        Err(err) => self.show_toast(err),
                    }
                }
            }
            Hit::FriendsJoinRelay => {
                self.play_sfx(SoundCue::UiTap);
                self.text_buf.clear();
                self.overlay = Overlay::TextInput { kind: TextInputKind::JoinRoomCode };
            }
            Hit::FriendsJam => {
                if self.visitor.is_none() {
                    self.show_toast("JOIN A PLAYDATE FIRST!");
                } else {
                    let now_unix = save::unix_now();
                    if now_unix >= self.postcard_cd_until {
                        self.postcard_cd_until = now_unix + 4;
                        self.net.send_music_jam();
                        self.play_sfx(SoundCue::MusicBoxLullaby);
                        self.trigger_haptic(HapticCue::Sparkle);
                        if !self.state.asleep && !self.is_eating() {
                            self.start_plan(&[
                                Step::Emote(Emote::Note, 180),
                                Step::Dance(180),
                                Step::Emote(Emote::Heart, 60),
                                Step::Stand(40),
                            ]);
                        }
                        if let Some(vis) = self.visitor.as_mut() {
                            vis.cheer(1);
                            self.scene.spawn(ParticleKind::Note, vis.cx(), vis.head(), 6);
                        }
                        self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 6);
                        self.show_toast("DUO MUSIC JAM *");
                    }
                }
            }
            Hit::TextKey(ch) => {
                if let Overlay::TextInput { kind } = self.overlay {
                    let max_len = match kind {
                        TextInputKind::RenamePet => 10,
                        TextInputKind::JoinRoomCode => 6,
                    };
                    if self.text_buf.len() < max_len {
                        let ok = match kind {
                            TextInputKind::RenamePet => ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '!'),
                            TextInputKind::JoinRoomCode => ch.is_ascii_alphanumeric(),
                        };
                        if ok {
                            self.text_buf.push(ch.to_ascii_uppercase());
                            self.play_sfx(SoundCue::UiTap);
                            self.trigger_haptic(HapticCue::LightTick);
                        }
                    }
                }
            }
            Hit::TextBackspace => {
                self.text_buf.pop();
                self.play_sfx(SoundCue::UiBack);
            }
            Hit::TextClear => {
                self.text_buf.clear();
                self.play_sfx(SoundCue::UiBack);
            }
            Hit::TextCancel => {
                self.play_sfx(SoundCue::UiBack);
                self.overlay = match self.overlay {
                    Overlay::TextInput { kind: TextInputKind::JoinRoomCode } => {
                        Overlay::Friends { tab: FriendsTab::Nearby, page: 0 }
                    }
                    _ => Overlay::Pets {
                        browsing: self.state.pet as usize,
                        first_time: false,
                        tab: PetsTab::Pets,
                        page: 0,
                    },
                };
            }
            Hit::TextConfirm => {
                if let Overlay::TextInput { kind } = self.overlay {
                    match kind {
                        TextInputKind::RenamePet => {
                            let clean = sanitize_nickname(&self.text_buf);
                            self.state.nickname = clean.clone();
                            self.play_sfx(SoundCue::CoinChime);
                            self.trigger_haptic(HapticCue::Sparkle);
                            if clean.is_empty() {
                                self.show_toast("RESET TO SPECIES NAME!");
                            } else {
                                self.show_toast(format!("HELLO {clean}! ^"));
                                self.log_memory(format!("NAMED {clean}!"));
                            }
                            self.save_now();
                            self.overlay = Overlay::Pets {
                                browsing: self.state.pet as usize,
                                first_time: false,
                                tab: PetsTab::Pets,
                                page: 0,
                            };
                        }
                        TextInputKind::JoinRoomCode => {
                            let code = sanitize_room_code(&self.text_buf);
                            if code.len() < 4 {
                                self.show_toast("ENTER AT LEAST 4 CHARS!");
                                return;
                            }
                            let ep = self.state.relay_endpoint.clone();
                            self.overlay = Overlay::Friends { tab: FriendsTab::Nearby, page: 0 };
                            match self.net.start_relay(&ep, &code, true) {
                                Ok(()) => {
                                    self.play_sfx(SoundCue::FriendArrival);
                                    self.show_toast(format!("JOINING ROOM {code}..."));
                                }
                                Err(err) => self.show_toast(err),
                            }
                        }
                    }
                }
            }
            Hit::FriendsInvitePeer(idx) => {
                let peer_id = self.net.peers().get(idx).map(|p| (p.node_id, p.busy));
                if let Some((id, busy)) = peer_id {
                    if busy {
                        self.show_toast("PAL IS ALREADY VISITING!");
                    } else {
                        let profile = self.local_profile();
                        let now_ms = self.now / 1_000;
                        if let Some(name) = self.net.invite_peer(id, now_ms, &profile) {
                            self.show_toast(format!("INVITED {name}!"));
                        }
                    }
                }
            }
            Hit::FriendsAcceptInvite => {
                let profile = self.local_profile();
                let now_ms = self.now / 1_000;
                if let Some(peer) = self.net.accept_invite(now_ms, &profile) {
                    self.overlay = Overlay::None;
                    self.begin_playdate(peer, false);
                }
            }
            Hit::FriendsDeclineInvite => {
                if let Some(name) = self.net.decline_invite() {
                    self.show_toast(format!("DECLINED {name}"));
                }
            }
            Hit::FriendsLeave => {
                if self.save_dirty {
                    self.save_now();
                }
                if let Some(name) = self.net.leave_session() {
                    if let Some(vis) = self.visitor.take() {
                        self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 8);
                    }
                    self.show_toast(format!("BYE {name}!"));
                } else if let Some(vis) = self.visitor.take() {
                    self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 8);
                    self.show_toast("PLAYDATE ENDED");
                }
            }
            Hit::FriendsOpenGift => {
                self.overlay = Overlay::Friends { tab: FriendsTab::Gift, page: 0 };
            }
            Hit::FriendsWave => {
                if self.visitor.is_none() {
                    self.show_toast("JOIN A PLAYDATE FIRST!");
                } else {
                    let now_unix = save::unix_now();
                    if now_unix >= self.postcard_cd_until {
                        self.postcard_cd_until = now_unix + 2;
                        self.net.send_wave(0);
                        if !self.state.asleep && !self.is_eating() {
                            self.pet.hop(1, 12, 22);
                            self.emote = Some((Emote::Heart, 70));
                        }
                        self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 6);
                        if let Some(vis) = self.visitor.as_mut() {
                            vis.cheer(0);
                        }
                        self.show_toast("WAVED AT YOUR PAL ^");
                    }
                }
            }
            Hit::FriendsGiftTreat(idx) => self.gift_treat_to_friend(idx),
            Hit::FriendsSendCard(idx) => self.send_postcard_to_friend(idx),
            Hit::PurchaseConfirm => {
                if let Overlay::PurchaseConfirm { item, .. } = self.overlay {
                    self.complete_purchase(item);
                }
            }
            Hit::PurchaseCancel => {
                if let Overlay::PurchaseConfirm { item, .. } = self.overlay {
                    self.play_sfx(SoundCue::UiBack);
                    if self.scene.theme != self.state.theme as usize {
                        self.scene.set_theme(self.state.theme as usize);
                    }
                    self.overlay = item.return_overlay();
                }
            }
            Hit::PurchaseCycle(delta) => {
                if let Overlay::PurchaseConfirm { item, preview_light, .. } = self.overlay {
                    let list = hud::unowned_items_for(&self.state, item);
                    if list.len() > 1 {
                        let cur = list.iter().position(|&it| it == item).unwrap_or(0) as isize;
                        let next_idx = (cur + delta as isize).rem_euclid(list.len() as isize) as usize;
                        self.open_purchase_preview(list[next_idx], preview_light);
                    }
                }
            }
            Hit::PurchaseTogglePeek => {
                if let Overlay::PurchaseConfirm { item, preview_light, peek_orig } = self.overlay {
                    let next_peek = !peek_orig;
                    self.overlay = Overlay::PurchaseConfirm { item, preview_light, peek_orig: next_peek };
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                    if let PurchaseItem::Room(idx) = item {
                        let th = if next_peek { self.state.theme as usize } else { idx % ROOM_THEMES.len() };
                        if self.scene.theme != th {
                            self.scene.set_theme(th);
                        }
                    }
                }
            }
            Hit::PurchaseCycleLight => {
                if let Overlay::PurchaseConfirm { item, preview_light, peek_orig } = self.overlay {
                    let real = self.scene.room;
                    let cur = preview_light.unwrap_or(real);
                    let next = match cur {
                        Room::Day => Room::Evening,
                        Room::Evening => Room::Dark,
                        Room::Dark => Room::Day,
                    };
                    let new_light = if next == real { None } else { Some(next) };
                    self.overlay = Overlay::PurchaseConfirm { item, preview_light: new_light, peek_orig };
                    self.play_sfx(SoundCue::UiTap);
                    self.trigger_haptic(HapticCue::LightTick);
                }
            }
        }
    }

    fn handle_room_tap(&mut self, rx: i32, ry: i32) {
        // 0. Visiting friend's pet!
        if self.visitor.as_ref().is_some_and(|v| v.hit_rect().contains(rx, ry)) {
            self.disable_brush();
            if let Some(vis) = self.visitor.as_mut() {
                vis.stroke();
                let vx = vis.cx();
                let vh = vis.head();
                let vname = vis.name.clone();
                self.scene.spawn(ParticleKind::Heart, vx, vh, 5);
                self.scene.spawn(ParticleKind::Sparkle, vx, vh, 4);
                let now_unix = save::unix_now();
                if now_unix >= self.visitor_pet_cd_until {
                    self.visitor_pet_cd_until = now_unix + 2;
                    self.net.send_pet_friend();
                    self.add_bond(2);
                    self.scene.spawn_popup(vx, vh - 8, "+PAL ^", rgb(255, 130, 180));
                }
                self.show_toast(format!("PETTED {vname} ^"));
            }
            return;
        }

        // 1. Shelf trinkets
        if let Some(idx) = scene::shelf_hit(rx, ry, self.state.trinkets) {
            self.disable_brush();
            self.show_toast(format!("{}: {}", TRINKETS[idx].name, TRINKETS[idx].hint));
            self.scene.spawn(ParticleKind::Sparkle, rx, ry, 5);
            return;
        }

        // 2. Framed picture on left wall -> cycle Heart / Pet Portrait / Starry Night!
        let (fx, fy, fw, fh) = scene::frame_rect(self.state.theme as usize);
        if Rect::new(fx - 4, fy - 4, fw + 8, fh + 8).contains(rx, ry) {
            self.disable_brush();
            self.state.frame_art = (self.state.frame_art + 1) % 3;
            let lbl = match self.state.frame_art {
                0 => "FRAME: CLASSIC ART",
                1 => "FRAME: PET PORTRAIT",
                _ => "FRAME: STARRY NIGHT",
            };
            self.scene.spawn(ParticleKind::Sparkle, fx + fw / 2, fy + fh / 2, 6);
            self.show_toast(lbl);
            self.save_now();
            return;
        }

        // 3. Bedside lamp
        if Rect::new(170, CORE_Y + 124, 42, 48).contains(rx, ry) {
            self.toggle_lamp();
            return;
        }

        // 4. Potted plant -> daily watering mini-garden!
        if Rect::new(16, CORE_Y + 132, 42, 54).contains(rx, ry) {
            self.disable_brush();
            let today = self.local_day();
            match self.state.water_plant(today) {
                Ok(Some(treat_idx)) => {
                    let tname = TREATS[treat_idx].name;
                    self.scene.water_plant_fx();
                    self.play_sfx(SoundCue::CoinChime);
                    self.trigger_haptic(HapticCue::Sparkle);
                    self.record_quest(QUEST_PLANT, 1, false);
                    self.add_bond(8);
                    self.scene.spawn_popup(36, CORE_Y + 128, format!("+1 {tname}!"), rgb(255, 224, 90));
                    self.show_toast(format!("HARVESTED {tname} INTO PANTRY!"));
                    self.log_memory(format!("HARVESTED A {tname}!"));
                    self.save_now();
                }
                Ok(None) => {
                    self.scene.water_plant_fx();
                    self.play_sfx(SoundCue::WaterDrop);
                    self.trigger_haptic(HapticCue::LightTick);
                    self.record_quest(QUEST_PLANT, 1, false);
                    self.add_bond(4);
                    let st = self.state.plant_stage;
                    self.scene.spawn_popup(36, CORE_Y + 128, format!("BLOOM {st}/3"), rgb(134, 224, 255));
                    self.show_toast(if st >= 3 {
                        "PLANT FULL BLOOM! HARVEST TOMORROW!"
                    } else {
                        "WATERED PLANT! +4 BOND"
                    });
                    self.log_memory("WATERED THE POTTED PLANT");
                    self.save_now();
                }
                Err(()) => {
                    self.scene.rustle_plant();
                    self.play_sfx(SoundCue::UiTap);
                    if self.state.plant_stage >= 3 {
                        self.show_toast("LUSH BLOOM! RIPE BERRY TOMORROW!");
                    } else {
                        self.show_toast("ALREADY WATERED TODAY!");
                    }
                }
            }
            if !self.state.asleep && !self.is_eating() {
                self.start_plan(&[
                    Step::Emote(Emote::Heart, 45),
                    Step::Walk(64, CORE_Y + 188, false),
                    Step::Stand(60),
                ]);
            }
            return;
        }

        // 4b. Interactive floor room props (left & right slots beside the rug!)
        if scene::prop_hit(rx, ry, self.state.prop) {
            self.interact_prop(self.state.prop, scene::PROP_POS, false);
            return;
        }
        if scene::prop_hit_right(rx, ry, self.state.prop_right) {
            self.interact_prop(self.state.prop_right, scene::PROP_RIGHT_POS, true);
            return;
        }

        // 5. Wall clock
        let (ccx, ccy) = scene::clock_center(self.state.theme as usize);
        if (rx - ccx).abs() <= 16 && (ry - ccy).abs() <= 16 {
            self.disable_brush();
            self.play_sfx(SoundCue::UiTap);
            let secs = self.time_of_day().unwrap_or(0);
            let h = (secs / 3600) % 24;
            let m = (secs / 60) % 60;
            self.show_toast(format!("ROOM TIME {:02}:{:02}", h, m));
            return;
        }

        // 6. Window -> wish on a shooting star first, otherwise trigger breeze & cycle weather!
        if self.scene.tap_shooting_star(rx, ry) {
            self.disable_brush();
            self.play_sfx(SoundCue::ShootingStarWish);
            self.trigger_haptic(HapticCue::Sparkle);
            self.state.coins = self.state.coins.saturating_add(15);
            self.state.happy = (self.state.happy + 80).min(1000);
            self.add_bond(10);
            self.scene.spawn_popup(rx, ry, "WISH! +15*", rgb(255, 232, 112));
            self.show_toast("SHOOTING STAR WISH! +15* +10^");
            self.log_memory("WISHED ON A SHOOTING STAR!");
            if !self.state.asleep && !self.is_eating() {
                self.start_plan(&[Step::Emote(Emote::Heart, 80), Step::Hop(2, 16, 22), Step::Stand(50)]);
            }
            self.save_now();
            return;
        }
        if Rect::new(72, CORE_Y + 26, 96, 86).contains(rx, ry) {
            self.disable_brush();
            let is_furin = self.state.pet == 19;
            self.scene.trigger_breeze();
            self.play_sfx(SoundCue::BreezeChime { with_furin: is_furin });
            if is_furin {
                self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 6);
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "CHIME~", rgb(162, 224, 255));
            }
            self.cycle_weather();
            if !self.state.asleep && !self.is_eating() {
                self.start_plan(&[Step::Walk(WINDOW.0, WINDOW.1, false), Step::Pose(BACK, 180), Step::Stand(40)]);
            }
            return;
        }

        // 7. Daytime butterfly tap!
        if self.scene.tap_butterfly(rx, ry) {
            self.disable_brush();
            let now_unix = save::unix_now();
            self.record_quest(QUEST_CRITTER, 1, false);
            if now_unix >= self.critter_cd_until {
                self.critter_cd_until = now_unix + 30;
                self.state.coins += 2;
                self.scene.spawn_popup(rx, ry - 8, "+2 *", rgb(255, 224, 90));
                self.add_bond(2);
            }
            if !self.state.asleep && !self.is_eating() {
                self.start_plan(&[
                    Step::Emote(Emote::Alert, 30),
                    Step::Walk(rx.clamp(AOD_FLOOR_X.0, AOD_FLOOR_X.1), (ry + 36).clamp(AOD_FLOOR_Y.0, AOD_FLOOR_Y.1), true),
                    Step::Hop(2, 14, 22),
                    Step::Stand(40),
                ]);
            }
            self.save_now();
            return;
        }

        // 8. Night firefly scatter!
        if self.scene.scatter_fireflies(rx, ry) {
            self.disable_brush();
            let now_unix = save::unix_now();
            self.unlock_trinket(4);
            self.record_quest(QUEST_CRITTER, 1, false);
            if now_unix >= self.critter_cd_until {
                self.critter_cd_until = now_unix + 30;
                self.state.coins += 2;
                self.scene.spawn_popup(rx, ry - 8, "+2 *", rgb(210, 255, 130));
                self.add_bond(2);
            }
            if !self.state.asleep && !self.is_eating() {
                self.start_plan(&[
                    Step::Emote(Emote::Alert, 35),
                    Step::Walk(rx.clamp(AOD_FLOOR_X.0, AOD_FLOOR_X.1), (ry + 36).clamp(AOD_FLOOR_Y.0, AOD_FLOOR_Y.1), true),
                    Step::Hop(2, 14, 24),
                    Step::Stand(45),
                ]);
            }
            self.save_now();
            return;
        }

        // 8b. Tap directly on an active floor toy -> make it bounce & make the pet cheer!
        if let Some(t) = &mut self.toy
            && (rx - t.x).abs() <= 16
            && ry >= t.y - 28
            && ry <= t.y + 6
        {
            t.bounce = 22;
            let tx = t.x;
            let ty = t.y;
            let idx = t.toy_idx;
            self.disable_brush();
            self.play_sfx(SoundCue::ToyPlay { toy: idx as u8 });
            self.trigger_haptic(HapticCue::Sparkle);
            self.scene.spawn(ParticleKind::Sparkle, tx, ty - 16, 6);
            self.scene.spawn(ParticleKind::Heart, tx, ty - 20, 3);
            if !self.state.asleep && !self.is_eating() {
                let flip = self.pet.flip_for_target(tx);
                self.pet.hop_facing(1, 12, 22, flip);
                self.emote = Some((Emote::Heart, 60));
            }
            return;
        }

        // 9. Tap directly on the pet!
        if self.pet.hit_rect().contains(rx, ry) {
            if self.state.asleep {
                self.wake();
                self.show_toast("STRETCH & WAKE UP!");
                self.start_plan(&[Step::Pose(YAWN, 55), Step::Emote(Emote::Heart, 60), Step::Stand(50)]);
                self.save_now();
                return;
            }
            self.poke_streak += 1;
            self.poke_decay = 90;
            self.state.pets_given += 1;
            self.record_quest(QUEST_PET, 1, false);
            if self.poke_streak >= 4 && !self.is_eating() {
                self.poke_streak = 0;
                self.play_sfx(SoundCue::PetChirp { species: self.state.pet as u8, variant: 1 });
                self.trigger_haptic(HapticCue::Sparkle);
                self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 6);
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "HEHE!", rgb(255, 224, 110));
                self.start_plan(&[Step::Emote(Emote::Alert, 45), Step::Hop(2, 16, 22), Step::Stand(45)]);
            } else {
                self.pet.stroke();
                self.play_sfx(SoundCue::PetChirp { species: self.state.pet as u8, variant: (self.clock % 3) as u8 });
                self.trigger_haptic(HapticCue::SoftPurr);
                self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 3);
                let now_unix = save::unix_now();
                if let Ok((bond, coins, _cd)) = self.state.try_pet_reward(now_unix) {
                    self.state.happy = (self.state.happy + 20).min(1000);
                    self.state.coins = self.state.coins.saturating_add(coins);
                    let quip = SPECIES[self.state.pet as usize % SPECIES.len()].quip;
                    if coins > 0 {
                        self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, format!("{quip} +1*"), rgb(255, 130, 180));
                    } else {
                        self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, quip, rgb(255, 130, 180));
                    }
                    self.add_bond(bond);
                    self.mood();
                    self.save_now();
                }
            }
            return;
        }

        // 10. Cushion -> invite to sit!
        if Rect::new(182, CORE_Y + 170, 50, 32).contains(rx, ry) && !self.state.asleep && !self.is_eating() {
            self.disable_brush();
            self.start_plan(&[Step::Walk(CUSHION.0, CUSHION.1, false), Step::Pose(SIT, 240), Step::Stand(40)]);
            return;
        }

        // 11. Floor tap -> call pet over (blocked while eating so meals are never interrupted)!
        if ry >= CORE_Y + 172 && ry <= APP_FLOOR_Y.1 + 12 && !self.state.asleep {
            self.disable_brush();
            if self.is_eating() {
                self.show_toast("NOM NOM... LET THEM EAT!");
                return;
            }
            let tx = rx.clamp(APP_FLOOR_X.0, APP_FLOOR_X.1);
            let ty = ry.clamp(APP_FLOOR_Y.0, APP_FLOOR_Y.1);
            self.scene.spawn(ParticleKind::Sparkle, tx, ty - 4, 3);
            self.start_plan(&[
                Step::Emote(Emote::Heart, 35),
                Step::Walk(tx, ty, true),
                Step::Hop(1, 10, 22),
                Step::Stand(90),
            ]);
        }
    }

    pub fn is_eating(&self) -> bool {
        self.food.is_some()
    }

    fn interact_prop(&mut self, prop_idx: u8, pos: (i32, i32), is_right: bool) {
        self.disable_brush();
        if is_right {
            self.scene.bounce_prop_right();
        } else {
            self.scene.bounce_prop();
        }
        let (px, py) = pos;
        let free = !self.state.asleep && !self.is_eating();
        match prop_idx {
            1 => {
                // Cat Plush: cuddle buddy!
                self.play_sfx(SoundCue::PetChirp { species: 7, variant: 2 });
                self.trigger_haptic(HapticCue::SoftPurr);
                self.scene.spawn(ParticleKind::Heart, px, py - 16, 6);
                self.show_toast("SOFT CAT PLUSHIE!");
                if free {
                    let walk_x = if is_right { (px - 24).max(AOD_FLOOR_X.0) } else { (px + 24).min(AOD_FLOOR_X.1) };
                    self.start_plan(&[
                        Step::Walk(walk_x, py - 4, false),
                        Step::Emote(Emote::Heart, 80),
                        Step::Pose(SIT, 180),
                        Step::Stand(40),
                    ]);
                }
            }
            2 => {
                // Blooming Cactus: flower sparkle!
                self.play_sfx(SoundCue::UiTap);
                self.trigger_haptic(HapticCue::LightTick);
                self.scene.spawn(ParticleKind::Sparkle, px, py - 20, 8);
                self.scene.spawn(ParticleKind::Leaf, px, py - 18, 4);
                self.show_toast("CACTUS BLOOMED!");
                if free {
                    self.start_plan(&[Step::Emote(Emote::Heart, 50), Step::Hop(2, 12, 22), Step::Stand(40)]);
                }
            }
            3 => {
                // Music Box: plays real cozy lullaby & syncs duo dance during playdates!
                self.play_sfx(SoundCue::MusicBoxLullaby);
                self.trigger_haptic(HapticCue::Sparkle);
                self.scene.spawn(ParticleKind::Note, px, py - 18, 7);
                self.scene.spawn(ParticleKind::Sparkle, px, py - 16, 6);
                let now_unix = save::unix_now();
                if now_unix >= self.musicbox_cd_until {
                    self.musicbox_cd_until = now_unix + 90;
                    self.state.happy = (self.state.happy + 30).min(1000);
                    self.add_bond(3);
                    self.save_now();
                }
                if self.visitor.is_some() {
                    self.net.send_music_jam();
                    if let Some(vis) = self.visitor.as_mut() {
                        vis.cheer(1);
                    }
                    self.show_toast("MUSIC BOX: DUO DANCE *");
                } else {
                    self.show_toast("MUSIC BOX: DANCE TIME!");
                }
                if free {
                    self.start_plan(&[
                        Step::Walk(RUG.0, RUG.1, true),
                        Step::Emote(Emote::Note, 180),
                        Step::Dance(180),
                        Step::Emote(Emote::Heart, 60),
                        Step::Stand(40),
                    ]);
                }
            }
            4 => {
                // Crystal Orb: mystic starlight shimmer & cozy fortune!
                self.play_sfx(SoundCue::CrystalChime);
                self.trigger_haptic(HapticCue::Chime);
                self.scene.spawn(ParticleKind::Sparkle, px, py - 18, 12);
                let fortunes = [
                    "ORB: SUNNY DAYS AHEAD!",
                    "ORB: LUCKY STARLIGHT!",
                    "ORB: WARM TREATS SOON!",
                    "ORB: BEST FRIENDS FOREVER!",
                ];
                let msg = fortunes[self.rng.range(0, fortunes.len() as i32) as usize];
                self.show_toast(msg);
                if free {
                    self.start_plan(&[Step::Emote(Emote::Question, 40), Step::Hop(1, 14, 24), Step::Stand(50)]);
                }
            }
            _ => {}
        }
    }

    fn toggle_lamp(&mut self) {
        self.disable_brush();
        let currently_lit = self.scene.room != Room::Dark;
        if currently_lit {
            self.state.lamp_override = Some(false);
            self.lamp_off = true;
            self.play_sfx(SoundCue::LampClick { on: false });
            self.trigger_haptic(HapticCue::LightTick);
            self.show_toast("LAMP OFF");
        } else {
            self.state.lamp_override = Some(true);
            self.lamp_off = false;
            self.play_sfx(SoundCue::LampClick { on: true });
            self.trigger_haptic(HapticCue::LightTick);
            self.scene.spawn(ParticleKind::Sparkle, scene::LAMP.0, scene::LAMP.1 - 4, 6);
            self.show_toast("LAMP ON");
        }
        self.save_now();
    }

    fn cycle_weather(&mut self) {
        self.disable_brush();
        // Cycle: Clear -> Rain -> Snow -> Auto (local OS weather) -> Clear
        if self.state.auto_weather {
            self.state.auto_weather = false;
            self.state.weather = Weather::Clear;
            self.scene.weather = Weather::Clear;
            self.show_toast("SKY: CLEAR");
        } else if self.state.weather == Weather::Snow {
            self.state.auto_weather = true;
            self.show_toast("SKY: AUTO LOCAL WEATHER");
        } else {
            let next = self.state.weather.next();
            self.state.weather = next;
            self.scene.weather = next;
            self.show_toast(format!("SKY: {}", next.label()));
        }
        self.play_sfx(SoundCue::UiTap);
        self.trigger_haptic(HapticCue::LightTick);
        self.save_now();
    }

    fn feed_treat(&mut self, idx: usize) -> bool {
        self.disable_brush();
        if self.is_eating() {
            self.show_toast("STILL EATING!");
            return false;
        }
        let idx = idx % TREATS.len();
        let treat = &TREATS[idx];
        let _used_pantry = if treat.cost == 0 {
            false
        } else if self.state.pantry[idx] > 0 {
            self.state.pantry[idx] -= 1;
            true
        } else if self.state.coins >= treat.cost {
            self.state.coins -= treat.cost;
            false
        } else {
            self.show_toast(format!("NEED *{} (ONIGIRI IS FREE!)", treat.cost));
            return false;
        };

        if self.state.asleep {
            self.wake();
        }
        let was_hungry = self.state.hunger < 850;
        let is_fav = SPECIES[self.state.pet as usize % SPECIES.len()].favorite_treat == idx;
        self.state.hunger = (self.state.hunger + treat.hunger).min(1000);
        self.state.happy = (self.state.happy + treat.happy + if is_fav { 95 } else { 0 }).min(1000);
        self.state.energy = (self.state.energy + treat.energy).min(1000);
        self.state.treats_tried |= 1u16 << idx;

        let px = self.pet.cx();
        let py = self.pet.feet().clamp(AOD_FLOOR_Y.0, APP_FLOOR_Y.1 - 10);
        let fx = if px > 120 { px - 34 } else { px + 34 };
        let from_right = fx < px;
        self.food = Some(FloorFood {
            treat_idx: idx,
            x: fx,
            y: py,
            timer: FOOD_FRAMES + 90,
            bites: 0,
            bite_clock: 0,
            from_right,
            chomp_hop: 0,
        });
        self.ball = None;
        self.toy = None;
        self.rally = 0;

        let bond_gain = if treat.cost == 0 {
            if was_hungry { 2 } else { 0 }
        } else if is_fav {
            treat.bond + 6
        } else {
            treat.bond
        };

        if treat.elixir {
            self.state.hunger = 1000;
            self.state.happy = 1000;
            self.state.energy = 1000;
            self.show_toast("DREAM ELIXIR! FULL RADIANCE!");
            self.scene.spawn_popup(px, self.pet.head() - 10, "MAX VITALITY!", rgb(180, 232, 255));
            self.log_memory("SIPPED DREAM ELIXIR!");
            self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 14);
            self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 8);
            self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 6);
            self.add_bond(bond_gain);
            self.start_plan(&[
                Step::Walk(if fx > px { fx - 24 } else { fx + 24 }, py, true),
                Step::Eat(FOOD_FRAMES),
                Step::Emote(Emote::Heart, 90),
                Step::Dance(140),
                Step::Stand(50),
            ]);
        } else if is_fav {
            self.show_toast(format!("FAVORITE: {}! +{}^", treat.name, bond_gain));
            self.scene.spawn_popup(px, self.pet.head() - 10, "FAVORITE! ^", rgb(255, 214, 84));
            self.log_memory(format!("LOVED {}!", treat.name));
            if bond_gain > 0 {
                self.add_bond(bond_gain);
            }
            self.scene.spawn(ParticleKind::Note, self.pet.cx(), self.pet.head(), 4);
            self.start_plan(&[
                Step::Walk(if fx > px { fx - 24 } else { fx + 24 }, py, true),
                Step::Eat(FOOD_FRAMES),
                Step::Emote(Emote::Heart, 80),
                Step::Dance(110),
                Step::Stand(50),
            ]);
        } else {
            self.show_toast(format!("YUM! {}", treat.name));
            self.scene.spawn_popup(px, self.pet.head() - 10, "+HUNGER", rgb(255, 174, 72));
            self.log_memory(format!("ATE {}", treat.name));
            if bond_gain > 0 {
                self.add_bond(bond_gain);
            }
            self.start_plan(&[
                Step::Walk(if fx > px { fx - 24 } else { fx + 24 }, py, true),
                Step::Eat(FOOD_FRAMES),
                Step::Emote(Emote::Heart, 65),
                Step::Stand(50),
            ]);
        }
        self.record_quest(QUEST_FEED, 1, false);
        self.mood();
        self.save_now();
        true
    }

    fn toss_ball(&mut self) {
        self.disable_brush();
        if self.state.asleep {
            self.wake();
        }
        self.state.ball_plays = self.state.ball_plays.saturating_add(1);
        let vx = self.rng.range(42, 74) * if self.rng.range(0, 2) == 0 { 1 } else { -1 };
        let floor_y = self.rng.range(CORE_Y + 196, CORE_Y + 236);
        let ring = (self.rng.range(64, 176), CORE_Y + self.rng.range(92, 138));
        self.ball = Some(Ball {
            x: 120 * 16,
            y: (floor_y - 44) * 16,
            vx,
            vy: -70,
            floor_y,
            interactive: true,
            life: 1500,
            kick_cooldown: 18,
            bonus_ring: Some(ring),
            coins_earned: 0,
            trail: [(120, floor_y - 56); 4],
        });
        self.plan_len = 0;
        self.plan_at = 0;
        self.bubble = None;
        self.scene.gather(None);
        self.food = None;
        self.toy = None;
        self.pet.stand(None);
        self.play_sfx(SoundCue::BallBounce { rally: self.rally });
        self.trigger_haptic(HapticCue::Bounce);
        self.show_toast(if self.visitor.is_some() {
            "PASS TO YOUR FRIEND OR AIM FOR RING!"
        } else {
            "AIM FOR THE GOLDEN RING!"
        });
    }

    fn give_medicine(&mut self) {
        self.disable_brush();
        if self.state.asleep {
            self.wake();
        }
        self.state.hunger = self.state.hunger.max(460);
        self.state.happy = (self.state.happy + 110).clamp(520, 1000);
        self.state.energy = (self.state.energy + 150).clamp(520, 1000);
        self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 8);
        self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 10);
        self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 10, "COZY TEA!", rgb(132, 232, 178));
        self.show_toast("WARM HERBAL TEA! SO COZY!");
        self.log_memory("SIPPED WARM HERBAL TEA");
        let now_unix = save::unix_now();
        if now_unix >= self.tea_cd_until {
            self.tea_cd_until = now_unix + 120;
            self.add_bond(5);
        }
        self.start_plan(&[Step::Emote(Emote::Heart, 90), Step::Hop(3, 14, 24), Step::Stand(60)]);
        self.mood();
        self.save_now();
    }

    // ---- 60 Hz simulation tick ----------------------------------------------

    pub fn tick(&mut self, now: u64) {
        self.now = now;
        self.clock = self.clock.wrapping_add(1);

        if self.poke_decay > 0 {
            self.poke_decay -= 1;
            if self.poke_decay == 0 {
                self.poke_streak = 0;
            }
        }
        if let Some((_, t)) = &mut self.toast {
            *t = t.saturating_sub(1);
            if *t == 0 {
                self.toast = None;
            }
        }

        // Tick active mini-game if running!
        let mut mini_done: Option<(MiniReward, u8)> = None;
        let mut battle_events: Vec<BattleEvent> = Vec::new();
        if let Some(mg) = self.minigame.as_mut() {
            match mg {
                ActiveMiniGame::Catch(sc) => {
                    // Steer pet smoothly toward target_x
                    let dx = sc.target_x - self.pet.cx();
                    if dx.abs() > 3 {
                        let step = dx.signum() * dx.abs().min(4);
                        self.pet.place(self.pet.cx() + step, self.pet.feet());
                        let wf = WALK[(self.clock / 6 % 2) as usize];
                        self.pet.pose(wf, Some(4), dx < 0);
                    }
                    let (caught, bonk, reward) = sc.tick(self.pet.cx(), self.pet.feet(), &mut self.rng);
                    let sc_combo = sc.combo;
                    if let Some((cx, cy, kind)) = caught {
                        match kind {
                            DropKind::Star => {
                                self.play_sfx(SoundCue::StarCatch { combo: sc_combo, berry: false });
                                self.trigger_haptic(HapticCue::Sparkle);
                                self.scene.spawn(ParticleKind::Sparkle, cx, cy, 6);
                                self.scene.spawn_popup(cx, cy - 8, "+10", rgb(255, 224, 90));
                            }
                            DropKind::Berry => {
                                self.play_sfx(SoundCue::StarCatch { combo: sc_combo, berry: true });
                                self.trigger_haptic(HapticCue::Sparkle);
                                self.scene.spawn(ParticleKind::Heart, cx, cy, 5);
                                self.scene.spawn_popup(cx, cy - 8, "+20!", rgb(255, 118, 168));
                            }
                            DropKind::Pinecone => {
                                self.play_sfx(SoundCue::PineconeBonk);
                                self.trigger_haptic(HapticCue::Bonk);
                                self.emote = Some((Emote::Question, 30));
                                self.scene.spawn_popup(cx, cy - 8, "BONK!", rgb(224, 150, 110));
                            }
                        }
                    }
                    if bonk {
                        self.pet.hop(1, 8, 18);
                    }
                    if let Some(r) = reward {
                        mini_done = Some((r, 1));
                    }
                }
                ActiveMiniGame::Melody(m) => {
                    if let Some(orb) = m.tick(&mut self.rng) {
                        let (ox, oy) = MelodyOrbs::orb_center(orb);
                        self.play_sfx(SoundCue::MelodyNote { orb: orb as u8 });
                        self.scene.spawn(ParticleKind::Note, ox, oy, 3);
                        self.pet.pose(ORB_POSES[orb], Some(22), false);
                    }
                }
                ActiveMiniGame::Battle(b) => {
                    battle_events = b.tick(&mut self.rng);
                }
                ActiveMiniGame::Summary { .. } => {}
            }
        }
        for ev in battle_events {
            match ev {
                BattleEvent::Sound(cue) => self.play_sfx(cue),
                BattleEvent::Haptic(h) => self.trigger_haptic(h),
                BattleEvent::Completed { player_won, enemy_name, coins, xp_gained, bond_gained } => {
                    self.state.coins = self.state.coins.saturating_add(coins);
                    self.state.battle_xp = self.state.battle_xp.saturating_add(xp_gained);
                    if player_won {
                        self.state.battle_wins = self.state.battle_wins.saturating_add(1);
                        self.state.happy = (self.state.happy + 55).min(1000);
                        self.log_memory(format!("WON BATTLE VS {} (+{}*)", enemy_name, coins));
                    } else {
                        self.state.happy = (self.state.happy + 15).min(1000);
                        self.log_memory(format!("BATTLED {} (+{}XP)", enemy_name, xp_gained));
                    }
                    self.state.energy = (self.state.energy - 45).max(0);
                    self.add_bond(bond_gained);
                    self.mood();
                    self.save_now();
                }
            }
        }
        if let Some((reward, kind)) = mini_done {
            self.apply_mini_reward(reward, kind);
        }

        if self.pet.update(&mut self.rng) && self.minigame.is_none() {
            if self.is_ball_game()
                || matches!(
                    self.overlay,
                    Overlay::Pets { .. } | Overlay::Wardrobe { .. } | Overlay::PurchaseConfirm { .. }
                )
            {
                if !self.state.asleep && !self.pet.asleep() {
                    self.pet.stand(None);
                }
            } else {
                self.next_step();
            }
        }
        self.poll_multiplayer();
        if self.pet.step_puff {
            self.scene.spawn(ParticleKind::DustPuff, self.pet.cx(), self.pet.feet() - 1, 2);
        }
        // Subtle ambient sparkle off glowing hats (including live hat previews!).
        let shown_hat = match self.overlay {
            Overlay::PurchaseConfirm { item: PurchaseItem::Hat(idx), peek_orig: false, .. } => idx % HATS.len(),
            _ => (self.state.hat as usize) % HATS.len(),
        };
        if HATS[shown_hat].glows
            && !self.state.asleep
            && self.clock.is_multiple_of(85)
        {
            self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head() - 8, 1);
        }

        let pet_eating = self.pet.eating();
        let mut bite_crumbs: Option<(i32, i32, u32, u32, bool)> = None;
        if let Some(food) = &mut self.food {
            food.chomp_hop = food.chomp_hop.saturating_sub(1);
            if pet_eating && food.bites < 4 {
                food.bite_clock += 1;
                // Take 4 distinct chomps across the eating animation (~27 frames per bite)
                if food.bite_clock.is_multiple_of(27) {
                    food.bites = (food.bites + 1).min(4);
                    food.chomp_hop = 9;
                    let icon = TREATS[food.treat_idx % TREATS.len()].icon;
                    let col_a = icon.sample_crumb_color(food.bites as usize * 3 + 1);
                    let col_b = icon.sample_crumb_color(food.bites as usize * 7 + 5);
                    let cx = food.x + if food.from_right { 4 } else { -4 };
                    let final_bite = food.bites >= 4;
                    bite_crumbs = Some((cx, food.y - 9, col_a, col_b, final_bite));
                    if final_bite {
                        // Keep empty plate briefly so finishing the meal feels clear
                        food.timer = food.timer.min(22);
                    }
                }
            }
            if food.timer > 0 {
                food.timer -= 1;
            }
            if food.timer == 0 {
                self.food = None;
            }
        }
        if let Some((cx, cy, col_a, col_b, final_bite)) = bite_crumbs {
            self.play_sfx(SoundCue::EatCrunch { final_bite });
            self.trigger_haptic(HapticCue::LightTick);
            self.scene.spawn_colored_crumbs(cx, cy, 4, col_a);
            self.scene.spawn_colored_crumbs(cx, cy, 3, col_b);
        }

        if let Some((_, n)) = &mut self.bubble {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.bubble = None;
            }
        }
        if let Some((_, n)) = &mut self.emote {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.emote = None;
            }
        }

        if let Some(t) = &mut self.toy {
            t.bounce = t.bounce.saturating_sub(1);
        }
        self.preview_toy_bounce = self.preview_toy_bounce.saturating_sub(1);

        self.update_ball();

        if !matches!(self.overlay, Overlay::Pets { first_time: true, .. }) {
            while now.saturating_sub(self.minute_start) >= MINUTE_US {
                self.minute_start += MINUTE_US;
                self.minute();
            }
        }

        let local = self.time_of_day().unwrap_or(12 * 3600);
        let saw_shooting_star = self.scene.update(self.room(), self.sky(), local);
        if saw_shooting_star && !self.state.asleep && self.minigame.is_none() && (self.pet.feet() - WINDOW.1).abs() < 16 {
            self.emote = Some((Emote::Heart, 70));
            self.log_memory("WISHED ON A SHOOTING STAR!");
        }
        if self.save_dirty && self.now.saturating_sub(self.last_dirty_save_us) >= DIRTY_SAVE_DEBOUNCE_US {
            self.save_now();
        }
    }

    fn update_ball(&mut self) {
        self.ball_pass_cd = self.ball_pass_cd.saturating_sub(1);
        let mut bounced_by_pet: Option<bool> = None;
        let mut hit_ring: Option<(i32, i32)> = None;
        let mut pass_to_friend: Option<(i16, i16, i16, i16)> = None;
        let mut clear_ball = false;
        let pet_cx = self.pet.cx();
        let pet_feet = self.pet.feet();
        let pet_asleep = self.state.asleep;
        let dragging_ball = self.drag.as_ref().is_some_and(|d| d.grabbed_ball);
        let visitor_pos = self.visitor.as_ref().map(|v| (v.cx(), v.feet()));

        if let Some(b) = &mut self.ball {
            if self.clock.is_multiple_of(2) {
                b.trail.rotate_right(1);
                b.trail[0] = (b.x >> 4, (b.y >> 4) - 12);
            }
            if !dragging_ball {
                b.x += b.vx;
                b.y += b.vy;
                b.vy += 4;
                let fy = b.floor_y * 16;
                if b.y >= fy {
                    b.y = fy;
                    if b.vy > 10 {
                        b.vy = -(b.vy * 11 / 16);
                    } else {
                        b.vy = 0;
                    }
                    b.vx = b.vx * 15 / 16;
                }
                if b.x < BALL_X.0 * 16 || b.x > BALL_X.1 * 16 {
                    b.x = b.x.clamp(BALL_X.0 * 16, BALL_X.1 * 16);
                    b.vx = -(b.vx * 13 / 16);
                }
                if b.y < (CORE_Y + 24) * 16 {
                    b.y = (CORE_Y + 24) * 16;
                    b.vy = b.vy.abs() * 12 / 16;
                }
            }
            b.kick_cooldown = b.kick_cooldown.saturating_sub(1);
            b.life = b.life.saturating_sub(1);

            // Co-op Playdate Ball Pass: when the ball reaches our visiting friend's pet,
            // pass it across the network into their room and cheer!
            if b.interactive
                && !dragging_ball
                && self.ball_pass_cd == 0
                && let Some((vx_pos, vy_pos)) = visitor_pos
            {
                let bx = b.x >> 4;
                let by = b.y >> 4;
                if (bx - vx_pos).abs() <= 24 && (by - vy_pos).abs() <= 34 {
                    let out_vx = if b.vx == 0 { 54 } else { -b.vx };
                    pass_to_friend = Some((bx as i16, by as i16, out_vx as i16, (-82i16).min(b.vy as i16)));
                    clear_ball = true;
                }
            }

            // Check Golden Bonus Ring hit!
            if !clear_ball && let Some((rx, ry)) = b.bonus_ring {
                let bx = b.x >> 4;
                let by = (b.y >> 4) - 12;
                if (bx - rx).abs() <= 18 && (by - ry).abs() <= 18 {
                    hit_ring = Some((rx, ry));
                    let nx = self.rng.range(54, 186);
                    let ny = CORE_Y + self.rng.range(86, 144);
                    b.bonus_ring = Some((nx, ny));
                    b.life = 1500;
                }
            }

            if !clear_ball && b.interactive && !dragging_ball && !pet_asleep {
                let bx = b.x >> 4;
                let by = b.y >> 4;
                if b.kick_cooldown == 0 && (bx - pet_cx).abs() <= 26 && (by - pet_feet).abs() <= 34 {
                    let dir = if bx >= pet_cx { 1 } else { -1 };
                    b.vx = dir * self.rng.range(48, 84);
                    b.vy = -self.rng.range(74, 112);
                    b.kick_cooldown = 28;
                    b.life = 1500;
                    bounced_by_pet = Some(self.pet.flip_for_target(pet_cx + dir * 20));
                } else if !self.pet.walking() && !self.pet.hopping() && b.life > 120 {
                    let target_x = bx.clamp(APP_FLOOR_X.0, APP_FLOOR_X.1);
                    let target_y = b.floor_y.clamp(APP_FLOOR_Y.0, APP_FLOOR_Y.1);
                    if (target_x - pet_cx).abs() > 18 || (target_y - pet_feet).abs() > 12 {
                        self.pet.walk_to(target_x, target_y, true);
                    }
                }
            }
            if b.life == 0 {
                clear_ball = true;
            }
        }

        if let Some((px, py, vx, vy)) = pass_to_friend {
            self.rally += 1;
            self.ball_pass_cd = 60;
            self.net.send_ball_pass(px, py, vx, vy, self.rally.min(u16::MAX as u32) as u16);
            self.play_sfx(SoundCue::BallBounce { rally: self.rally });
            self.trigger_haptic(HapticCue::Bounce);
            if let Some(vis) = self.visitor.as_mut() {
                vis.cheer(0);
                let vname = vis.name.clone();
                self.scene.spawn(ParticleKind::Sparkle, vis.cx(), vis.head(), 8);
                self.scene.spawn_popup(vis.cx(), vis.head() - 8, "PASS!", rgb(255, 224, 90));
                self.show_toast(format!("CO-OP PASS TO {vname}! (X{})", self.rally));
            }
            self.add_bond(2);
            self.ball = None;
            if !self.state.asleep && !self.is_eating() {
                self.pet.stand(Some(45));
            }
            return;
        }

        if let Some((rx, ry)) = hit_ring {
            self.rally += 2;
            let earned = if let Some(b) = &mut self.ball {
                let add = 4u32.min(12u32.saturating_sub(b.coins_earned));
                b.coins_earned += add;
                add
            } else {
                0
            };
            self.state.coins += earned;
            if self.rally > self.state.best_rally {
                self.state.best_rally = self.rally;
            }
            self.record_quest(QUEST_RALLY, self.rally, true);
            self.play_sfx(SoundCue::CoinChime);
            self.trigger_haptic(HapticCue::Sparkle);
            self.scene.spawn(ParticleKind::Sparkle, rx, ry, 14);
            self.scene.spawn(ParticleKind::Heart, rx, ry, 4);
            self.scene.spawn_gold_ripple(rx, ry);
            if earned > 0 {
                self.scene.spawn_popup(rx, ry - 10, format!("RING! +{earned}*"), rgb(255, 224, 72));
            } else {
                self.scene.spawn_popup(rx, ry - 10, "RING!", rgb(255, 224, 72));
            }
            self.add_bond(3);
            self.save_now();
        }
        if let Some(flip) = bounced_by_pet {
            self.rally += 1;
            let earned = if let Some(b) = &mut self.ball {
                let add = 1u32.min(12u32.saturating_sub(b.coins_earned));
                b.coins_earned += add;
                add
            } else {
                0
            };
            self.state.coins += earned;
            if self.rally > self.state.best_rally {
                self.state.best_rally = self.rally;
                if self.rally == 5 {
                    self.log_memory("HIT A 5X BALL RALLY!");
                }
            }
            self.record_quest(QUEST_RALLY, self.rally, true);
            self.play_sfx(SoundCue::BallBounce { rally: self.rally });
            self.trigger_haptic(HapticCue::Bounce);
            self.state.happy = (self.state.happy + 22).min(1000);
            self.state.energy = (self.state.energy - 10).max(0);
            self.scene.spawn(ParticleKind::Sparkle, self.pet.cx(), self.pet.head(), 5);
            self.scene.spawn(ParticleKind::Heart, self.pet.cx(), self.pet.head(), 2);
            if earned > 0 {
                self.scene.spawn_popup(self.pet.cx(), self.pet.head() - 8, "+1*", rgb(255, 220, 96));
            }
            self.pet.hop_facing(1, 14, 22, flip);
            self.add_bond(2);
            self.mood();
            self.save_now();
        }
        if clear_ball {
            let was_interactive = self.ball.as_ref().is_some_and(|b| b.interactive);
            self.ball = None;
            self.rally = 0;
            if was_interactive && !self.state.asleep && !self.is_eating() {
                self.pet.stand(Some(45));
            }
        }
    }

    fn minute(&mut self) {
        let bed = self.bed();
        self.state.age += 1;
        if self.state.asleep {
            self.state.energy += 25;
            self.state.hunger -= 2;
            if self.state.energy >= 1000 && !bed {
                self.wake();
                self.since_save = SAVE_EVERY_MINUTES;
            }
        } else {
            self.state.hunger -= 4;
            self.state.happy -= 5;
            self.state.energy -= 3;
            if self.state.energy <= 0 || (bed && self.state.lamp_override != Some(true)) {
                self.state.asleep = true;
                self.bedtime();
                self.since_save = SAVE_EVERY_MINUTES;
            }
        }
        if !self.state.auto_weather && self.state.age.is_multiple_of(180) && self.rng.range(0, 100) < 35 {
            let roll = self.rng.range(0, 100);
            self.state.weather = if roll < 62 {
                Weather::Clear
            } else if roll < 88 {
                Weather::Rain
            } else {
                Weather::Snow
            };
            self.scene.weather = self.state.weather;
        }
        self.state.hunger = self.state.hunger.clamp(0, 1000);
        self.state.happy = self.state.happy.clamp(0, 1000);
        self.state.energy = self.state.energy.clamp(0, 1000);
        self.mood();
        self.check_trinkets();
        self.since_save += 1;
        if self.since_save >= SAVE_EVERY_MINUTES {
            self.save_now();
        }
    }

    // ---- rendering ----------------------------------------------------------

    fn draw_world(&mut self, show_app_fx: bool) -> Room {
        let preview_item = if show_app_fx {
            match self.overlay {
                Overlay::PurchaseConfirm { item, peek_orig: false, .. } => Some(item),
                _ => None,
            }
        } else {
            None
        };
        let preview_light = if show_app_fx {
            match self.overlay {
                Overlay::PurchaseConfirm { preview_light, .. } => preview_light,
                _ => None,
            }
        } else {
            None
        };

        let target_theme = match preview_item {
            Some(PurchaseItem::Room(idx)) => idx % ROOM_THEMES.len(),
            _ => self.state.theme as usize,
        };
        if self.scene.theme != target_theme {
            self.scene.set_theme(target_theme);
        }
        let saved_room = preview_light.map(|r| self.scene.swap_room_preview(r));
        let rendered_room = self.scene.room;

        let eff_hat = match preview_item {
            Some(PurchaseItem::Hat(idx)) => (idx % HATS.len()) as u8,
            _ => self.state.hat,
        };
        let eff_prop_left = match preview_item {
            Some(PurchaseItem::Prop { idx, right: false }) => (idx % PROPS.len()) as u8,
            _ => self.state.prop,
        };
        let eff_prop_right = match preview_item {
            Some(PurchaseItem::Prop { idx, right: true }) => (idx % PROPS.len()) as u8,
            _ => self.state.prop_right,
        };
        let eff_wall_decor = match preview_item {
            Some(PurchaseItem::WallDecor(idx)) => (idx % WALL_DECORS.len()) as u8,
            _ => self.state.wall_decor,
        };
        let preview_floor_toy = match preview_item {
            Some(PurchaseItem::Toy(idx)) => {
                let (tx, ty) = self.preview_toy_pos();
                Some(FloorToy { toy_idx: idx % TOYS.len(), x: tx, y: ty, bounce: self.preview_toy_bounce })
            }
            _ => None,
        };

        let unix_now = save::unix_now();
        let today = match self.real_local_secs() {
            Some(local_secs) => local_day_from(unix_now, local_secs),
            None => unix_now / 86_400,
        };

        {
            let c = &mut self.canvas;
            let scene = &self.scene;
            let night = scene.room.night();
            let ring = if show_app_fx { self.ball.as_ref().and_then(|b| b.bonus_ring) } else { None };
            let species_idx = match self.overlay {
                Overlay::Pets { browsing, .. } => browsing,
                _ => self.state.pet as usize,
            };

            let in_battle = show_app_fx && matches!(self.minigame, Some(ActiveMiniGame::Battle(_)));
            let show_visitor = show_app_fx && !in_battle && !matches!(self.overlay, Overlay::Pets { .. });
            let my_sil = self.pet.silhouette();
            let vis_sil = if show_visitor { self.visitor.as_ref().map(|v| v.silhouette()) } else { None };
            let mut casters: [&dyn Caster; 2] = [&my_sil, &my_sil];
            let caster_len = if in_battle {
                0
            } else if let Some(ref vs) = vis_sil {
                casters[1] = vs;
                2
            } else {
                1
            };

            let aod_mode = !show_app_fx;
            let aod_slow = aod_mode && self.aod_interval_ms >= 3_000;

            let mut pet_glows = Vec::with_capacity(2);
            if !in_battle {
                if let Some(g) = self.pet.glow_spill(species_idx, aod_slow) {
                    pet_glows.push(g);
                }
                if show_visitor && let Some(vis) = &self.visitor && let Some(g) = vis.glow_spill(aod_slow) {
                    pet_glows.push(g);
                }
            }

            let orb_glow = if show_app_fx {
                match &self.minigame {
                    Some(ActiveMiniGame::Melody(m)) => m.active_orb_glow(),
                    _ => None,
                }
            } else {
                None
            };

            let harvest_ready =
                self.state.plant_stage >= 3 && (today == 0 || self.state.plant_water_day == 0 || today > self.state.plant_water_day);
            let draw_params = SceneDrawParams {
                casters: &casters[..caster_len],
                pet_glows: &pet_glows,
                orb_glow,
                unlocked_trinkets: self.state.trinkets,
                pet_idx: self.state.pet as usize,
                frame_art: self.state.frame_art,
                bond_level: self.state.bond_level(),
                plant_stage: self.state.plant_stage,
                plant_harvest_ready: harvest_ready,
                equipped_prop_left: eff_prop_left,
                equipped_prop_right: eff_prop_right,
                wall_decor: eff_wall_decor,
                guest_species: &self.state.guest_species,
                bonus_ring: ring,
                aod_mode,
                aod_slow,
                aod_serial: self.aod_serial,
                low_hunger_bowl: aod_mode && self.state.hunger < LOW,
                friend_online_glint: aod_mode
                    && (self.net.incoming_invite().is_some() || !self.net.peers().is_empty()),
                unix_now,
            };
            scene.draw_back(c, &draw_params);

            if !in_battle {
            // Floor ball with subtle motion trail when flying fast!
            if let Some(b) = &self.ball {
                let bx = b.x >> 4;
                let by = b.y >> 4;
                if show_app_fx && (b.vx.abs() + b.vy.abs() > 36) {
                    for (i, &(tx, ty)) in b.trail.iter().enumerate().rev() {
                        let a = (70 - i as u8 * 16).max(16);
                        let r = (5 - i as i32).max(2);
                        c.fill_circle(tx, ty, r, argb(a, 255, 236, 176));
                    }
                }
                let height = (b.floor_y - by).max(0);
                let rx = (10 * (60 - height.min(45)) / 60).max(3);
                c.fill_circle(bx, b.floor_y - 1, rx / 2 + 1, argb(90, 20, 14, 24));
                let turn = bx.div_euclid(18).rem_euclid(4);
                sprite::BALL.draw_turned(c, bx - 12, by - 24, 2, turn, |col, x, y| scene.light(col, x, y, b.floor_y));
            }

            // Floor treat (with cute little ceramic plate underneath & progressive bite chunks!)
            if let Some(f) = &self.food {
                let treat = &TREATS[f.treat_idx % TREATS.len()];
                let w = treat.icon.w * treat.scale;
                let h = treat.icon.h * treat.scale;
                c.fill_circle(f.x, f.y - 2, 11, argb(190, 242, 232, 220));
                c.fill_circle(f.x, f.y - 2, 8, argb(165, 226, 212, 198));
                let hop = if f.chomp_hop > 4 { -2 } else if f.chomp_hop > 0 { -1 } else { 0 };
                treat.icon.draw_bitten(
                    c,
                    f.x - w / 2,
                    f.y - h - 2 + hop,
                    treat.scale,
                    f.bites,
                    f.from_right,
                    |col, x, y| scene.light(col, x, y, f.y),
                );
            }

            // Floor toy (drawn behind pet if higher on the floor; otherwise drawn in front after pet).
            let shown_toy = preview_floor_toy.as_ref().or(self.toy.as_ref());
            let toy_behind = shown_toy.is_some_and(|t| t.y < self.pet.feet());
            if toy_behind && let Some(t) = shown_toy {
                scene::draw_floor_toy(c, scene, t.toy_idx, t.x, t.y, self.clock, t.bounce);
            }

            // Depth-sorted creature rendering (local pet + visiting playdate friend)!
            if show_visitor && let Some(vis) = &self.visitor {
                if vis.feet() < self.pet.feet() {
                    vis.draw(c, scene, aod_slow);
                    self.pet.draw(c, scene, species_idx, eff_hat, aod_slow);
                } else {
                    self.pet.draw(c, scene, species_idx, eff_hat, aod_slow);
                    vis.draw(c, scene, aod_slow);
                }
            } else {
                self.pet.draw(c, scene, species_idx, eff_hat, aod_slow);
            }

            if !toy_behind && let Some(t) = shown_toy {
                scene::draw_floor_toy(c, scene, t.toy_idx, t.x, t.y, self.clock, t.bounce);
            }

            // Fireflies, dust motes, daytime butterfly, particles, ripples, popups
            scene.draw_front(c, show_app_fx);

            if show_visitor && let Some(vis) = &self.visitor {
                let tag = format!("^{}", &vis.name[..vis.name.len().min(9)]);
                let tw = font::width(&tag) + 8;
                let tx = (vis.cx() - tw / 2).clamp(6, ROOM_W - tw - 6);
                let ty = (vis.feet() + 4).min(ROOM_H - 16);
                let bg = if night { argb(190, 34, 28, 50) } else { argb(200, 252, 244, 232) };
                let bd = if night { rgb(156, 134, 186) } else { rgb(176, 126, 98) };
                let tc = if night { rgb(248, 242, 232) } else { rgb(74, 48, 44) };
                c.fill_round_rect(tx, ty, tw, 11, 4, bg, Some(bd));
                font::draw_centered(c, tx + tw / 2, ty + 2, &tag, tc, None);

                if let Some((e, _)) = vis.emote
                    && !vis.asleep()
                {
                    let e_idx = (e as usize) % EMOTES.len();
                    let ex = vis.cx() - 12;
                    let ey = (vis.head() - 32).max(CORE_Y + 24);
                    EMOTES[e_idx].draw(c, ex, ey, 2, scene::icon_night(night));
                }
            }

            if let Some((zx, zy)) = self.pet.zzz(24) {
                sprite::ZZZ.draw(c, zx, zy, 2, |col, _, _| col);
            }

            if let Some((e, _)) = self.emote
                && !self.pet.asleep()
            {
                let (sway, bob) = match e {
                    Emote::Note => (
                        if (self.clock / 30).is_multiple_of(2) { -10 } else { 10 },
                        ((self.clock / 15) % 2) as i32 * 2,
                    ),
                    _ => (0, 0),
                };
                let ex = self.pet.cx() - 12 + sway;
                let ey = (self.pet.head() - 32 - bob).max(CORE_Y + 24);
                EMOTES[e as usize].draw(c, ex, ey, 2, scene::icon_night(night));
            }

            if self.pet.asleep() {
                // Soft translucent moonlit dream bubble instead of awake need bubbles!
                let cycle = (self.clock / 220) % 5;
                if cycle == 0 || cycle == 2 {
                    let dream_kind = ((self.clock / 660) + self.state.pet) as u8;
                    let fav = SPECIES[species_idx % SPECIES.len()].favorite_treat;
                    let on_left = self.pet.cx() > 140;
                    let bx = if on_left {
                        (self.pet.cx() - 62).max(10)
                    } else {
                        (self.pet.cx() + 26).min(ROOM_W - 36)
                    };
                    let by = (self.pet.head() - 42).max(CORE_Y + 34);
                    scene::draw_dream_bubble(c, bx, by, dream_kind, fav, on_left);
                }
            } else if let Some((kind, _)) = self.bubble {
                // In AOD mode, low hunger already shows the diegetic empty floor bowl unless sick
                if !(aod_mode && kind == 0) {
                    let bx = (self.pet.cx() + 12).min(ROOM_W - 38);
                    let by = (self.pet.head() - 42).max(CORE_Y + 34);
                    scene::draw_thought_bubble(c, bx, by, night, kind);
                }
            }
            }
        }

        if let Some(saved) = saved_room {
            self.scene.restore_room_preview(saved);
        }
        rendered_room
    }

    pub fn take_pending_url(&mut self) -> Option<&'static str> {
        self.pending_url.take()
    }

    pub fn render_aod(&mut self, out: &mut [u32]) {
        self.aod_serial = self.aod_serial.wrapping_add(1);
        let _ = self.draw_world(false);
        let start = (CORE_Y * ROOM_W) as usize;
        let len = (CORE_SIZE * CORE_SIZE) as usize;
        out[..len].copy_from_slice(&self.canvas.px[start..start + len]);
    }

    /// Render a clean HUD-free widget crop (`ROOM_W x crop_h`) centered on the
    /// core room, ready for nearest-neighbor scaling on Android Home Screen widgets.
    pub fn render_widget_crop(&mut self, crop_h: i32, out: &mut [u32]) -> i32 {
        let _ = self.draw_world(false);
        let h = crop_h.clamp(220, ROOM_H);
        let y0 = (CORE_Y + CORE_SIZE / 2 - h / 2).clamp(0, ROOM_H - h);
        let start = (y0 * ROOM_W) as usize;
        let len = (h * ROOM_W) as usize;
        if out.len() >= len {
            out[..len].copy_from_slice(&self.canvas.px[start..start + len]);
            h
        } else {
            0
        }
    }

    fn draw_app_canvas(&mut self, vp: Viewport) -> bool {
        let rendered_room = self.draw_world(true);
        let night = rendered_room.night();
        if let Some(mg) = &self.minigame {
            match mg {
                ActiveMiniGame::Catch(sc) => sc.draw(&mut self.canvas, vp, night),
                ActiveMiniGame::Melody(m) => m.draw(&mut self.canvas, vp, night),
                ActiveMiniGame::Battle(b) => b.draw(&mut self.canvas, vp, &self.scene, night),
                ActiveMiniGame::Summary { reward, .. } => minigame::draw_summary(&mut self.canvas, vp, reward, night),
            }
        } else {
            let sick = self.is_sick();
            let toast = self.toast.as_ref().map(|(s, _)| s.as_str());
            let pressed = self.drag.as_ref().and_then(|d| d.pressed_hit);
            let brush_cd_rem = self.state.brush_ready_at.saturating_sub(save::unix_now());
            let mp = Self::hud_multiplayer(&self.net, &self.visitor);
            let active_toy = self.active_toy();
            hud::draw(
                &mut self.canvas,
                vp,
                &self.state,
                rendered_room,
                sick,
                self.clock,
                self.overlay,
                self.brush_mode,
                self.brush_strokes,
                brush_cd_rem,
                self.rally,
                toast,
                pressed,
                self.cursor,
                &mp,
                &self.text_buf,
                active_toy,
            );
        }
        night
    }

    /// Render the visible interactive app canvas (`ROOM_W x vp.vis_h`, unscaled)
    /// into `out` and return `(vis_h, night)`. Ideal for hardware-scaled surfaces.
    pub fn render_app_unscaled(&mut self, vp: Viewport, out: &mut [u32]) -> (i32, bool) {
        let night = self.draw_app_canvas(vp);
        let start = (vp.view_y0 * ROOM_W) as usize;
        let len = (vp.vis_h * ROOM_W) as usize;
        if out.len() >= len {
            out[..len].copy_from_slice(&self.canvas.px[start..start + len]);
            (vp.vis_h, night)
        } else {
            (0, night)
        }
    }

    pub fn render_app(&mut self, vp: Viewport, out: &mut [u32]) {
        let night = self.draw_app_canvas(vp);
        vp.blit(&self.canvas, out, night);
    }
}

/// Map standard Linux evdev keycodes (QWERTY) to uppercase ASCII for physical keyboard typing.
fn evdev_keycode_to_char(code: u32) -> Option<char> {
    match code {
        2 => Some('1'),
        3 => Some('2'),
        4 => Some('3'),
        5 => Some('4'),
        6 => Some('5'),
        7 => Some('6'),
        8 => Some('7'),
        9 => Some('8'),
        10 => Some('9'),
        11 => Some('0'),
        12 => Some('-'),
        16 => Some('Q'),
        17 => Some('W'),
        18 => Some('E'),
        19 => Some('R'),
        20 => Some('T'),
        21 => Some('Y'),
        22 => Some('U'),
        23 => Some('I'),
        24 => Some('O'),
        25 => Some('P'),
        30 => Some('A'),
        31 => Some('S'),
        32 => Some('D'),
        33 => Some('F'),
        34 => Some('G'),
        35 => Some('H'),
        36 => Some('J'),
        37 => Some('K'),
        38 => Some('L'),
        44 => Some('Z'),
        45 => Some('X'),
        46 => Some('C'),
        47 => Some('V'),
        48 => Some('B'),
        49 => Some('N'),
        50 => Some('M'),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static GAME_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_save_path(label: &str) -> std::path::PathBuf {
        let pid = std::process::id();
        let seq = GAME_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("upaaod-game-test-{pid}-{seq}-{label}"));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("pet")
    }

    #[test]
    fn local_day_from_rolls_over_at_local_midnight() {
        // UTC-5 (NY): 02:00 UTC on day 20000 is 21:00 local on day 19999.
        assert_eq!(local_day_from(20_000 * 86_400 + 2 * 3600, 21 * 3600), 19_999);
        // UTC-5 (NY): 05:01 UTC on day 20000 is 00:01 local on day 20000.
        assert_eq!(local_day_from(20_000 * 86_400 + 5 * 3600 + 60, 60), 20_000);
        // UTC+9 (Tokyo): 16:00 UTC on day 20000 is 01:00 local on day 20001.
        assert_eq!(local_day_from(20_000 * 86_400 + 16 * 3600, 3600), 20_001);
        // UTC+0: matches UTC day.
        assert_eq!(local_day_from(20_000 * 86_400 + 12 * 3600, 12 * 3600), 20_000);
        // UTC+12 (NZST/Fiji): canonicalizes to +43_200 so rollover happens at local midnight (12:00 UTC), not noon!
        assert_eq!(local_day_from(20_000 * 86_400 + 11 * 3600 + 59 * 60, 23 * 3600 + 59 * 60), 20_000);
        assert_eq!(local_day_from(20_000 * 86_400 + 12 * 3600, 0), 20_001);
        assert_eq!(local_day_from(20_000 * 86_400 + 23 * 3600 + 59 * 60, 11 * 3600 + 59 * 60), 20_001);
        assert_eq!(local_day_from(20_001 * 86_400, 12 * 3600), 20_001);
    }

    #[test]
    fn inbound_multiplayer_rate_limiting_and_debounced_saves() {
        let path = temp_save_path("mp-ratelimit");
        let mut g = Game::new_with_save(0, 12 * 3600, 42, Some(path.clone()));
        g.overlay = Overlay::None;
        g.save_now();
        let mtime0 = std::fs::metadata(&path).unwrap().modified().unwrap();
        let len0 = std::fs::metadata(&path).unwrap().len();

        // Advance to t = 1.0s (< 3s debounce window since save at t = 0).
        g.tick(1_000_000);

        // FriendPettedMe cooldown: 1.5s. Spam 5 times at t=1.0s -> only 1 counts (+3 bond).
        let bond0 = g.state.bond;
        for _ in 0..5 {
            g.handle_net_event(NetEvent::FriendPettedMe { from_name: "PAL".into() });
        }
        assert_eq!(g.state.bond, bond0 + 3);
        // Still blocked at t=2.4s, allowed at t=2.5s.
        g.tick(2_400_000);
        g.handle_net_event(NetEvent::FriendPettedMe { from_name: "PAL".into() });
        assert_eq!(g.state.bond, bond0 + 3);
        g.tick(2_500_000);
        g.handle_net_event(NetEvent::FriendPettedMe { from_name: "PAL".into() });
        assert_eq!(g.state.bond, bond0 + 6);

        // GiftReceived cooldown: 3.0s; marks dirty without synchronous disk write!
        let bond1 = g.state.bond;
        let diary1 = g.state.diary.len();
        g.handle_net_event(NetEvent::GiftReceived { from_name: "PAL".into(), treat_idx: 1, card_idx: 0 });
        g.handle_net_event(NetEvent::GiftReceived { from_name: "PAL".into(), treat_idx: 2, card_idx: 0 });
        assert_eq!(g.state.bond, bond1 + 6);
        assert_eq!(g.state.diary.len(), diary1 + 1);
        assert!(g.save_dirty, "inbound gift must mark save_dirty instead of writing synchronously");
        // Verify file on disk was NOT rewritten yet (still within 3s of t=0).
        let meta_mid = std::fs::metadata(&path).unwrap();
        assert_eq!(meta_mid.len(), len0);
        assert_eq!(meta_mid.modified().unwrap(), mtime0);

        // PostcardReceived cooldown: 2.0s.
        let bond2 = g.state.bond;
        g.handle_net_event(NetEvent::PostcardReceived { from_name: "PAL".into(), card_idx: 0 });
        g.handle_net_event(NetEvent::PostcardReceived { from_name: "PAL".into(), card_idx: 1 });
        assert_eq!(g.state.bond, bond2 + 3);

        // WaveReceived (1.0s), BallPassed (0.8s), MusicJamReceived (4.0s).
        let bond3 = g.state.bond;
        g.handle_net_event(NetEvent::WaveReceived { from_name: "PAL".into(), emote: 0 });
        g.handle_net_event(NetEvent::WaveReceived { from_name: "PAL".into(), emote: 1 });
        g.handle_net_event(NetEvent::BallPassed { from_name: "PAL".into(), x: 100, y: 260, vx: 20, vy: -30, rally: 3 });
        g.handle_net_event(NetEvent::BallPassed { from_name: "PAL".into(), x: 120, y: 260, vx: 20, vy: -30, rally: 9 });
        assert_eq!(g.rally, 3, "second BallPassed within 0.8s must be dropped");
        g.handle_net_event(NetEvent::MusicJamReceived { from_name: "PAL".into() });
        g.handle_net_event(NetEvent::MusicJamReceived { from_name: "PAL".into() });
        assert_eq!(g.state.bond, bond3 + 4, "second MusicJamReceived within 4.0s must be dropped");

        // Tick to t = 3.0s -> debounced dirty save flushes once!
        g.tick(3_000_000);
        assert!(!g.save_dirty, "debounced save must flush at >= 3s");
        let (on_disk, _) = save::load_from(path.clone());
        assert_eq!(on_disk.unwrap().0.bond, g.state.bond);

        // Another GiftReceived after 3s cooldown (at t=5.5s) -> marks dirty; disconnect flushes immediately!
        g.tick(5_500_000);
        let bond4 = g.state.bond;
        g.handle_net_event(NetEvent::GiftReceived { from_name: "PAL".into(), treat_idx: 3, card_idx: 0 });
        assert_eq!(g.state.bond, bond4 + 6);
        assert!(g.save_dirty);
        g.handle_net_event(NetEvent::Disconnected { name: "PAL".into(), reason: DisconnectReason::Left });
        assert!(!g.save_dirty, "disconnect must flush dirty save immediately");
        let (on_disk2, _) = save::load_from(path.clone());
        assert_eq!(on_disk2.unwrap().0.bond, g.state.bond);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn handle_back_closes_minigames_and_overlays_cleanly() {
        let mut g = Game::new_ephemeral(0, 12 * 3600, 7);
        assert!(!g.handle_back(), "main room with no overlay or brush returns false");

        // Active brush mode is disabled by Back.
        g.brush_mode = true;
        assert!(g.handle_back());
        assert!(!g.brush_mode);
        assert!(!g.handle_back());

        // Minigames exit cleanly.
        g.start_catch_game();
        assert!(g.minigame.is_some());
        assert!(g.handle_back());
        assert!(g.minigame.is_none());

        g.start_melody_game();
        assert!(g.minigame.is_some());
        assert!(g.handle_back());
        assert!(g.minigame.is_none());

        g.start_battle();
        assert!(g.active_battle().is_some());
        assert!(g.handle_back());
        assert!(g.active_battle().is_none());

        // PurchaseConfirm room preview restores original room theme and returns to Wardrobe.
        assert_eq!(g.state.theme, 0);
        g.open_purchase_preview(PurchaseItem::Room(2), None);
        assert_eq!(g.scene.theme, 2);
        assert!(g.handle_back());
        assert_eq!(g.scene.theme, 0);
        assert!(matches!(g.overlay, Overlay::Wardrobe { tab: WardrobeTab::Rooms, .. }));
        // Second Back closes Wardrobe to Overlay::None.
        assert!(g.handle_back());
        assert_eq!(g.overlay, Overlay::None);

        // Pets overlay (non-first-time) restores previewed species on Back.
        g.select_browsing(3, false);
        assert!(g.handle_back());
        assert_eq!(g.overlay, Overlay::None);
        assert_eq!(g.state.pet, 0);

        // First-time adoption returns false (does not bypass adoption).
        g.overlay = Overlay::Pets { browsing: 0, first_time: true, tab: PetsTab::Pets, page: 0 };
        assert!(!g.handle_back());
    }

    #[test]
    fn is_lan_active_tracks_transport_mode() {
        let mut g = Game::new_ephemeral(0, 12 * 3600, 99);
        assert!(!g.is_lan_active());
        assert!(!g.is_multiplayer_active());
        if g.net.start_lan().is_ok() {
            assert!(g.is_lan_active());
            assert!(g.is_multiplayer_active());
            g.pause_multiplayer();
            assert!(!g.is_lan_active());
            assert!(!g.is_multiplayer_active());
        }
    }

    #[test]
    fn reload_save_if_newer_updates_game_state_and_scene() {
        let path = temp_save_path("game-reload");
        let mut g = Game::new_with_save(0, 12 * 3600, 11, Some(path.clone()));
        g.overlay = Overlay::None;
        g.save_now();
        assert!(!g.reload_save_if_newer());

        // Simulate external widget action modifying the save on disk.
        let mut ext = Game::new_with_save(0, 12 * 3600, 22, Some(path.clone()));
        ext.overlay = Overlay::None;
        ext.state.theme = 2;
        ext.state.unlocked_themes |= 1 << 2;
        ext.state.weather = Weather::Rain;
        ext.widget_quick_pet();

        assert!(g.reload_save_if_newer());
        assert_eq!(g.state.theme, 2);
        assert_eq!(g.scene.theme, 2);
        assert_eq!(g.state.weather, Weather::Rain);
        assert_eq!(g.scene.weather, Weather::Rain);
        assert_eq!(g.state.pets_given, 1);
        assert!(!g.reload_save_if_newer());

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
