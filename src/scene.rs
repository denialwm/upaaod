//! The living room environment: 6 unlockable room themes, feathered volumetric
//! god rays, 5-tap soft-penumbra lamp shadows, per-theme lamp color signatures,
//! continuous 24h golden-hour & blue-hour atmospheric grading, radial floor
//! bounce lighting (lamp, fireflies, bioluminescent pets, Crystal Orb),
//! rainstorm distant lightning, interactive floor room props, live wall clock,
//! dynamic framed pet portrait, bond-blooming plant flowers, ceiling fairy
//! lights, shelf collectibles, tap ripples, floating popups, and particles.

use crate::assets::{self, CORE_Y, ROOM_W};
use crate::color::{Canvas, alpha, argb, boost, mix, over, rgb, shade, tint, unpack};
use crate::font;
use crate::light::{self, Beam, Caster, Volume, WALL_BASE};
use crate::pet::Rng;
use crate::sprite::{self, CREATURES, IDLE, PROPS, ROOM_THEMES, TRINKETS};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Room {
    Day = 0,
    Evening = 1,
    Dark = 2,
}

impl Room {
    pub fn night(self) -> bool {
        self != Room::Day
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weather {
    Clear = 0,
    Rain = 1,
    Snow = 2,
}

impl Weather {
    pub fn from_u8(v: u8) -> Self {
        match v % 3 {
            1 => Weather::Rain,
            2 => Weather::Snow,
            _ => Weather::Clear,
        }
    }

    pub fn next(self) -> Self {
        Self::from_u8(self as u8 + 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Weather::Clear => "CLEAR",
            Weather::Rain => "RAINY",
            Weather::Snow => "SNOWY",
        }
    }
}

pub const LAMP: (i32, i32) = (191, CORE_Y + 141);
pub const SHELF_TOP_Y: i32 = 119;
pub const SHELF_X0: i32 = 75;
/// Floor prop resting spots (inside the 240x240 core room, left and right of the rug).
pub const PROP_POS: (i32, i32) = (44, CORE_Y + 224);
pub const PROP_RIGHT_POS: (i32, i32) = (196, CORE_Y + 224);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

/// Derive calendar season (northern hemisphere) from Unix seconds without external crates.
pub fn season_from_unix(unix_secs: u64) -> Season {
    let days = (unix_secs / 86_400) as i64;
    // Civil day-of-year using Howard Hinnant's algorithm
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    match month {
        3..=5 => Season::Spring,
        6..=8 => Season::Summer,
        9..=11 => Season::Autumn,
        _ => Season::Winter,
    }
}

pub fn clock_center(theme: usize) -> (i32, i32) {
    ROOM_THEMES[theme % ROOM_THEMES.len()].clock_xy
}

pub fn frame_rect(theme: usize) -> (i32, i32, i32, i32) {
    ROOM_THEMES[theme % ROOM_THEMES.len()].frame_rect
}

const FAIRY_BULBS: [(i32, i32); 15] = [
    (6, 50),
    (20, 55),
    (36, 57),
    (52, 55),
    (68, 50),
    (84, 50),
    (100, 55),
    (119, 57),
    (138, 55),
    (155, 50),
    (172, 50),
    (186, 55),
    (203, 57),
    (220, 55),
    (233, 50),
];

const LIGHT_R: i32 = 122;
const GLOW_R: i32 = 64;

const EVENING_AMBIENT: [u32; 3] = [142, 136, 152];
const DARK_AMBIENT: [u32; 3] = [94, 102, 134];
const GLOW_MAX: u32 = 66;
const SHADOW_DEPTH: u32 = 152;

const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
const FADE_FRAMES: u32 = 2;
const FALLOFF_N: usize = (LIGHT_R * LIGHT_R / 32 + 1) as usize;

fn build_falloff() -> Vec<u8> {
    let mut t = vec![0u8; FALLOFF_N];
    for (i, v) in t.iter_mut().enumerate() {
        let d = ((i as f64) * 32.0).sqrt() as i32;
        let k = (LIGHT_R - d).max(0) * 255 / LIGHT_R;
        *v = (k * k / 255) as u8;
    }
    t
}

// ---- motes (fireflies & sunbeam dust) ---------------------------------------

#[derive(Clone, Copy)]
struct Mote {
    x: i32,
    y: i32,
    z: i32,
    vx: i32,
    vy: i32,
    phase: u32,
    period: u32,
    flare: u32,
}

const FLIES: usize = 7;
const DUST: usize = 16;
const FLY_AREA: (i32, i32, i32, i32) = (32, CORE_Y + 106, 208, CORE_Y + 230);
const DUST_AREA: (i32, i32, i32, i32) = (28, CORE_Y + 40, 212, CORE_Y + 240);
const FLY_COLOUR: [u32; 3] = [220, 255, 120];
const DUST_COLOUR: [u32; 3] = [255, 248, 220];

impl Mote {
    fn new(rng: &mut Rng, area: (i32, i32, i32, i32)) -> Self {
        Mote {
            x: rng.range(area.0, area.2) * 16,
            y: rng.range(area.1, area.3) * 16,
            z: rng.range(20, 150),
            vx: 0,
            vy: 0,
            phase: rng.range(0, 400) as u32,
            period: rng.range(140, 260) as u32,
            flare: 0,
        }
    }

    fn level(&self) -> u32 {
        if self.flare > 0 {
            return 5;
        }
        let p = self.phase % self.period;
        let half = self.period / 2;
        let tri = if p < half { p } else { self.period - p };
        (tri * 7 / half).saturating_sub(3)
    }

    fn fly(&mut self, rng: &mut Rng, area: (i32, i32, i32, i32), max: i32, fall: i32, toward: Option<(i32, i32)>) {
        self.phase += 1;
        self.flare = self.flare.saturating_sub(1);
        let (pull_x, pull_y) = match toward {
            Some((x, y)) if rng.range(0, 3) == 0 => ((x * 16 - self.x).signum(), (y * 16 - self.y).signum()),
            _ => (0, 0),
        };
        let cap = if self.flare > 0 { max * 3 } else { max };
        self.vx = (self.vx + rng.range(-1, 2) + pull_x).clamp(-cap, cap);
        self.vy = (self.vy + rng.range(-1, 2) + pull_y).clamp(-cap + fall, cap + fall);
        self.x += self.vx;
        self.y += self.vy;
        if self.x < area.0 * 16 || self.x > area.2 * 16 {
            self.vx = -self.vx;
            self.x = self.x.clamp(area.0 * 16, area.2 * 16);
        }
        if self.y < area.1 * 16 {
            self.vy = self.vy.abs();
            self.y = area.1 * 16;
        }
        if self.y > area.3 * 16 {
            if fall > 0 {
                self.y = area.1 * 16;
            } else {
                self.vy = -self.vy.abs();
                self.y = area.3 * 16;
            }
        }
    }
}

// ---- daytime butterfly, night shooting star, ripples, popups ----------------

struct Butterfly {
    x: i32, // 1/16 px
    y: i32,
    vx: i32,
    vy: i32,
    active: bool,
    cooldown: u32,
    flap: u32,
}

struct ShootingStar {
    x: i32, // 1/16 px
    y: i32,
    vx: i32,
    vy: i32,
    life: u32,
    cooldown: u32,
}

struct Ripple {
    x: i32,
    y: i32,
    age: u32,
    gold: bool,
}

struct Popup {
    x: i32,
    y: i32, // 1/16 px
    text: String,
    color: u32,
    life: u32,
    max_life: u32,
}

// ---- interactive particles --------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ParticleKind {
    Heart,
    Sparkle,
    Bubble,
    Crumb,
    Leaf,
    Note,
    DustPuff,
    WaterDrop,
}

#[derive(Clone, Copy)]
struct PaneDrop {
    x: i32,
    y: i32, // 1/16 px
    speed: i32,
    pause: u32,
}

#[derive(Clone, Copy)]
struct SeasonPetal {
    x: i32, // 1/16 px
    y: i32, // 1/16 px
    vx: i32,
    vy: i32,
    hue: u8,
}

#[derive(Clone, Copy)]
struct Particle {
    kind: ParticleKind,
    x: i32,
    y: i32,
    vx: i32,
    vy: i32,
    life: u32,
    max_life: u32,
    color: u32,
}

// ---- stars, weather drops, clouds -------------------------------------------

const STARS: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Twinkle {
    Still,
    Dim,
    Sparkle,
}

#[derive(Clone, Copy)]
struct Star {
    x: i32,
    y: i32,
    state: Twinkle,
    next: u32,
}

#[derive(Clone, Copy)]
struct Drop {
    x: i32,
    y: i32,
    speed: i32,
    len: i32,
}

pub const SKY_PERIOD: u32 = 2 * 60 * 60;

fn sky_body(seconds: u32) -> (i32, i32) {
    let p = (seconds % SKY_PERIOD) as i32;
    let x = 66 + p * 108 / SKY_PERIOD as i32;
    let q = p * 1024 / SKY_PERIOD as i32;
    let arc = 4 * q * (1024 - q) / 1024;
    (x, CORE_Y + 82 - arc * 38 / 1024)
}

fn sky_beam((x, y): (i32, i32)) -> Beam {
    Beam { kx: -(x - 120) * 4, ky: 200 + (CORE_Y + 82 - y) * 3 }
}

const SUN: [u32; 3] = [255, 228, 138];
const SUN_GOLDEN: [u32; 3] = [255, 166, 92];
const SUN_MIX: u32 = 124;
const MOON_BOOST: [u32; 3] = [48, 68, 118];
const SUN_AIR: ([u32; 3], u32) = ([255, 244, 206], 46);
const GOLDEN_AIR: ([u32; 3], u32) = ([255, 184, 118], 62);
const MOON_AIR: ([u32; 3], u32) = ([168, 192, 255], 54);

const CLOUDS: usize = 3;
const CLOUD_SPEED: (i32, i32) = (3, 6);
const CLOUD_BAND: (i32, i32) = (40, 196);
const CLOUD_ROWS: (i32, i32) = (CORE_Y + 36, CORE_Y + 90);
const CLOUD_NIGHT: ([u32; 3], u32) = ([58, 60, 104], 192);
const CLOUD_RAIN: ([u32; 3], u32) = ([122, 134, 152], 170);
const CLOUD_SHADE: u32 = 36;

const FLY_LIGHT_R: i32 = 28;
const FLY_LIGHT: u32 = 44;

#[derive(Clone, Copy)]
struct Cloud {
    sprite: usize,
    flip: bool,
    x: i32,
    y: i32,
    speed: i32,
}

impl Cloud {
    fn new(rng: &mut Rng, x: i32) -> Self {
        let sprite = rng.range(0, light::CLOUDS.len() as i32) as usize;
        Cloud {
            sprite,
            flip: rng.range(0, 2) == 1,
            x: x * 256,
            y: rng.range(CLOUD_ROWS.0, CLOUD_ROWS.1),
            speed: rng.range(CLOUD_SPEED.0, CLOUD_SPEED.1 + 1),
        }
    }

    fn picture(&self) -> &'static light::SkySprite {
        &light::CLOUDS[self.sprite]
    }

    fn left(&self) -> i32 {
        self.x >> 8
    }

    fn covers(&self, x: i32, y: i32) -> bool {
        self.picture().alpha_at(x - self.left(), y - self.y, self.flip) > 0
    }
}

pub struct SceneDrawParams<'a> {
    pub casters: &'a [&'a dyn Caster],
    pub pet_glows: &'a [(i32, i32, [u32; 3], u32)],
    pub orb_glow: Option<(i32, i32, [u32; 3], u32)>,
    pub unlocked_trinkets: u8,
    pub pet_idx: usize,
    pub frame_art: u8,
    pub bond_level: u32,
    pub plant_stage: u8,
    pub plant_harvest_ready: bool,
    pub equipped_prop_left: u8,
    pub equipped_prop_right: u8,
    pub wall_decor: u8,
    pub guest_species: &'a [u8],
    pub bonus_ring: Option<(i32, i32)>,
    pub aod_mode: bool,
    pub aod_slow: bool,
    pub aod_serial: u32,
    pub low_hunger_bowl: bool,
    pub friend_online_glint: bool,
    pub unix_now: u64,
}

pub struct Scene {
    pub room: Room,
    pub theme: usize,
    pub weather: Weather,
    fade: Option<(Room, u32)>,
    fade_clock: u32,
    glow: u32,
    clock: u32,
    warmth: u32,
    blue_hour: u32,
    lightning: u32,
    lightning_cd: u32,
    local_secs: u32,
    body: (i32, i32),
    beam: Beam,
    air: Volume,
    falloff: Vec<u8>,
    clouds: [Cloud; CLOUDS],
    clear: u32,
    toward: Option<(i32, i32)>,
    flies: [Mote; FLIES],
    dust: [Mote; DUST],
    stars: [Star; STARS],
    n_stars: usize,
    drops: Vec<Drop>,
    pane_drops: [PaneDrop; 7],
    season_petals: [SeasonPetal; 8],
    particles: Vec<Particle>,
    butterfly: Butterfly,
    shooting_star: ShootingStar,
    ripples: Vec<Ripple>,
    popups: Vec<Popup>,
    plant_rustle: u32,
    prop_anim: u32,
    prop_right_anim: u32,
    breeze: u32,
    rng: Rng,
}

impl Scene {
    pub fn new(theme: usize, room: Room, weather: Weather, seed: u32, sky_seconds: u32, local_secs: u32) -> Self {
        let mut rng = Rng::new(seed ^ 0x5EED);
        let flies = [(); FLIES].map(|_| Mote::new(&mut rng, FLY_AREA));
        let dust = [(); DUST].map(|_| Mote::new(&mut rng, DUST_AREA));
        let body = sky_body(sky_seconds);
        let mut x = CLOUD_BAND.0;
        let clouds = [(); CLOUDS].map(|_| {
            x += rng.range(30, 70);
            Cloud::new(&mut rng, x)
        });
        let win = light::window_rect(theme);
        let drops = (0..22)
            .map(|_| Drop {
                x: rng.range(win.x0, win.x0 + win.w) * 16,
                y: rng.range(win.y0, win.y0 + win.h) * 16,
                speed: rng.range(26, 46),
                len: rng.range(5, 9),
            })
            .collect();
        let pane_drops = [(); 7].map(|_| PaneDrop {
            x: rng.range(win.x0 + 3, (win.x0 + win.w - 3).max(win.x0 + 4)),
            y: rng.range(win.y0 + 2, (win.y0 + win.h - 4).max(win.y0 + 3)) * 16,
            speed: rng.range(2, 5),
            pause: rng.range(0, 40) as u32,
        });
        let season_petals = [(); 8].map(|_| SeasonPetal {
            x: rng.range(win.x0, win.x0 + win.w) * 16,
            y: rng.range(win.y0, win.y0 + win.h) * 16,
            vx: rng.range(-5, -1),
            vy: rng.range(2, 5),
            hue: rng.range(0, 3) as u8,
        });

        let mut s = Scene {
            room,
            theme,
            weather,
            fade: None,
            fade_clock: 0,
            glow: 5,
            clock: 0,
            warmth: golden_warmth(local_secs),
            blue_hour: twilight_blue_hour(local_secs),
            lightning: 0,
            lightning_cd: 340,
            local_secs,
            body,
            beam: sky_beam(body),
            air: Volume::new(),
            falloff: build_falloff(),
            clouds,
            clear: 256,
            toward: None,
            flies,
            dust,
            stars: [Star { x: 0, y: 0, state: Twinkle::Still, next: 0 }; STARS],
            n_stars: 0,
            drops,
            pane_drops,
            season_petals,
            particles: Vec::with_capacity(64),
            butterfly: Butterfly {
                x: 68 * 16,
                y: (CORE_Y + 135) * 16,
                vx: 6,
                vy: -2,
                active: true,
                cooldown: 0,
                flap: 0,
            },
            shooting_star: ShootingStar { x: 0, y: 0, vx: 0, vy: 0, life: 0, cooldown: 280 },
            ripples: Vec::with_capacity(8),
            popups: Vec::with_capacity(12),
            plant_rustle: 0,
            prop_anim: 0,
            prop_right_anim: 0,
            breeze: 0,
            rng,
        };
        s.find_stars();
        s.clear = s.clear_sky();
        s.air.bake_for(s.theme, s.beam);
        s
    }

    pub fn set_theme(&mut self, theme: usize) {
        self.theme = theme;
        self.find_stars();
        self.air.bake_for(self.theme, self.beam);
    }

    /// Temporarily switch the rendered lighting state (Day / Evening / Dark)
    /// for live shop previews without mutating simulation state or triggering fades.
    pub fn swap_room_preview(&mut self, room: Room) -> (Room, Option<(Room, u32)>, u32) {
        let saved = (self.room, self.fade, self.glow);
        self.room = room;
        self.fade = None;
        if room == Room::Evening {
            let p = self.clock % 300;
            let tri = if p < 150 { p } else { 300 - p };
            self.glow = 3 + tri * 4 / 150;
        }
        saved
    }

    pub fn restore_room_preview(&mut self, saved: (Room, Option<(Room, u32)>, u32)) {
        self.room = saved.0;
        self.fade = saved.1;
        self.glow = saved.2;
    }

    pub fn lamp_rgb(&self) -> [u32; 3] {
        let (r, g, b) = ROOM_THEMES[self.theme % ROOM_THEMES.len()].lamp_rgb;
        [r as u32, g as u32, b as u32]
    }

    pub fn sun_rim_rgb(&self) -> [u32; 3] {
        mix_rgb([255, 246, 206], [255, 192, 128], self.warmth)
    }

    pub fn beam_kx(&self) -> i32 {
        self.beam.kx
    }

    pub fn warmth(&self) -> u32 {
        self.warmth
    }

    #[inline(always)]
    pub fn lamp_falloff(&self, x: i32, y: i32) -> u32 {
        self.falloff(x - LAMP.0, y - LAMP.1)
    }

    #[inline(always)]
    fn falloff(&self, dx: i32, dy: i32) -> u32 {
        let i = ((dx * dx + dy * dy) >> 5) as usize;
        if i < self.falloff.len() { self.falloff[i] as u32 } else { 0 }
    }

    fn find_stars(&mut self) {
        let night = assets::room(self.theme, Room::Evening as usize);
        let win = light::window_rect(self.theme);
        self.n_stars = 0;
        let mut found = 0;
        for y in (win.y0..win.y0 + win.h).step_by(2) {
            for x in win.x0..win.x0 + win.w {
                if !light::glass(self.theme, x, y) {
                    continue;
                }
                let p = unpack(night[(y * ROOM_W + x) as usize]);
                if p[0] + p[1] + p[2] > 420 && self.n_stars < STARS {
                    let near = self.stars[..self.n_stars].iter().any(|s| (s.x - x).abs() < 6 && (s.y - y).abs() < 6);
                    found += 1;
                    if !near && found % 2 == 1 {
                        let next = self.rng.range(30, 400) as u32;
                        self.stars[self.n_stars] = Star { x, y, state: Twinkle::Still, next };
                        self.n_stars += 1;
                    }
                }
            }
        }
    }

    pub fn update(&mut self, want: Room, sky_seconds: u32, local_secs: u32) -> bool {
        self.clock = self.clock.wrapping_add(1);
        self.local_secs = local_secs;
        self.warmth = golden_warmth(local_secs);
        self.blue_hour = twilight_blue_hour(local_secs);
        self.plant_rustle = self.plant_rustle.saturating_sub(1);
        self.prop_anim = self.prop_anim.saturating_sub(1);
        self.prop_right_anim = self.prop_right_anim.saturating_sub(1);
        self.breeze = self.breeze.saturating_sub(1);

        // Occasional cozy distant rainstorm lightning flash!
        if self.weather == Weather::Rain {
            if self.lightning > 0 {
                self.lightning -= 1;
            } else if self.lightning_cd > 0 {
                self.lightning_cd -= 1;
            } else {
                self.lightning = 14;
                self.lightning_cd = self.rng.range(420, 900) as u32;
            }
        } else {
            self.lightning = 0;
        }

        // Clouds drift across the window.
        let cloud_mult = if self.weather == Weather::Rain { 2 } else { 1 };
        for c in &mut self.clouds {
            c.x += c.speed * cloud_mult;
            if c.left() > CLOUD_BAND.1 {
                let x = CLOUD_BAND.0 - c.picture().w - self.rng.range(0, 60);
                *c = Cloud::new(&mut self.rng, x);
                c.x = x * 256;
            }
        }
        self.clear = self.clear_sky();

        // Sun/moon arc (also re-bakes volume if theme switched).
        let body = sky_body(sky_seconds);
        if body != self.body {
            self.body = body;
            self.beam = sky_beam(body);
        }
        self.air.bake_for(self.theme, self.beam);

        // Room transition dissolve.
        match self.fade {
            Some((from, step)) => {
                self.fade_clock += 1;
                if self.fade_clock.is_multiple_of(FADE_FRAMES) {
                    self.fade = (step + 1 < 16).then_some((from, step + 1));
                }
            }
            None if want != self.room => {
                self.fade = Some((self.room, 0));
                self.fade_clock = 0;
                self.room = want;
            }
            None => {}
        }

        if self.room == Room::Evening {
            let p = self.clock % 300;
            let tri = if p < 150 { p } else { 300 - p };
            self.glow = 3 + tri * 4 / 150;
        }

        // Night stars, fireflies, and shooting stars!
        let mut shooting_star_passed = false;
        if self.room.night() {
            for i in 0..self.n_stars {
                let s = &mut self.stars[i];
                s.next = s.next.saturating_sub(1);
                if s.next == 0 {
                    let r = self.rng.range(0, 10);
                    (s.state, s.next) = match s.state {
                        Twinkle::Still if r < 4 => (Twinkle::Sparkle, 12),
                        Twinkle::Still => (Twinkle::Dim, 30),
                        _ => (Twinkle::Still, self.rng.range(80, 500) as u32),
                    };
                }
            }
            let toward = self.toward;
            for (i, f) in self.flies.iter_mut().enumerate() {
                let toward = toward.map(|(x, y)| (x + (i as i32 * 17) % 44 - 22, y + (i as i32 * 23) % 36 - 18));
                f.fly(&mut self.rng, FLY_AREA, 6, 0, toward);
            }
            if self.weather == Weather::Clear {
                if self.shooting_star.life > 0 {
                    self.shooting_star.x += self.shooting_star.vx;
                    self.shooting_star.y += self.shooting_star.vy;
                    self.shooting_star.life -= 1;
                } else if self.shooting_star.cooldown > 0 {
                    self.shooting_star.cooldown -= 1;
                } else {
                    let win = light::window_rect(self.theme);
                    self.shooting_star.x = (win.x0 + self.rng.range(24, win.w.max(25))) * 16;
                    self.shooting_star.y = (win.y0 + self.rng.range(4, 24)) * 16;
                    self.shooting_star.vx = -self.rng.range(16, 24);
                    self.shooting_star.vy = self.rng.range(7, 12);
                    self.shooting_star.life = 46;
                    self.shooting_star.cooldown = self.rng.range(380, 860) as u32;
                    shooting_star_passed = true;
                }
            }
        } else {
            for m in &mut self.dust {
                if self.clock.is_multiple_of(3) {
                    m.fly(&mut self.rng, DUST_AREA, 2, 1, None);
                } else {
                    m.phase += 1;
                }
            }
            // Daytime butterfly fluttering across the sunny room!
            if self.weather == Weather::Clear {
                if self.butterfly.active {
                    self.butterfly.flap = self.butterfly.flap.wrapping_add(1);
                    if self.clock.is_multiple_of(12) {
                        self.butterfly.vx = (self.butterfly.vx + self.rng.range(-2, 3)).clamp(-10, 10);
                        self.butterfly.vy = (self.butterfly.vy + self.rng.range(-2, 3)).clamp(-6, 6);
                        if self.butterfly.vx == 0 {
                            self.butterfly.vx = 5;
                        }
                    }
                    self.butterfly.x += self.butterfly.vx;
                    self.butterfly.y += self.butterfly.vy;
                    if self.butterfly.y < (CORE_Y + 92) * 16 {
                        self.butterfly.vy = self.butterfly.vy.abs();
                    } else if self.butterfly.y > (CORE_Y + 184) * 16 {
                        self.butterfly.vy = -self.butterfly.vy.abs();
                    }
                    if self.butterfly.x < 16 * 16 || self.butterfly.x > 224 * 16 {
                        self.butterfly.vx = -self.butterfly.vx;
                        self.butterfly.x = self.butterfly.x.clamp(16 * 16, 224 * 16);
                    }
                } else if self.butterfly.cooldown > 0 {
                    self.butterfly.cooldown -= 1;
                } else {
                    self.butterfly.active = true;
                    self.butterfly.x = 34 * 16;
                    self.butterfly.y = (CORE_Y + 128) * 16;
                    self.butterfly.vx = 7;
                    self.butterfly.vy = -2;
                }
            }
        }

        // Weather particles behind window glass.
        if self.weather != Weather::Clear {
            let win = light::window_rect(self.theme);
            let (x0, x1) = (win.x0 * 16, (win.x0 + win.w) * 16);
            let (y0, y1) = (win.y0 * 16, (win.y0 + win.h) * 16);
            for d in &mut self.drops {
                match self.weather {
                    Weather::Rain => {
                        d.x -= d.speed / 3;
                        d.y += d.speed;
                    }
                    Weather::Snow => {
                        let sway = if ((self.clock + d.len as u32 * 17) / 20).is_multiple_of(2) { 2 } else { -2 };
                        d.x += sway;
                        d.y += (d.speed / 5).max(4);
                    }
                    Weather::Clear => {}
                }
                if d.y > y1 {
                    d.y = y0 - self.rng.range(0, 8) * 16;
                    d.x = self.rng.range(win.x0, win.x0 + win.w + 12) * 16;
                }
                if d.x < x0 - 64 {
                    d.x = x1 + 32;
                }
            }
            if self.weather == Weather::Rain {
                for pd in &mut self.pane_drops {
                    if pd.pause > 0 {
                        pd.pause -= 1;
                    } else {
                        pd.y += pd.speed;
                        if self.rng.range(0, 32) == 0 {
                            pd.pause = self.rng.range(8, 28) as u32;
                        }
                        if pd.y > y1 - 16 {
                            pd.x = self.rng.range(win.x0 + 3, (win.x0 + win.w - 3).max(win.x0 + 4));
                            pd.y = (win.y0 + self.rng.range(2, 14)) * 16;
                            pd.speed = self.rng.range(2, 5);
                            pd.pause = self.rng.range(10, 40) as u32;
                        }
                    }
                }
            }
        } else {
            // Seasonal petals/leaves gently drifting behind the clear window
            let win = light::window_rect(self.theme);
            let boost = if self.breeze > 0 { 2 } else { 1 };
            for sp in &mut self.season_petals {
                sp.x += sp.vx * boost;
                sp.y += sp.vy + if ((self.clock + sp.hue as u32 * 19) / 18).is_multiple_of(2) { 1 } else { 0 };
                if sp.x < (win.x0 - 4) * 16 || sp.y > (win.y0 + win.h + 2) * 16 {
                    sp.x = (win.x0 + win.w + self.rng.range(0, 8)) * 16;
                    sp.y = (win.y0 + self.rng.range(0, (win.h / 2).max(4))) * 16;
                }
            }
        }

        // Interactive room particles.
        let mut i = 0;
        while i < self.particles.len() {
            let p = &mut self.particles[i];
            p.x += p.vx;
            p.y += p.vy;
            match p.kind {
                ParticleKind::Crumb | ParticleKind::WaterDrop => p.vy += 2,
                ParticleKind::Leaf => {
                    p.vx = ((self.clock as i32 + i as i32 * 13) % 40 - 20) / 5;
                    p.vy = 5;
                }
                ParticleKind::Bubble => {
                    p.vx += if (self.clock + i as u32 * 7) % 16 < 8 { 1 } else { -1 };
                    p.vx = p.vx.clamp(-6, 6);
                }
                _ => {}
            }
            p.life = p.life.saturating_sub(1);
            if p.life == 0 {
                self.particles.swap_remove(i);
            } else {
                i += 1;
            }
        }

        // Ripples & floating popups.
        self.ripples.retain_mut(|r| {
            r.age += 1;
            r.age < 18
        });
        self.popups.retain_mut(|p| {
            p.y -= 5;
            p.life = p.life.saturating_sub(1);
            p.life > 0
        });

        shooting_star_passed
    }

    pub fn spawn_ripple(&mut self, x: i32, y: i32) {
        if self.ripples.len() < 8 {
            self.ripples.push(Ripple { x, y, age: 0, gold: false });
        }
    }

    pub fn spawn_gold_ripple(&mut self, x: i32, y: i32) {
        if self.ripples.len() < 8 {
            self.ripples.push(Ripple { x, y, age: 0, gold: true });
        }
    }

    pub fn spawn_popup(&mut self, x: i32, y: i32, text: impl Into<String>, color: u32) {
        if self.popups.len() < 12 {
            self.popups.push(Popup {
                x: x.clamp(36, ROOM_W - 36),
                y: y * 16,
                text: text.into(),
                color,
                life: 56,
                max_life: 56,
            });
        }
    }

    pub fn rustle_plant(&mut self) {
        self.plant_rustle = 20;
        self.spawn(ParticleKind::Leaf, 36, CORE_Y + 148, 6);
        self.spawn(ParticleKind::Sparkle, 36, CORE_Y + 144, 4);
    }

    pub fn water_plant_fx(&mut self) {
        self.plant_rustle = 26;
        self.spawn(ParticleKind::WaterDrop, 35, CORE_Y + 136, 9);
        self.spawn(ParticleKind::Sparkle, 35, CORE_Y + 144, 7);
    }

    pub fn bounce_prop(&mut self) {
        self.prop_anim = 26;
    }

    pub fn bounce_prop_right(&mut self) {
        self.prop_right_anim = 26;
    }

    pub fn trigger_breeze(&mut self) {
        self.breeze = 70;
        let win = light::window_rect(self.theme);
        self.spawn(ParticleKind::Sparkle, win.x0 + win.w / 2, win.y0 + win.h / 2, 5);
    }

    /// Check if tap hit an active night shooting star in the window to make a wish!
    pub fn tap_shooting_star(&mut self, rx: i32, ry: i32) -> bool {
        if !self.room.night() || self.weather != Weather::Clear || self.shooting_star.life == 0 {
            return false;
        }
        let hx = self.shooting_star.x >> 4;
        let hy = self.shooting_star.y >> 4;
        let win = light::window_rect(self.theme);
        let hit_head = (rx - hx).abs() <= 24 && (ry - hy).abs() <= 24;
        let hit_win = rx >= win.x0 && rx < win.x0 + win.w && ry >= win.y0 && ry < win.y0 + win.h;
        if hit_head || hit_win {
            self.shooting_star.life = 0;
            self.spawn(ParticleKind::Sparkle, hx.clamp(win.x0, win.x0 + win.w), hy.clamp(win.y0, win.y0 + win.h), 14);
            self.spawn_gold_ripple(hx.clamp(win.x0, win.x0 + win.w), hy.clamp(win.y0, win.y0 + win.h));
            return true;
        }
        false
    }

    /// Force a shooting star right now (helpful for tests & visual preview).
    pub fn trigger_shooting_star(&mut self) {
        let win = light::window_rect(self.theme);
        self.shooting_star.x = (win.x0 + win.w * 2 / 3) * 16;
        self.shooting_star.y = (win.y0 + 12) * 16;
        self.shooting_star.vx = -18;
        self.shooting_star.vy = 8;
        self.shooting_star.life = 46;
    }

    pub fn is_lightning_flash(&self) -> bool {
        self.lightning == 14
    }

    /// Check if tap hit the daytime butterfly!
    pub fn tap_butterfly(&mut self, rx: i32, ry: i32) -> bool {
        if self.room.night() || self.weather != Weather::Clear || !self.butterfly.active {
            return false;
        }
        let bx = self.butterfly.x >> 4;
        let by = self.butterfly.y >> 4;
        if (rx - bx).abs() <= 20 && (ry - by).abs() <= 20 {
            self.spawn(ParticleKind::Sparkle, bx, by, 8);
            self.spawn(ParticleKind::Heart, bx, by - 6, 2);
            self.butterfly.vx = if rx < bx { 12 } else { -12 };
            self.butterfly.vy = -8;
            return true;
        }
        false
    }

    pub fn spawn(&mut self, kind: ParticleKind, x: i32, y: i32, count: usize) {
        for _ in 0..count {
            if self.particles.len() >= 96 {
                break;
            }
            let (vx, vy, life, color) = match kind {
                ParticleKind::Heart => (
                    self.rng.range(-6, 7),
                    self.rng.range(-14, -7),
                    self.rng.range(38, 60) as u32,
                    rgb(255, 110, 165),
                ),
                ParticleKind::Sparkle => (
                    self.rng.range(-12, 13),
                    self.rng.range(-14, -4),
                    self.rng.range(24, 44) as u32,
                    if self.rng.range(0, 2) == 0 { rgb(255, 240, 145) } else { rgb(255, 255, 235) },
                ),
                ParticleKind::Bubble => (
                    self.rng.range(-5, 6),
                    self.rng.range(-10, -5),
                    self.rng.range(45, 80) as u32,
                    rgb(185, 238, 255),
                ),
                ParticleKind::Crumb => (
                    self.rng.range(-14, 15),
                    self.rng.range(-18, -6),
                    self.rng.range(18, 30) as u32,
                    if self.rng.range(0, 2) == 0 { rgb(245, 200, 130) } else { rgb(255, 238, 196) },
                ),
                ParticleKind::Leaf => (
                    self.rng.range(-6, 7),
                    self.rng.range(3, 8),
                    self.rng.range(45, 70) as u32,
                    if self.rng.range(0, 2) == 0 { rgb(118, 198, 112) } else { rgb(84, 168, 92) },
                ),
                ParticleKind::Note => (
                    self.rng.range(-5, 6),
                    self.rng.range(-12, -7),
                    self.rng.range(40, 62) as u32,
                    rgb(255, 215, 110),
                ),
                ParticleKind::DustPuff => (
                    self.rng.range(-7, 8),
                    self.rng.range(-4, 0),
                    self.rng.range(14, 22) as u32,
                    if self.room.night() { rgb(172, 162, 186) } else { rgb(246, 232, 212) },
                ),
                ParticleKind::WaterDrop => (
                    self.rng.range(-10, 11),
                    self.rng.range(-14, -4),
                    self.rng.range(20, 34) as u32,
                    if self.rng.range(0, 2) == 0 { rgb(122, 214, 255) } else { rgb(188, 240, 255) },
                ),
            };
            self.particles.push(Particle {
                kind,
                x: (x + self.rng.range(-8, 9)) * 16,
                y: (y + self.rng.range(-6, 7)) * 16,
                vx,
                vy,
                life,
                max_life: life,
                color,
            });
        }
    }

    pub fn spawn_colored_crumbs(&mut self, x: i32, y: i32, count: usize, color: u32) {
        for _ in 0..count {
            if self.particles.len() >= 96 {
                break;
            }
            let vx = self.rng.range(-18, 19);
            let vy = self.rng.range(-22, -7);
            let life = self.rng.range(18, 32) as u32;
            self.particles.push(Particle {
                kind: ParticleKind::Crumb,
                x: (x + self.rng.range(-5, 6)) * 16,
                y: (y + self.rng.range(-4, 5)) * 16,
                vx,
                vy,
                life,
                max_life: life,
                color,
            });
        }
    }

    pub fn scatter_fireflies(&mut self, x: i32, y: i32) -> bool {
        if !self.room.night() {
            return false;
        }
        let mut hit = false;
        for f in &mut self.flies {
            let fx = f.x >> 4;
            let fy = f.y >> 4;
            let dx = fx - x;
            let dy = fy - y;
            if dx * dx + dy * dy <= 34 * 34 {
                f.flare = 45;
                f.vx = if dx == 0 { 14 } else { dx.signum() * 16 };
                f.vy = if dy == 0 { -12 } else { dy.signum() * 14 };
                hit = true;
            }
        }
        if hit {
            self.spawn(ParticleKind::Sparkle, x, y, 6);
        }
        hit
    }

    pub fn fly(&self, i: usize) -> (i32, i32) {
        let f = &self.flies[i % FLIES];
        (f.x >> 4, f.y >> 4)
    }

    pub fn gather(&mut self, p: Option<(i32, i32)>) {
        self.toward = p;
    }

    pub fn sunny_spot(&self, height: i32, floor_x: (i32, i32), floor_y: (i32, i32)) -> Option<(i32, i32)> {
        if self.clear < 128 || self.weather != Weather::Clear {
            return None;
        }
        let win = light::window_rect(self.theme);
        let (wx, wy) = (win.x0 + win.w / 2, win.y0 + win.h * 2 / 3);
        let z = (WALL_BASE - height / 2 - wy) * 256 / self.beam.ky;
        let (x, feet) = (wx + ((self.beam.kx * z) >> 8), WALL_BASE + z / 2);
        (x >= floor_x.0 && x <= floor_x.1 && feet >= floor_y.0 && feet <= floor_y.1).then_some((x, feet))
    }

    fn clear_sky(&self) -> u32 {
        if self.weather == Weather::Rain {
            return 48;
        }
        if self.weather == Weather::Snow {
            return 110;
        }
        let (x, y) = self.body;
        let covered = [(0, 0), (-4, 0), (4, 0), (0, -4), (0, 4)]
            .iter()
            .filter(|(dx, dy)| self.clouds.iter().any(|c| c.covers(x + dx, y + dy)))
            .count() as u32;
        256 - covered * CLOUD_SHADE
    }

    fn lightning_flash(&self) -> u32 {
        match self.lightning {
            12..=14 => 210,
            9..=11 => 50,
            6..=8 => 160,
            1..=5 => self.lightning * 24,
            _ => 0,
        }
    }

    #[inline(always)]
    fn room_at(&self, x: i32, y: i32) -> Room {
        match self.fade {
            Some((from, step)) if (BAYER[(y & 3) as usize][(x & 3) as usize] as u32) >= step => from,
            _ => self.room,
        }
    }

    #[inline(always)]
    pub fn light(&self, col: u32, x: i32, y: i32, _feet: i32) -> u32 {
        let room = self.room_at(x, y);
        let lamp = self.lamp_rgb();
        let mut c = match room {
            Room::Day => {
                let mut d = col;
                if self.weather == Weather::Rain {
                    d = tint(d, [224, 232, 246]);
                } else if self.warmth > 0 {
                    d = mix(d, [255, 194, 134], self.warmth / 6);
                } else if self.blue_hour > 0 {
                    d = mix(d, [168, 174, 228], self.blue_hour / 8);
                }
                d
            }
            Room::Dark => tint(col, DARK_AMBIENT),
            Room::Evening => {
                let f = self.falloff(x - LAMP.0, y - LAMP.1);
                let k = [0, 1, 2].map(|i| EVENING_AMBIENT[i] + (((lamp[i] * 215 / 255) * f) >> 8));
                tint(col, k)
            }
        };
        if room.night() {
            for f in &self.flies {
                let lv = f.level();
                let fx = f.x >> 4;
                let fy = f.y >> 4;
                let d2 = (fx - x) * (fx - x) + (fy - y) * (fy - y);
                if lv > 0 && d2 < FLY_LIGHT_R * FLY_LIGHT_R {
                    let a = ((FLY_LIGHT_R * FLY_LIGHT_R - d2) as u32 * FLY_LIGHT * lv)
                        / (FLY_LIGHT_R * FLY_LIGHT_R) as u32;
                    c = mix(c, FLY_COLOUR, a.min(185));
                }
            }
        }
        let flash = self.lightning_flash();
        if flash > 0 {
            c = mix(c, [220, 235, 255], flash / 4);
        }
        // Window light comes from behind the room, casting floor patches, shadows,
        // and subtle silhouette rim light rather than projecting onto the pet's front face.
        c
    }

    /// Draw everything behind the pet across the full `240x560` canvas.
    pub fn draw_back(&self, c: &mut Canvas, p: &SceneDrawParams<'_>) {
        match self.fade {
            None => {
                let bg = assets::room(self.theme, self.room as usize);
                c.px.copy_from_slice(bg);
            }
            Some((from, step)) => {
                let a = assets::room(self.theme, from as usize);
                let b = assets::room(self.theme, self.room as usize);
                for y in 0..c.h {
                    let bayer = &BAYER[(y & 3) as usize];
                    let start = (y * ROOM_W) as usize;
                    let row = c.row_mut(y);
                    for x in 0..ROOM_W as usize {
                        row[x] = if (bayer[x & 3] as u32) < step { b[start + x] } else { a[start + x] };
                    }
                }
            }
        }

        // Continuous 24h atmospheric sky & room grading (Golden Hour, Blue Hour, Rain, Lightning).
        let win = light::window_rect(self.theme);
        let flash = self.lightning_flash();
        if self.fade.is_none() {
            if self.room == Room::Day {
                if self.weather == Weather::Rain {
                    for y in 0..c.h {
                        let row = c.row_mut(y);
                        for x in 0..ROOM_W {
                            let px = &mut row[x as usize];
                            if light::glass(self.theme, x, y) {
                                *px = mix(*px, [118, 138, 166], 155);
                                if flash > 0 {
                                    *px = mix(*px, [238, 246, 255], flash);
                                }
                            } else {
                                *px = tint(*px, [228, 234, 248]);
                                if flash > 0 && y > CORE_Y + 145 {
                                    *px = mix(*px, [205, 224, 255], flash / 6);
                                }
                            }
                        }
                    }
                } else if self.warmth > 0 {
                    let w_room = self.warmth / 8;
                    let w_sky = (self.warmth * 3 / 4).min(196);
                    for y in 0..c.h {
                        let row = c.row_mut(y);
                        for x in 0..ROOM_W {
                            let px = &mut row[x as usize];
                            if light::glass(self.theme, x, y) {
                                // Smooth sunset horizon gradient inside glass panes
                                let grad = ((y - win.y0).clamp(0, win.h) as u32 * 255) / win.h.max(1) as u32;
                                let sky_col = mix_rgb([255, 146, 128], [255, 206, 126], grad);
                                *px = mix(*px, sky_col, w_sky);
                            } else if w_room > 0 {
                                *px = mix(*px, [255, 192, 134], w_room);
                            }
                        }
                    }
                } else if self.blue_hour > 0 {
                    let b_room = self.blue_hour / 10;
                    let b_sky = (self.blue_hour * 2 / 3).min(175);
                    for y in 0..c.h {
                        let row = c.row_mut(y);
                        for x in 0..ROOM_W {
                            let px = &mut row[x as usize];
                            if light::glass(self.theme, x, y) {
                                *px = mix(*px, [98, 112, 184], b_sky);
                            } else if b_room > 0 {
                                *px = mix(*px, [164, 174, 228], b_room);
                            }
                        }
                    }
                }
            } else if flash > 0 {
                // Night rainstorm lightning flash!
                for y in 0..c.h {
                    let row = c.row_mut(y);
                    for x in 0..ROOM_W {
                        let px = &mut row[x as usize];
                        if light::glass(self.theme, x, y) {
                            *px = mix(*px, [232, 242, 255], flash);
                        } else if y > CORE_Y + 140 {
                            *px = mix(*px, [186, 208, 255], flash / 5);
                        }
                    }
                }
            }
        }

        // Live wall clock on the right wall.
        self.draw_wall_clock(c);

        // Dynamic framed picture on the left wall (Original, Live Pet Portrait, or Starry Night).
        self.draw_framed_art(c, p.pet_idx, p.frame_art);

        // Bond + daily-watered mini-garden blooms on the potted plant.
        self.draw_plant_blooms(c, p.bond_level, p.plant_stage, p.plant_harvest_ready);

        // Unlocked shelf collectibles resting on the upper floating wooden shelf.
        self.draw_shelf_trinkets(c, p.unlocked_trinkets);

        // Tall portrait upper-wall decor (Ivy Vines, Star Bunting, Friend Polaroids, Dreamcatcher).
        if !p.aod_mode && p.wall_decor > 0 {
            self.draw_upper_wall_decor(c, p.wall_decor, p.guest_species, p.pet_idx);
        }

        let evening = |x, y| self.room_at(x, y) == Room::Evening;
        let night = |x, y| self.room_at(x, y).night();
        let lamp_rgb = self.lamp_rgb();
        // Anti-aliased steady glow when AOD runs at a slow compositor interval
        let eff_glow = if p.aod_slow { 5 } else { self.glow };

        // Lamp 5-tap soft-penumbra shadows (all casters!), breathing glow, floor bounce & fairy lights.
        if self.room == Room::Evening || matches!(self.fade, Some((Room::Evening, _))) {
            let dark = assets::room(self.theme, Room::Dark as usize);
            light::draw_lamp_shadow_many(c, p.casters, |col, x, y, k| {
                if !evening(x, y) {
                    return col;
                }
                let f = self.falloff((x - light::LAMP_X) >> 1, (y - light::LAMP_FOOT) >> 1);
                let d = shade(dark[(y * ROOM_W + x) as usize], 256 - ((f * SHADOW_DEPTH) >> 8));
                light::blend_shadow(col, d, k)
            });
            self.draw_glow(c, eff_glow);
            if !p.aod_mode {
                self.draw_fairy_lights(c);
            }
            // Warm radial floor bounce near the right lamp table & rug edge
            light::draw_point_spill(c, LAMP.0 - 12, CORE_Y + 196, 84, 34, lamp_rgb, 26 + eff_glow * 3);
        }

        // Radial nocturnal light spills on the floor: all bioluminescent pets, Crystal Orbs, Melody Orb & fireflies!
        if self.room.night() && self.fade.is_none() {
            for &(gx, gy, col, strn) in p.pet_glows {
                light::draw_point_spill(c, gx, gy, 44, 18, col, strn);
            }
            let orb_strn = if p.aod_slow {
                50
            } else {
                let ph = self.clock % 150;
                let tri = if ph < 75 { ph } else { 150 - ph };
                36 + tri * 26 / 75
            };
            if p.equipped_prop_left == 4 {
                light::draw_point_spill(c, PROP_POS.0, PROP_POS.1 - 2, 46, 20, [146, 130, 255], orb_strn);
            }
            if p.equipped_prop_right == 4 {
                light::draw_point_spill(c, PROP_RIGHT_POS.0, PROP_RIGHT_POS.1 - 2, 46, 20, [146, 130, 255], orb_strn);
            }
            for (fi, f) in self.flies.iter().enumerate() {
                let lv = if p.aod_slow {
                    ((p.aod_serial.wrapping_mul(1103515245) ^ (fi as u32 * 2654435761)) >> 24) % 5
                } else {
                    f.level()
                };
                if lv > 1 {
                    let fx = f.x >> 4;
                    let fy = f.y >> 4;
                    if fy > WALL_BASE - 8 {
                        light::draw_point_spill(c, fx, fy + 10, 20, 9, FLY_COLOUR, lv * 6);
                    }
                }
            }
        }

        // Ambient colored light spill from lit Melody Orbs during the rhythm mini-game!
        if let Some((ox, oy, ocol, ostr)) = p.orb_glow {
            light::draw_point_spill(c, ox, oy, 54, 40, ocol, ostr);
        }

        // Feathered sun/moon floor patch + bilinear Gaussian volumetric god rays.
        let sun_col = mix_rgb(SUN, SUN_GOLDEN, self.warmth);
        let sun_air_col = mix_rgb(SUN_AIR.0, GOLDEN_AIR.0, self.warmth);
        let sun_air_str = (SUN_AIR.1 * (256 - self.warmth) + GOLDEN_AIR.1 * self.warmth) >> 8;

        let sun = (SUN_MIX * self.clear) >> 8;
        let moon = MOON_BOOST.map(|k| (k * self.clear) >> 8);
        if self.weather != Weather::Rain {
            self.beam.draw_patch_many(c, self.theme, p.casters, |col, x, y, w| match self.room_at(x, y) {
                Room::Day => mix(col, sun_col, (sun * w) >> 8),
                _ => boost(col, moon.map(|k| (k * w) >> 8)),
            });
            let (sa, ma) = ((sun_air_str * self.clear) >> 8, (MOON_AIR.1 * self.clear) >> 8);
            if self.fade.is_some() {
                self.air.draw(c, sun_air_col, sa, Some(&|x, y| !night(x, y)));
                self.air.draw(c, MOON_AIR.0, ma, Some(&night));
            } else if self.room.night() {
                self.air.draw(c, MOON_AIR.0, ma, None);
            } else {
                self.air.draw(c, sun_air_col, sa, None);
            }
        }

        // Daytime glowing Sun OR nighttime stars, phased moon & shooting star behind window glass!
        if self.weather != Weather::Rain {
            if !self.room.night() && self.fade.is_none() {
                self.draw_sun(c);
            }
            if self.room.night() || self.fade.is_some() {
                self.draw_stars(c);
                let phase = light::lunar_phase_256(p.unix_now);
                light::draw_moon_phased(c, self.theme, self.body.0, self.body.1, phase, night);
                self.draw_shooting_star(c);
            }
        }

        // Clouds drifting strictly behind this room's window mullions & curtains!
        for cl in &self.clouds {
            cl.picture().draw(c, self.theme, cl.left(), cl.y, cl.flip, |px, x, y| {
                let col = if night(x, y) {
                    let mut k = mix(px, CLOUD_NIGHT.0, CLOUD_NIGHT.1);
                    if flash > 0 {
                        k = mix(k, [228, 238, 255], flash / 2);
                    }
                    k
                } else if self.weather == Weather::Rain {
                    let mut k = mix(px, CLOUD_RAIN.0, CLOUD_RAIN.1);
                    if flash > 0 {
                        k = mix(k, [242, 248, 255], flash / 2);
                    }
                    k
                } else if self.warmth > 0 {
                    mix(px, [255, 198, 166], self.warmth / 2)
                } else {
                    px
                };
                Some(col)
            });
        }

        // Rain streaks + sliding glass beads, snowflakes + corner frost, or seasonal drifting petals!
        let season = season_from_unix(p.unix_now);
        self.draw_weather(c, season);

        // Gentle wind-breeze wisps along the window curtains when breeze is active!
        if self.breeze > 0 {
            self.draw_breeze_flutter(c);
        }

        // Diegetic AOD storytelling cues (empty ceramic food bowl + online friend window glint).
        if p.aod_mode {
            self.draw_diegetic_aod_cues(c, p.low_hunger_bowl, p.friend_online_glint);
        }

        // Equipped interactive floor room props (left & right slots, visible in BOTH app and AOD!).
        self.draw_floor_prop(c, p.equipped_prop_left, PROP_POS, self.prop_anim);
        self.draw_floor_prop(c, p.equipped_prop_right, PROP_RIGHT_POS, self.prop_right_anim);

        // Golden bonus ring floating in midair during Ball Rally+!
        if let Some((rx, ry)) = p.bonus_ring {
            self.draw_bonus_ring(c, rx, ry);
        }
    }

    fn draw_diegetic_aod_cues(&self, c: &mut Canvas, low_hunger_bowl: bool, friend_online_glint: bool) {
        if low_hunger_bowl {
            // Tiny empty ceramic bowl sitting quietly beside the rug
            let bx = 76;
            let by = CORE_Y + 225;
            let night = self.room.night();
            let rim = if night { rgb(176, 166, 184) } else { rgb(246, 236, 224) };
            let body = if night { rgb(128, 114, 138) } else { rgb(214, 186, 168) };
            let inside = if night { rgb(72, 62, 84) } else { rgb(154, 128, 116) };
            let outline = rgb(52, 38, 52);
            c.fill_circle(bx, by + 2, 7, argb(85, 16, 12, 22));
            for dx in -6..=6 {
                c.put_opaque(bx + dx, by - 2, outline);
                c.put_opaque(bx + dx, by + 2, outline);
            }
            for dy in -1..=1 {
                for dx in -5..=5 {
                    c.put_opaque(bx + dx, by + dy, if dy == -1 { inside } else { body });
                }
                c.put_opaque(bx - 6, by + dy, outline);
                c.put_opaque(bx + 6, by + dy, outline);
            }
            for dx in -5..=5 {
                c.put_opaque(bx + dx, by - 1, if dx.abs() >= 4 { rim } else { inside });
            }
            c.put_opaque(bx - 2, by + 1, rim);
            c.put_opaque(bx + 2, by + 1, rim);
        }
        if friend_online_glint {
            let win = light::window_rect(self.theme);
            let gx = win.x0 + win.w - 6;
            let gy = win.y0 + win.h - 4;
            let col = rgb(104, 232, 162);
            c.put_opaque(gx, gy, rgb(232, 255, 240));
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                c.put_opaque(gx + dx, gy + dy, col);
            }
        }
    }

    fn draw_upper_wall_decor(&self, c: &mut Canvas, style: u8, guest_species: &[u8], pet_idx: usize) {
        let night = self.room.night();
        let sway = if self.breeze > 0 {
            if (self.clock / 6).is_multiple_of(2) { 1 } else { -1 }
        } else if (self.clock / 48).is_multiple_of(2) {
            0
        } else {
            1
        };
        let shade_wall = |col: u32| -> u32 {
            match self.room {
                Room::Day => col,
                Room::Evening => tint(col, [182, 174, 192]),
                Room::Dark => tint(col, [120, 126, 152]),
            }
        };

        match style {
            // 1: Lush Draped Ivy Vine Garland across the upper portrait wall
            1 => {
                let stem = shade_wall(rgb(76, 126, 72));
                let leaf_hi = shade_wall(rgb(122, 188, 102));
                let leaf_mid = shade_wall(rgb(88, 152, 82));
                let leaf_dk = shade_wall(rgb(56, 104, 58));
                let bud = shade_wall(rgb(252, 178, 206));
                let y_base = 128;
                // Curved draping main vine garland with alternating lush leaf clusters
                for x in 16..=224 {
                    let dx = (x - 120) as f32 / 104.0;
                    let sag = ((1.0 - dx * dx) * 14.0) as i32;
                    let vy = y_base + sag;
                    c.put_opaque(x, vy, stem);
                    if x % 8 == 0 {
                        let side = if (x / 8) % 2 == 0 { 1 } else { -1 };
                        c.put_opaque(x, vy + side, leaf_mid);
                        c.put_opaque(x + 1, vy + side, leaf_hi);
                        c.put_opaque(x - 1, vy + side * 2, leaf_mid);
                        c.put_opaque(x, vy + side * 2, leaf_hi);
                        c.put_opaque(x + 1, vy + side * 2, leaf_dk);
                        if x % 24 == 0 {
                            c.put_opaque(x, vy - side, bud);
                            c.put_opaque(x + 1, vy - side, bud);
                        }
                    }
                }
                // Lush trailing vine tendrils hanging gently from the left and right ends
                let strands = [(24, 34), (44, 24), (196, 24), (216, 34)];
                for (si, &(sx, len)) in strands.iter().enumerate() {
                    let dx = (sx - 120) as f32 / 104.0;
                    let y0 = y_base + ((1.0 - dx * dx) * 14.0) as i32;
                    for dy in 0..len {
                        let drift = ((dy / 9) * if si % 2 == 0 { 1 } else { -1 } + sway * (dy > 14) as i32) / 2;
                        let x = sx + drift;
                        let y = y0 + dy;
                        c.put_opaque(x, y, stem);
                        if dy % 6 == 2 {
                            let side = if (dy / 6 + si as i32) % 2 == 0 { -1 } else { 1 };
                            c.put_opaque(x + side, y, leaf_hi);
                            c.put_opaque(x + side * 2, y, leaf_mid);
                            c.put_opaque(x + side, y + 1, leaf_mid);
                            c.put_opaque(x + side * 2, y + 1, leaf_dk);
                            if dy % 12 == 8 {
                                c.put_opaque(x - side, y, bud);
                            }
                        }
                    }
                }
            }
            // 2: Cozy Starlight Pennant Bunting draped beneath the shelf
            2 => {
                let string = shade_wall(rgb(138, 102, 86));
                let flags = [
                    shade_wall(rgb(248, 152, 168)),
                    shade_wall(rgb(252, 212, 118)),
                    shade_wall(rgb(142, 204, 238)),
                    shade_wall(rgb(154, 218, 162)),
                    shade_wall(rgb(206, 164, 236)),
                ];
                let y_base = 134;
                for x in 18..=222 {
                    let dx = (x - 120) as f32 / 102.0;
                    let sag = ((1.0 - dx * dx) * 16.0) as i32;
                    c.put_opaque(x, y_base + sag, string);
                }
                for i in 0..9 {
                    let fx = 32 + i * 22;
                    let dx = (fx - 120) as f32 / 102.0;
                    let fy = y_base + ((1.0 - dx * dx) * 16.0) as i32 + 1;
                    let col = flags[i as usize % flags.len()];
                    let tip_off = if self.breeze > 0 { sway } else { 0 };
                    for row in 0..9 {
                        let hw = (8 - row) / 2;
                        let ox = if row > 5 { tip_off } else { 0 };
                        for px in -hw..=hw {
                            c.put_opaque(fx + px + ox, fy + row, col);
                        }
                    }
                    // Twinkling golden star charm on alternating flags
                    if i % 2 == 1 {
                        let sc = if night { rgb(255, 234, 134) } else { rgb(248, 192, 62) };
                        c.put_opaque(fx + tip_off, fy + 10, sc);
                        c.put_opaque(fx + tip_off - 1, fy + 11, sc);
                        c.put_opaque(fx + tip_off + 1, fy + 11, sc);
                    }
                }
            }
            // 3: Friend Polaroid Memory String (displays recent visiting species!)
            3 => {
                let string = shade_wall(rgb(146, 112, 94));
                let paper = shade_wall(rgb(252, 247, 238));
                let border = shade_wall(rgb(184, 162, 148));
                let bg = if night { rgb(74, 68, 96) } else { rgb(228, 236, 246) };
                let y_base = 136;
                for x in 20..=220 {
                    let dx = (x - 120) as f32 / 100.0;
                    let sag = ((1.0 - dx * dx) * 12.0) as i32;
                    c.put_opaque(x, y_base + sag, string);
                }
                let count = 4usize;
                for i in 0..count {
                    let px = 42 + i as i32 * 44;
                    let dx = (px + 10 - 120) as f32 / 100.0;
                    let py = y_base + ((1.0 - dx * dx) * 12.0) as i32 + 1;
                    // Wooden clothespin clip
                    c.fill_rect(px + 8, py - 2, 4, 4, shade_wall(rgb(186, 132, 86)));
                    // Polaroid frame
                    c.fill_rect(px, py, 20, 23, border);
                    c.fill_rect(px + 1, py + 1, 18, 21, paper);
                    c.fill_rect(px + 2, py + 2, 16, 14, bg);
                    // Mini portrait of a visiting friend (or pet memories if guestbook is empty)
                    let sp_idx = if i < guest_species.len() {
                        guest_species[i] as usize % CREATURES.len()
                    } else if i == 0 {
                        pet_idx % CREATURES.len()
                    } else {
                        (pet_idx + i * 5) % CREATURES.len()
                    };
                    let sp = CREATURES[sp_idx];
                    let f = &sp.frames[IDLE];
                    for sy in 0..14 {
                        let fy_src = f.y0 + (sy * f.h) / 14;
                        for sx in 0..16 {
                            let fx_src = f.x0 + (sx * f.w) / 16;
                            let col = sp.pixels[f.at + ((fy_src - f.y0) * f.w + (fx_src - f.x0)) as usize];
                            if alpha(col) > 0 {
                                let lit = if night { shade(col, 175) } else { col };
                                c.put_opaque(px + 2 + sx, py + 2 + sy, lit);
                            }
                        }
                    }
                    // Tiny pink heart stamp on real friend visits
                    if i < guest_species.len() {
                        c.put_opaque(px + 15, py + 19, rgb(246, 114, 158));
                        c.put_opaque(px + 16, py + 19, rgb(246, 114, 158));
                    }
                }
            }
            // 4: Celestial Moon Dreamcatcher centered above the window
            _ => {
                let cx = ROOM_W / 2;
                let cy = 152;
                let r = 13;
                let hoop = shade_wall(rgb(198, 154, 108));
                let web = shade_wall(rgb(236, 224, 212));
                let bead = if night { rgb(174, 224, 255) } else { rgb(124, 188, 232) };
                let moon_gold = if night { rgb(255, 232, 134) } else { rgb(244, 188, 66) };
                // Hanging cord from shelf
                for y in (SHELF_TOP_Y + 6)..(cy - r) {
                    c.put_opaque(cx, y, hoop);
                }
                // Woven hoop ring
                for deg in (0..360).step_by(6) {
                    let rad = (deg as f64).to_radians();
                    let rx = cx + (rad.cos() * r as f64).round() as i32;
                    let ry = cy + (rad.sin() * r as f64).round() as i32;
                    c.put_opaque(rx, ry, hoop);
                }
                // Inner star-web threads
                for deg in (0..360).step_by(45) {
                    let rad = (deg as f64).to_radians();
                    let rx = cx + (rad.cos() * (r - 2) as f64).round() as i32;
                    let ry = cy + (rad.sin() * (r - 2) as f64).round() as i32;
                    c.draw_line(cx, cy, rx, ry, web);
                }
                // Glowing crescent charm in the center
                c.fill_circle(cx, cy, 3, moon_gold);
                c.fill_circle(cx + 1, cy - 1, 2, if night { rgb(58, 54, 82) } else { rgb(244, 232, 218) });
                // 3 dangling feather tassels
                for &(dx, len, fcol) in &[
                    (-9, 14, shade_wall(rgb(244, 174, 198))),
                    (0, 18, shade_wall(rgb(176, 216, 248))),
                    (9, 14, shade_wall(rgb(246, 216, 146))),
                ] {
                    let x0 = cx + dx;
                    let y0 = cy + r;
                    for dy in 0..len {
                        let ox = if dy > 6 { sway } else { 0 };
                        c.put_opaque(x0 + ox, y0 + dy, web);
                        if dy == 3 {
                            c.put_opaque(x0 + ox, y0 + dy, bead);
                        } else if dy >= 7 && dy <= len - 2 {
                            c.put_opaque(x0 + ox - 1, y0 + dy, fcol);
                            c.put_opaque(x0 + ox + 1, y0 + dy, fcol);
                        }
                    }
                }
            }
        }
    }

    fn draw_breeze_flutter(&self, c: &mut Canvas) {
        let win = light::window_rect(self.theme);
        let alpha_b = ((self.breeze * 165) / 70).min(165) as u8;
        let col = if self.room.night() {
            argb(alpha_b, 196, 222, 255)
        } else {
            argb(alpha_b, 255, 252, 240)
        };
        let shift = (70 - self.breeze as i32) * 2;
        for row in 0..3 {
            let wy = win.y0 + 16 + row * 22;
            let x_start = win.x0 - 8 + ((shift + row * 19) % (win.w + 14));
            for k in 0..14 {
                let px = x_start + k;
                let py = wy + if k % 6 < 3 { 0 } else { 1 };
                if (16..ROOM_W - 16).contains(&px) {
                    c.put(px, py, col);
                }
            }
        }
    }

    fn draw_floor_prop(&self, c: &mut Canvas, prop_idx: u8, pos: (i32, i32), anim: u32) {
        let spec = &PROPS[(prop_idx as usize) % PROPS.len()];
        let Some(icon) = spec.icon else {
            return;
        };
        let (px, py) = pos;
        let bounce = if anim > 0 {
            let k = anim as i32;
            -((k * (26 - k)) / 36).min(5)
        } else {
            0
        };

        // Soft elliptical floor contact shadow
        let cw = c.w;
        let rx = icon.w / 2 - 1;
        let ry = 4;
        let full = rx * rx * ry * ry;
        for y in (py - ry).max(0)..=(py + ry).min(c.h - 1) {
            let dy = y - py;
            let row = c.row_mut(y);
            for x in (px - rx).max(0)..=(px + rx).min(cw - 1) {
                let dx = x - px;
                let d = dx * dx * ry * ry + dy * dy * rx * rx;
                if d <= full {
                    row[x as usize] = shade(row[x as usize], if d * 2 < full { 176 } else { 216 });
                }
            }
        }

        let x0 = px - icon.w / 2;
        let y0 = py - icon.h + 2 + bounce;
        let glows = spec.glows;
        icon.draw(c, x0, y0, 1, |col, x, y| {
            if glows && self.room.night() {
                mix(col, [186, 178, 255], 44)
            } else {
                self.light(col, x, y, py)
            }
        });
    }

    /// Everything floating in front of the pet: fireflies, dust, butterfly, particles, ripples, popups.
    pub fn draw_front(&self, c: &mut Canvas, show_app_fx: bool) {
        if self.fade.is_none() {
            if self.room.night() {
                for f in &self.flies {
                    let lv = f.level();
                    draw_mote(c, f.x >> 4, f.y >> 4, lv, FLY_COLOUR, if f.flare > 0 { 3 } else { 2 });
                }
            } else if self.weather == Weather::Clear {
                for m in &self.dust {
                    let (x, y) = (m.x >> 4, m.y >> 4);
                    if self.beam.lit(self.theme, x, WALL_BASE + m.z / 2 - y, m.z) {
                        draw_mote(c, x, y, m.level(), DUST_COLOUR, 1);
                    }
                }
                if self.butterfly.active {
                    let bx = (self.butterfly.x >> 4) - 9;
                    let by = (self.butterfly.y >> 4) - 8 + if (self.butterfly.flap / 6).is_multiple_of(2) { -1 } else { 1 };
                    let flip = self.butterfly.vx < 0;
                    sprite::MG_BUTTERFLY.draw_flipped(c, bx, by, 1, flip, |col, _, _| col);
                }
            }
        }

        // Particles
        for p in &self.particles {
            let (px, py) = (p.x >> 4, p.y >> 4);
            let fade = ((p.life * 255) / p.max_life.max(1)).min(255) as u8;
            match p.kind {
                ParticleKind::Heart => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    for (dx, dy) in [
                        (-1, -1), (1, -1), (-2, 0), (-1, 0), (0, 0), (1, 0), (2, 0), (-1, 1), (0, 1), (1, 1), (0, 2),
                    ] {
                        c.put(px + dx, py + dy, col);
                    }
                }
                ParticleKind::Sparkle => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    let dim = (p.color & 0x00FF_FFFF) | (((fade / 2) as u32) << 24);
                    c.put(px, py, col);
                    for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                        c.put(px + dx, py + dy, col);
                    }
                    for (dx, dy) in [(-2, 0), (2, 0), (0, -2), (0, 2)] {
                        c.put(px + dx, py + dy, dim);
                    }
                }
                ParticleKind::Bubble => {
                    let edge = argb(fade, 195, 240, 255);
                    let fill = argb(fade / 4, 210, 248, 255);
                    c.fill_circle(px, py, 3, fill);
                    for (dx, dy) in [
                        (-3, -1), (-3, 0), (-3, 1), (3, -1), (3, 0), (3, 1), (-1, -3), (0, -3), (1, -3), (-1, 3),
                        (0, 3), (1, 3), (-2, -2), (2, -2), (-2, 2), (2, 2),
                    ] {
                        c.put(px + dx, py + dy, edge);
                    }
                    c.put(px - 1, py - 1, argb(fade, 255, 255, 255));
                }
                ParticleKind::Crumb => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    c.put(px, py, col);
                    c.put(px + 1, py, col);
                }
                ParticleKind::Leaf => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    c.put(px, py, col);
                    c.put(px + 1, py, col);
                    c.put(px, py + 1, col);
                }
                ParticleKind::Note => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    for (dx, dy) in [(0, 1), (1, 1), (1, 0), (1, -1), (1, -2), (2, -2)] {
                        c.put(px + dx, py + dy, col);
                    }
                }
                ParticleKind::DustPuff => {
                    let a = (fade / 2).min(130);
                    let col = (p.color & 0x00FF_FFFF) | ((a as u32) << 24);
                    let r = if p.life * 2 > p.max_life { 1 } else { 2 };
                    c.fill_circle(px, py, r, col);
                }
                ParticleKind::WaterDrop => {
                    let col = (p.color & 0x00FF_FFFF) | ((fade as u32) << 24);
                    c.put(px, py - 1, col);
                    c.put(px, py, col);
                    c.put(px - 1, py + 1, col);
                    c.put(px, py + 1, argb(fade, 235, 250, 255));
                }
            }
        }

        if show_app_fx {
            // Tactile expanding tap & golden bonus ripples
            for rip in &self.ripples {
                let r = if rip.gold { 6 + (rip.age as i32) * 4 / 3 } else { 3 + (rip.age as i32) * 2 / 3 };
                let a = ((18 - rip.age) * if rip.gold { 230 } else { 180 } / 18) as u8;
                let col = if rip.gold { argb(a, 255, 218, 76) } else { argb(a, 255, 248, 224) };
                let y_scale = if rip.gold { 1.0 } else { 0.55 };
                for deg in (0..360).step_by(18) {
                    let rad = (deg as f64).to_radians();
                    let px = rip.x + (rad.cos() * r as f64).round() as i32;
                    let py = rip.y + (rad.sin() * (r as f64 * y_scale)).round() as i32;
                    c.put(px, py, col);
                }
            }

            // Floating stat/score text popups
            for pop in &self.popups {
                let py = pop.y >> 4;
                let a = ((pop.life * 255) / pop.max_life.max(1)).min(255) as u8;
                let col = (pop.color & 0x00FF_FFFF) | ((a as u32) << 24);
                let sh = argb(a / 2, 32, 22, 38);
                font::draw_centered(c, pop.x, py, &pop.text, col, Some(sh));
            }
        }
    }

    fn draw_sun(&self, c: &mut Canvas) {
        let (cx, cy) = self.body;
        let halo = 17;
        let core = 6;
        let warm = mix_rgb([255, 246, 184], [255, 192, 118], self.warmth);
        for y in (cy - halo).max(0)..=(cy + halo).min(c.h - 1) {
            for x in (cx - halo).max(0)..=(cx + halo).min(c.w - 1) {
                if !light::glass(self.theme, x, y) {
                    continue;
                }
                let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                if d2 <= core * core {
                    c.put_opaque(x, y, rgb(255, 252, 226));
                } else if d2 < halo * halo {
                    let a = ((halo * halo - d2) * 150 / (halo * halo)) as u32;
                    c.mix_at(x, y, warm, a);
                }
            }
        }
    }

    fn draw_shooting_star(&self, c: &mut Canvas) {
        if self.shooting_star.life == 0 {
            return;
        }
        let hx = self.shooting_star.x >> 4;
        let hy = self.shooting_star.y >> 4;
        // Bright shimmering star head so it is easy to spot & tap to wish!
        for &(dx, dy, a) in &[(0, 0, 255u32), (-1, 0, 195), (1, 0, 195), (0, -1, 195), (0, 1, 195)] {
            if light::glass(self.theme, hx + dx, hy + dy) {
                c.mix_at(hx + dx, hy + dy, [255, 252, 224], a);
            }
        }
        for k in 1..12 {
            let px = hx - (self.shooting_star.vx * k) / 36;
            let py = hy - (self.shooting_star.vy * k) / 36;
            if light::glass(self.theme, px, py) {
                let a = (235 - k * 19).max(18) as u32;
                c.mix_at(px, py, [255, 244, 178], a);
            }
        }
    }

    fn draw_framed_art(&self, c: &mut Canvas, pet_idx: usize, frame_art: u8) {
        if frame_art == 0 {
            return;
        }
        let (fx, fy, fw, fh) = frame_rect(self.theme);
        let night = self.room.night();
        let bg = match frame_art {
            1 => {
                if night { rgb(146, 138, 162) } else { rgb(250, 242, 232) }
            }
            _ => {
                if night { rgb(32, 42, 82) } else { rgb(48, 62, 118) }
            }
        };
        for py in fy..fy + fh {
            let row = c.row_mut(py);
            for px in fx..fx + fw {
                row[px as usize] = bg;
            }
        }
        if frame_art == 1 {
            let sp = CREATURES[pet_idx % CREATURES.len()];
            let f = &sp.frames[IDLE];
            for py in 0..fh {
                let sy = f.y0 + (py * f.h) / fh;
                for px in 0..fw {
                    let sx = f.x0 + (px * f.w) / fw;
                    let col = sp.pixels[f.at + ((sy - f.y0) * f.w + (sx - f.x0)) as usize];
                    if alpha(col) > 0 {
                        let lit = if night { shade(col, 168) } else { col };
                        c.put_opaque(fx + px, fy + py, lit);
                    }
                }
            }
        } else {
            for (dx, dy) in [(3, 3), (7, 5), (12, 3), (14, 7), (5, 9)] {
                c.put_opaque(fx + dx, fy + dy, rgb(255, 246, 188));
            }
            c.fill_circle(fx + 12, fy + 5, 2, rgb(255, 236, 140));
            for px in 0..fw {
                let hill = 12 + ((px - 8).abs() / 3);
                for py in hill..fh {
                    c.put_opaque(fx + px, fy + py, rgb(42, 74, 82));
                }
            }
        }
    }

    fn draw_plant_blooms(&self, c: &mut Canvas, bond_level: u32, plant_stage: u8, harvest_ready: bool) {
        let wobble = if self.plant_rustle > 0 && (self.plant_rustle / 3).is_multiple_of(2) { 1 } else { 0 };
        let night = self.room.night();
        let spots = [(29, CORE_Y + 146), (42, CORE_Y + 144), (35, CORE_Y + 138), (24, CORE_Y + 153)];
        let count = (bond_level.saturating_sub(1) as usize + plant_stage as usize).min(spots.len());
        if count > 0 {
            let petal = if bond_level >= 5 || plant_stage >= 3 {
                if night { rgb(188, 152, 72) } else { rgb(255, 214, 96) }
            } else if night {
                rgb(176, 108, 146)
            } else {
                rgb(255, 142, 184)
            };
            let center = if night { rgb(210, 198, 128) } else { rgb(255, 246, 154) };
            for &(bx, by) in &spots[..count] {
                let x = bx + wobble;
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                    c.put_opaque(x + dx, by + dy, petal);
                }
                c.put_opaque(x, by, center);
            }
        }
        // Ripe sparkling berry sitting on the plant when daily watering reaches harvest!
        if harvest_ready {
            let bx = 36 + wobble;
            let by = CORE_Y + 141;
            let berry = if night { rgb(212, 92, 118) } else { rgb(246, 78, 106) };
            c.fill_circle(bx, by, 2, berry);
            if (self.clock / 18).is_multiple_of(2) {
                c.put_opaque(bx - 1, by - 1, rgb(255, 248, 224));
            }
        }
    }

    fn draw_bonus_ring(&self, c: &mut Canvas, rx: i32, ry: i32) {
        let pulse = ((self.clock / 6) % 4) as i32;
        let r = 13 + if pulse == 1 || pulse == 2 { 1 } else { 0 };
        let outer = rgb(255, 206, 62);
        let inner = rgb(255, 248, 178);
        for deg in (0..360).step_by(12) {
            let rad = (deg as f64).to_radians();
            let px = rx + (rad.cos() * r as f64).round() as i32;
            let py = ry + (rad.sin() * r as f64).round() as i32;
            c.put(px, py, outer);
            let px2 = rx + (rad.cos() * (r - 1) as f64).round() as i32;
            let py2 = ry + (rad.sin() * (r - 1) as f64).round() as i32;
            c.put(px2, py2, inner);
        }
        sprite::UI_SPARKLE.draw(c, rx - 10, ry - 10, 1, |col, _, _| col);
    }

    fn draw_wall_clock(&self, c: &mut Canvas) {
        let (cx, cy) = clock_center(self.theme);
        let face = match self.room {
            Room::Day => rgb(252, 244, 236),
            Room::Evening => rgb(196, 184, 198),
            Room::Dark => rgb(164, 156, 174),
        };
        let hand_col = match self.room {
            Room::Day => rgb(110, 68, 74),
            _ => rgb(72, 48, 66),
        };
        let tick_col = match self.room {
            Room::Day => rgb(206, 168, 162),
            _ => rgb(140, 120, 138),
        };
        c.fill_circle(cx, cy, 8, face);
        for (dx, dy) in [(0, -7), (7, 0), (0, 7), (-7, 0)] {
            c.put_opaque(cx + dx, cy + dy, tick_col);
        }

        let mins = (self.local_secs / 60) % 60;
        let hours = (self.local_secs / 3600) % 12;
        let min_angle = (mins as f64) * std::f64::consts::TAU / 60.0;
        let hour_angle = ((hours as f64) + (mins as f64) / 60.0) * std::f64::consts::TAU / 12.0;

        let mx = cx + (min_angle.sin() * 6.2).round() as i32;
        let my = cy - (min_angle.cos() * 6.2).round() as i32;
        let hx = cx + (hour_angle.sin() * 4.2).round() as i32;
        let hy = cy - (hour_angle.cos() * 4.2).round() as i32;

        c.draw_line(cx, cy, mx, my, hand_col);
        c.draw_line(cx, cy, hx, hy, hand_col);
        c.put_opaque(cx, cy, rgb(190, 96, 110));
    }

    fn draw_shelf_trinkets(&self, c: &mut Canvas, unlocked: u8) {
        for (i, trinket) in TRINKETS.iter().enumerate() {
            if (unlocked & (1 << i)) == 0 {
                continue;
            }
            let x = SHELF_X0 + 1 + (i as i32) * 14;
            let y = SHELF_TOP_Y - trinket.icon.h;
            let room = self.room;
            trinket.icon.draw(c, x, y, 1, |col, _, _| match room {
                Room::Day => col,
                Room::Evening => {
                    if matches!(i, 2..=4) { tint(col, [235, 224, 210]) } else { tint(col, [168, 162, 180]) }
                }
                Room::Dark => {
                    if matches!(i, 2 | 4) { tint(col, [215, 210, 195]) } else { tint(col, [112, 118, 144]) }
                }
            });
        }
    }

    fn draw_glow(&self, c: &mut Canvas, glow_level: u32) {
        let ya = (LAMP.1 - GLOW_R).max(0);
        let yb = (LAMP.1 + GLOW_R).min(c.h - 1);
        let fading = self.fade.is_some();
        let cw = c.w;
        let lamp_rgb = self.lamp_rgb();
        for y in ya..=yb {
            let dy = 2 * (y - LAMP.1);
            let half = (((2 * GLOW_R) * (2 * GLOW_R) - dy * dy).max(0) as f64).sqrt() as i32 / 2;
            let xa = (LAMP.0 - half).max(0);
            let xb = (LAMP.0 + half).min(cw - 1);
            let row = c.row_mut(y);
            for x in xa..=xb {
                let f = self.falloff(2 * (x - LAMP.0), dy);
                if f > 0 && (!fading || self.room_at(x, y) == Room::Evening) {
                    let p = &mut row[x as usize];
                    *p = mix(*p, lamp_rgb, (f * GLOW_MAX * glow_level / 7) >> 8);
                }
            }
        }
    }

    fn draw_fairy_lights(&self, c: &mut Canvas) {
        let fairy_col = if self.theme == 4 {
            [188, 240, 255]
        } else {
            self.lamp_rgb()
        };
        for (i, &(bx, by)) in FAIRY_BULBS.iter().enumerate() {
            let phase = (self.clock + i as u32 * 29) % 180;
            let tri = if phase < 90 { phase } else { 180 - phase };
            let boost_a = 18 + tri * 28 / 90;
            let r = 8;
            for y in (by - r).max(0)..=(by + r).min(c.h - 1) {
                let dy = y - by;
                for x in (bx - r).max(0)..=(bx + r).min(c.w - 1) {
                    let dx = x - bx;
                    let d2 = dx * dx + dy * dy;
                    if d2 < r * r {
                        let a = ((r * r - d2) as u32 * boost_a) / (r * r) as u32;
                        c.mix_at(x, y, fairy_col, a);
                    }
                }
            }
        }
    }

    fn draw_stars(&self, c: &mut Canvas) {
        for s in &self.stars[..self.n_stars] {
            if !self.room_at(s.x, s.y).night() {
                continue;
            }
            match s.state {
                Twinkle::Still => {}
                Twinkle::Dim => {
                    if s.x >= 2 && s.x < c.w && s.y >= 0 && s.y < c.h {
                        let sky = c.row(s.y)[(s.x - 2) as usize];
                        c.row_mut(s.y)[s.x as usize] = sky;
                    }
                }
                Twinkle::Sparkle => {
                    for (dx, dy, a) in [(0, 0, 240), (-1, 0, 140), (1, 0, 140), (0, -1, 140), (0, 1, 140)] {
                        let (x, y) = (s.x + dx, s.y + dy);
                        if light::glass(self.theme, x, y) {
                            c.mix_at(x, y, [255, 255, 224], a);
                        }
                    }
                }
            }
        }
    }

    fn draw_weather(&self, c: &mut Canvas, season: Season) {
        let win = light::window_rect(self.theme);
        match self.weather {
            Weather::Rain => {
                let col = if self.room.night() { argb(150, 165, 195, 235) } else { argb(175, 215, 235, 255) };
                let splash = if self.room.night() { argb(145, 190, 218, 255) } else { argb(190, 238, 248, 255) };
                let sill_y = win.y0 + win.h - 2;
                for d in &self.drops {
                    let x0 = d.x >> 4;
                    let y0 = d.y >> 4;
                    for k in 0..d.len {
                        let x = x0 - k / 3;
                        let y = y0 + k;
                        if light::glass(self.theme, x, y) {
                            c.put(x, y, col);
                        }
                    }
                    // Tiny animated sill splash pixel when a drop hits the bottom of the pane
                    if y0 + d.len >= sill_y && light::glass(self.theme, x0, sill_y) {
                        c.put(x0 - 1, sill_y - 1, splash);
                        c.put(x0 + 1, sill_y - 1, splash);
                    }
                }
                // Slow shiny raindrop beads sliding down the windowpane glass!
                let bead_hi = if self.room.night() { argb(205, 210, 232, 255) } else { argb(225, 246, 252, 255) };
                let bead_trail = if self.room.night() { argb(72, 168, 196, 238) } else { argb(92, 214, 236, 255) };
                for pd in &self.pane_drops {
                    let py = pd.y >> 4;
                    if light::glass(self.theme, pd.x, py) {
                        c.put(pd.x, py, bead_hi);
                        if light::glass(self.theme, pd.x, py + 1) {
                            c.put(pd.x, py + 1, col);
                        }
                        for t in 1..=4 {
                            if light::glass(self.theme, pd.x, py - t) {
                                c.put(pd.x, py - t, bead_trail);
                            }
                        }
                    }
                }
            }
            Weather::Snow => {
                let col = if self.room.night() { argb(195, 200, 220, 250) } else { argb(235, 248, 252, 255) };
                let drift = if self.room.night() { argb(180, 182, 198, 236) } else { argb(235, 246, 252, 255) };
                for d in &self.drops {
                    let x = d.x >> 4;
                    let y = d.y >> 4;
                    if light::glass(self.theme, x, y) {
                        c.put(x, y, col);
                        if d.len > 6 && light::glass(self.theme, x + 1, y) {
                            c.put(x + 1, y, col);
                        }
                    }
                }
                // Soft snowdrift pixels nestled along the bottom of this room's glass panes!
                let sill_y = win.y0 + win.h - 1;
                for x in win.x0..win.x0 + win.w {
                    if light::glass(self.theme, x, sill_y) {
                        c.put(x, sill_y, drift);
                        let h = ((x * 13 + 7) % 3 == 0) as i32 + ((x * 5 + 1) % 4 == 0) as i32;
                        for dy in 1..=h {
                            if light::glass(self.theme, x, sill_y - dy) {
                                c.put(x, sill_y - dy, drift);
                            }
                        }
                    }
                }
                // Crystalline corner frost creeping onto the edges of the windowpanes!
                let frost = if self.room.night() { argb(92, 196, 220, 255) } else { argb(122, 236, 248, 255) };
                for y in win.y0..win.y0 + win.h {
                    let dy_edge = (y - win.y0).min(win.y0 + win.h - 1 - y);
                    if dy_edge > 9 {
                        continue;
                    }
                    for x in win.x0..win.x0 + win.w {
                        let dx_edge = (x - win.x0).min(win.x0 + win.w - 1 - x);
                        if dx_edge + dy_edge < 9 && ((x * 7 + y * 11) % 3 != 0) && light::glass(self.theme, x, y) {
                            c.put(x, y, frost);
                        }
                    }
                }
            }
            Weather::Clear => {
                // Calendar-aware seasonal atmosphere outside the window!
                if !self.room.night() {
                    match season {
                        Season::Spring => {
                            for sp in &self.season_petals {
                                let x = sp.x >> 4;
                                let y = sp.y >> 4;
                                if light::glass(self.theme, x, y) {
                                    let pcol = match sp.hue {
                                        0 => argb(210, 255, 192, 214),
                                        1 => argb(200, 255, 220, 232),
                                        _ => argb(205, 248, 168, 196),
                                    };
                                    c.put(x, y, pcol);
                                    if light::glass(self.theme, x + 1, y) {
                                        c.put(x + 1, y, pcol);
                                    }
                                }
                            }
                        }
                        Season::Autumn => {
                            for sp in &self.season_petals {
                                let x = sp.x >> 4;
                                let y = sp.y >> 4;
                                if light::glass(self.theme, x, y) {
                                    let lcol = match sp.hue {
                                        0 => argb(215, 236, 128, 56),
                                        1 => argb(210, 248, 184, 62),
                                        _ => argb(210, 208, 76, 62),
                                    };
                                    c.put(x, y, lcol);
                                    if light::glass(self.theme, x, y + 1) {
                                        c.put(x, y + 1, lcol);
                                    }
                                }
                            }
                        }
                        Season::Winter => {
                            // Subtle frosty window corner glints in winter even on clear days
                            let frost = argb(76, 224, 244, 255);
                            for y in win.y0..win.y0 + 7 {
                                for x in win.x0..win.x0 + win.w {
                                    let dx = (x - win.x0).min(win.x0 + win.w - 1 - x);
                                    let dy = y - win.y0;
                                    if dx + dy < 6 && ((x + y) % 2 == 0) && light::glass(self.theme, x, y) {
                                        c.put(x, y, frost);
                                    }
                                }
                            }
                        }
                        Season::Summer => {}
                    }
                }
            }
        }
    }
}

fn golden_warmth(local_secs: u32) -> u32 {
    let m = (local_secs / 60) as i32;
    let dawn_dist = (m - (7 * 60 + 15)).abs();
    let dusk_dist = (m - (18 * 60 + 15)).abs();
    let best = dawn_dist.min(dusk_dist);
    if best >= 60 { 0 } else { ((60 - best) as u32 * 256) / 60 }
}

fn twilight_blue_hour(local_secs: u32) -> u32 {
    let m = (local_secs / 60) as i32;
    let predawn = (m - (6 * 60)).abs();
    let dusk = (m - (19 * 60 + 30)).abs();
    let best = predawn.min(dusk);
    if best >= 40 { 0 } else { ((40 - best) as u32 * 256) / 40 }
}

fn mix_rgb(a: [u32; 3], b: [u32; 3], t: u32) -> [u32; 3] {
    let inv = 256 - t.min(256);
    [0, 1, 2].map(|i| (a[i] * inv + b[i] * t.min(256)) >> 8)
}

fn draw_mote(c: &mut Canvas, mx: i32, my: i32, level: u32, colour: [u32; 3], size: i32) {
    if level == 0 {
        return;
    }
    let ring = size;
    for y in (my - 1 - ring).max(0)..=(my + size + ring).min(c.h - 1) {
        let dy = if y < my { my - y } else { (y - my - size + 1).max(0) };
        for x in (mx - 1 - ring).max(0)..=(mx + size + ring).min(c.w - 1) {
            let dx = if x < mx { mx - x } else { (x - mx - size + 1).max(0) };
            let a = match dx.max(dy) + dx.min(dy) / 2 {
                0 => (60 * level).min(240),
                1 => (26 * level).min(180),
                2 => (10 * level).min(90),
                _ => 0,
            };
            if a > 0 {
                c.mix_at(x, y, colour, a);
            }
        }
    }
}

pub fn prop_hit(x: i32, y: i32, equipped_prop: u8) -> bool {
    if equipped_prop == 0 {
        return false;
    }
    let (px, py) = PROP_POS;
    (x - px).abs() <= 16 && y >= py - 28 && y <= py + 6
}

pub fn prop_hit_right(x: i32, y: i32, equipped_prop_right: u8) -> bool {
    if equipped_prop_right == 0 {
        return false;
    }
    let (px, py) = PROP_RIGHT_POS;
    (x - px).abs() <= 16 && y >= py - 28 && y <= py + 6
}

pub fn shelf_hit(x: i32, y: i32, unlocked: u8) -> Option<usize> {
    if !(SHELF_TOP_Y - 18..=SHELF_TOP_Y + 4).contains(&y) {
        return None;
    }
    for i in 0..TRINKETS.len() {
        if (unlocked & (1 << i)) == 0 {
            continue;
        }
        let tx = SHELF_X0 + 1 + (i as i32) * 14;
        if x >= tx - 1 && x < tx + 16 {
            return Some(i);
        }
    }
    None
}

pub fn icon_night(night: bool) -> impl Fn(u32, i32, i32) -> u32 {
    move |col, _, _| if night { crate::color::night(col) } else { col }
}

/// Draw a soft translucent moonlit dream bubble while the pet is sleeping.
/// `dream_kind`: 0=favorite treat, 1=starry sky, 2=heart, 3=ball.
/// `tail_right`: true when the bubble sits to the left of the pet so its trail points down-right toward the pet.
pub fn draw_dream_bubble(c: &mut Canvas, x: i32, y: i32, dream_kind: u8, fav_treat: usize, tail_right: bool) {
    let bw = 28;
    let bh = 24;
    let fill = argb(155, 86, 84, 128);
    let border = argb(190, 178, 174, 224);
    c.fill_round_rect(x, y, bw, bh, 9, fill, Some(border));
    let (d1x, d2x) = if tail_right {
        (x + bw - 4, x + bw)
    } else {
        (x + 3, x - 1)
    };
    c.fill_circle(d1x, y + bh + 3, 2, fill);
    c.fill_circle(d2x, y + bh + 7, 1, border);
    let soft = |col: u32, _, _| mix(col, [212, 218, 255], 76);
    match dream_kind % 4 {
        0 => {
            let t = &sprite::TREATS[fav_treat % sprite::TREATS.len()];
            let ix = x + (bw - t.icon.w) / 2;
            let iy = y + (bh - t.icon.h) / 2;
            t.icon.draw(c, ix, iy, 1, soft);
        }
        1 => sprite::UI_SPARKLE.draw(c, x + (bw - 20) / 2, y + (bh - 20) / 2, 1, soft),
        2 => sprite::EMOTE_HEART.draw(c, x + (bw - 12) / 2, y + (bh - 12) / 2, 1, soft),
        _ => sprite::BALL.draw(c, x + (bw - 12) / 2, y + (bh - 12) / 2, 1, soft),
    }
}

/// Draw the thought bubble on AOD & app: 0=food, 1=ball/play, 2=tea/sick.
pub fn draw_thought_bubble(c: &mut Canvas, x: i32, y: i32, night: bool, kind: u8) {
    let bw = 32;
    let bh = 30;
    let fill = if night { rgb(170, 168, 178) } else { rgb(252, 249, 242) };
    let border = rgb(52, 36, 52);
    c.fill_round_rect(x, y, bw, bh, 7, fill, Some(border));
    c.fill_circle(x + 2, y + bh + 3, 3, border);
    c.fill_circle(x + 2, y + bh + 3, 2, fill);
    c.fill_circle(x - 3, y + bh + 9, 2, border);
    c.fill_circle(x - 3, y + bh + 9, 1, fill);

    let light = icon_night(night);
    match kind {
        0 => sprite::FOOD.draw(c, x + (bw - 24) / 2, y + (bh - 24) / 2, 2, light),
        1 => sprite::BALL.draw(c, x + (bw - 24) / 2, y + (bh - 24) / 2, 2, light),
        _ => sprite::UI_TEA.draw(c, x + (bw - 20) / 2, y + (bh - 20) / 2, 1, light),
    }
}

/// Draw one of the 6 handcrafted 12x12 pixel-art toys at `(x, y)` with integer `scale`.
/// Indices: 0=Rubber Ducky, 1=Yarn Ball, 2=Wooden Train, 3=Wind-Up Robot, 4=Plush Teddy, 5=Star Scope.
pub fn draw_toy_icon(
    c: &mut Canvas,
    toy_idx: usize,
    x: i32,
    y: i32,
    scale: i32,
    light: impl Fn(u32, i32, i32) -> u32,
) {
    let rows: [&[u8; 12]; 12] = match toy_idx % 6 {
        // 0: Rubber Ducky
        0 => [
            b"....oooo....",
            b"...ohhyyo...",
            b"..ohyeyybo..",
            b"..oyycyybbo.",
            b"..ooyyysoo..",
            b".oo.oyyyoo..",
            b"oyoooyhyyoo.",
            b"oyyoyhyyhyo.",
            b"oyyyyyssyyo.",
            b".oyyssssyo..",
            b"..ossssso...",
            b"...ooooo....",
        ],
        // 1: Yarn Ball
        1 => [
            b"...oooooo...",
            b"..ohhppdpo..",
            b".ohhpddppdo.",
            b".ohpdpphppo.",
            b"ohpddphppddo",
            b"opdppddppdso",
            b"opppddppdsso",
            b"odpppdppdsso",
            b".odppddpsso.",
            b"..osssssso..",
            b"...oooooopo.",
            b"........o.oo",
        ],
        // 2: Wooden Train
        2 => [
            b"..ooooo.....",
            b".obbbbbo.oo.",
            b"..orrcroogo.",
            b"..orccroogo.",
            b"..orrrroooo.",
            b"..olrrlrrbo.",
            b"..orrrrrrbo.",
            b".orrrrrrrboo",
            b".oogogogogoo",
            b"..owooowooo.",
            b"..owooowoo..",
            b"...oo..oo...",
        ],
        // 3: Wind-Up Robot
        3 => [
            b".....oo.....",
            b".....eo.....",
            b"...oooooo...",
            b"..ohttttdo..",
            b"..oteeteeo..",
            b"..otddddto..",
            b".o.oooooo.o.",
            b"ogootrttoodo",
            b"o.ootttto.oo",
            b"...otddto...",
            b"...oo..oo...",
            b"..ooo..ooo..",
        ],
        // 4: Plush Teddy
        4 => [
            b"..oo....oo..",
            b".ohbo..obho.",
            b".obooooooob.",
            b"..ohbbbbdo..",
            b"..obebcebo..",
            b"..obbccebo..",
            b".oooorrrooo.",
            b"ohbobccbobdo",
            b"obbooccboobo",
            b"..obbbbbdo..",
            b"..ocboobco..",
            b"...oo..oo...",
        ],
        // 5: Star Scope
        _ => [
            b"........oo..",
            b".......ollo.",
            b".....ooghlo.",
            b"....ohnhglo.",
            b"...ohnhhgo..",
            b"..ognnhno...",
            b".ogoonno....",
            b".oo..ogo....",
            b"....owwwo...",
            b"...ow.w.wo..",
            b"..ow..w..wo.",
            b"..o...o...o.",
        ],
    };

    let idx = toy_idx % 6;
    for (ry, row) in rows.iter().enumerate() {
        for (rx, &ch) in row.iter().enumerate() {
            let col = match (idx, ch) {
                (_, b'.') => continue,
                // 0: Rubber Ducky
                (0, b'o') => rgb(64, 42, 46),
                (0, b'y') => rgb(252, 214, 62),
                (0, b'h') => rgb(255, 244, 156),
                (0, b's') => rgb(230, 166, 36),
                (0, b'b') => rgb(246, 126, 44),
                (0, b'e') => rgb(36, 26, 38),
                (0, b'c') => rgb(248, 134, 152),
                // 1: Yarn Ball
                (1, b'o') => rgb(72, 34, 54),
                (1, b'p') => rgb(240, 108, 148),
                (1, b'h') => rgb(255, 180, 202),
                (1, b'd') => rgb(188, 66, 108),
                (1, b's') => rgb(142, 46, 82),
                // 2: Wooden Train
                (2, b'o') => rgb(56, 36, 42),
                (2, b'r') => rgb(228, 76, 72),
                (2, b'l') => rgb(252, 138, 124),
                (2, b'b') => rgb(76, 138, 214),
                (2, b'c') => rgb(184, 232, 252),
                (2, b'g') => rgb(246, 198, 72),
                (2, b'w') => rgb(98, 64, 52),
                // 3: Wind-Up Robot
                (3, b'o') => rgb(44, 46, 62),
                (3, b't') => rgb(112, 206, 194),
                (3, b'h') => rgb(186, 244, 234),
                (3, b'd') => rgb(66, 146, 148),
                (3, b'e') => rgb(255, 224, 92),
                (3, b'r') => rgb(242, 96, 114),
                (3, b'g') => rgb(240, 186, 68),
                // 4: Plush Teddy
                (4, b'o') => rgb(68, 42, 36),
                (4, b'b') => rgb(196, 134, 84),
                (4, b'h') => rgb(228, 174, 120),
                (4, b'd') => rgb(148, 92, 54),
                (4, b'c') => rgb(248, 228, 198),
                (4, b'e') => rgb(48, 30, 32),
                (4, b'r') => rgb(242, 108, 146),
                // 5: Star Scope
                (_, b'o') => rgb(44, 40, 62),
                (_, b'n') => rgb(78, 98, 168),
                (_, b'h') => rgb(132, 156, 224),
                (_, b'g') => rgb(242, 192, 74),
                (_, b'l') => rgb(186, 236, 255),
                (_, b'w') => rgb(154, 96, 62),
                _ => continue,
            };
            let px0 = x + rx as i32 * scale;
            let py0 = y + ry as i32 * scale;
            for sy in 0..scale {
                for sx in 0..scale {
                    let px = px0 + sx;
                    let py = py0 + sy;
                    if px >= 0 && px < c.w && py >= 0 && py < c.h {
                        c.put_opaque(px, py, light(col, px, py));
                    }
                }
            }
        }
    }
}

/// Draw an active toy resting on the floor (in both the full app and the 240x240 AOD),
/// complete with floor contact shadow, scene lighting, gentle bounce, and toy-specific animations.
pub fn draw_floor_toy(c: &mut Canvas, scene: &Scene, toy_idx: usize, cx: i32, floor_y: i32, clock: u32, bounce: u32) {
    let idx = toy_idx % 6;
    let tap_hop = if bounce > 0 {
        let k = bounce as i32;
        -((k * (22 - k)) / 24).min(6)
    } else {
        0
    };
    let idle_bob = match idx {
        0 | 4 => if (clock / 22).is_multiple_of(2) { 0 } else { -1 },
        2 | 3 => if (clock / 14).is_multiple_of(2) { 0 } else { -1 },
        _ => 0,
    };
    let wiggle_x = match idx {
        1 => match (clock / 16) % 4 {
            1 => 1,
            3 => -1,
            _ => 0,
        },
        _ => 0,
    };
    let dy = tap_hop + idle_bob;

    // Soft elliptical floor contact shadow
    let rx = 11 - (tap_hop.abs() / 2);
    let ry = 4;
    let full = rx * rx * ry * ry;
    if full > 0 {
        for y in (floor_y - ry).max(0)..=(floor_y + ry).min(c.h - 1) {
            let sdy = y - floor_y;
            for x in (cx - rx).max(0)..=(cx + rx).min(c.w - 1) {
                let sdx = x - cx;
                let d = sdx * sdx * ry * ry + sdy * sdy * rx * rx;
                if d < full {
                    let a = ((full - d) * 86 / full) as u32;
                    c.mix_at(x, y, [16, 12, 22], a);
                }
            }
        }
    }

    let x0 = cx - 12 + wiggle_x;
    let y0 = floor_y - 24 + dy;
    draw_toy_icon(c, idx, x0, y0, 2, |col, px, py| scene.light(col, px, py, floor_y));

    // Subtle animated charm details per toy!
    match idx {
        // Wooden Train: tiny rising steam puffs from the golden funnel
        2 => {
            let ph = (clock / 8) % 16;
            let sy = y0 - 2 - (ph as i32 / 2);
            let sx = x0 + 19 + if ph % 4 < 2 { 0 } else { 1 };
            let a = (150u32.saturating_sub(ph * 9)).min(150);
            c.fill_circle(sx, sy, 2, argb(a as u8, 246, 250, 255));
            let ph2 = (ph + 8) % 16;
            let sy2 = y0 - 2 - (ph2 as i32 / 2);
            let sx2 = x0 + 18 - if ph2 % 4 < 2 { 0 } else { 1 };
            let a2 = (140u32.saturating_sub(ph2 * 8)).min(140);
            c.fill_circle(sx2, sy2, 1, argb(a2 as u8, 246, 250, 255));
        }
        // Wind-Up Robot: blinking warm antenna spark
        3 if (clock / 14).is_multiple_of(2) => {
            let ax = x0 + 10;
            let ay = y0 + 2;
            c.mix_at(ax, ay - 2, [255, 242, 148], 185);
            c.mix_at(ax - 2, ay, [255, 226, 110], 145);
            c.mix_at(ax + 3, ay, [255, 226, 110], 145);
        }
        // Star Scope: twinkling celestial glint off the objective lens
        5 => {
            let ph = (clock / 12) % 4;
            if ph < 2 {
                let gx = x0 + 19;
                let gy = y0 + 3;
                let col = if ph == 0 { [255, 248, 196] } else { [196, 238, 255] };
                c.mix_at(gx, gy, col, 220);
                c.mix_at(gx - 1, gy, col, 130);
                c.mix_at(gx + 1, gy, col, 130);
                c.mix_at(gx, gy - 1, col, 130);
                c.mix_at(gx, gy + 1, col, 130);
            }
        }
        _ => {}
    }
}

#[allow(dead_code)]
fn _keep_over(a: u32, b: u32) -> u32 {
    over(a, b)
}
