//! The creature in the room: walking, blinking, posing, squash-and-stretch hops,
//! dancing, eating, sleeping, petting blush/wiggle, shadow casting, per-pixel
//! directional rim lighting, nocturnal bioluminescence, and wearable hats.

use crate::color::{Canvas, Rect, alpha, mix, rgb, shade};
use crate::fx::{self, FxContext, FxLayer};
use crate::light::Caster;
use crate::scene::{LAMP, Room, Scene, Weather};
use crate::sprite::{BLINK, CREATURES, EAT, HAPPY, IDLE, SLEEP, Sprite, WALK};

pub const SCALE: i32 = 2;

const STEP_FRAMES: u32 = 10;
const BLINK_FRAMES: u32 = 8;
const CHEW_FRAMES: u32 = 14;
const BREATH_FRAMES: u32 = 70;
const ZZZ_FRAMES: u32 = 20;
const ZZZ_STEPS: u32 = 6;
const CROUCH: i32 = 3;
const STRETCH: i32 = -2;
const SETTLE: [i32; 6] = [3, 3, 2, 2, 1, 1];
const DANCE_BEAT: u32 = 30;

pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng(seed | 1)
    }

    pub fn range(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        lo + (x % (hi - lo) as u32) as i32
    }
}

enum Mode {
    Stand { left: Option<u32>, blink_in: u32, blinking: u32 },
    Pose { left: Option<u32> },
    Walk { from: (i32, i32), to: (i32, i32), steps: i32, i: i32, every: u32 },
    Hop { count: u32, height: i32, period: u32, t: u32 },
    Dance { left: u32 },
    Eat { left: u32 },
    Sleep { left: Option<u32> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    pub cx: i32,
    pub feet: i32,
    pub lift: i32,
    pub frame: usize,
    pub flip: bool,
    pub squash: i32,
    pub shadow: (i32, i32),
}

pub struct Pet {
    pub sprite: &'static Sprite,
    cx: i32,
    feet: i32,
    flip: bool,
    lift: i32,
    frame: usize,
    mood: usize,
    mode: Mode,
    clock: u32,
    squash: i32,
    settle: usize,
    /// Brief warm blush & happy squish timer when being petted/brushed.
    petted: u32,
    /// Springy vertical follow-through offset (1/4 px) for hats during hops/dances.
    hat_lag: i32,
    prev_lift: i32,
    /// `0..=100` motion/pet impulse that excites dynamic creature FX (e.g. shaking Snowglobe!).
    shake_energy: u32,
    /// Flag set for one frame when landing a hop or stepping fast (for floor dust puffs).
    pub step_puff: bool,
}

impl Pet {
    pub fn new(sprite: &'static Sprite, cx: i32, feet: i32) -> Self {
        Pet {
            sprite,
            cx,
            feet,
            flip: false,
            lift: 0,
            frame: IDLE,
            mood: IDLE,
            mode: Mode::Stand { left: None, blink_in: 40, blinking: 0 },
            clock: 0,
            squash: 0,
            settle: SETTLE.len(),
            petted: 0,
            hat_lag: 0,
            prev_lift: 0,
            shake_energy: 0,
            step_puff: false,
        }
    }

    pub fn cx(&self) -> i32 {
        self.cx
    }

    pub fn feet(&self) -> i32 {
        self.feet
    }

    pub fn asleep(&self) -> bool {
        matches!(self.mode, Mode::Sleep { .. })
    }

    pub fn walking(&self) -> bool {
        matches!(self.mode, Mode::Walk { .. })
    }

    pub fn hopping(&self) -> bool {
        matches!(self.mode, Mode::Hop { .. })
    }

    pub fn eating(&self) -> bool {
        matches!(self.mode, Mode::Eat { .. })
    }

    pub fn is_petted(&self) -> bool {
        self.petted > 0
    }

    pub fn shown(&self) -> Shown {
        let base = self.sprite.frames[IDLE].w * SCALE * 7 / 16;
        let rx = base * (40 - self.lift.min(30)) / 40;
        let frame = if self.petted > 0 && !self.asleep() {
            if (self.clock / 12).is_multiple_of(2) { HAPPY } else { BLINK }
        } else {
            self.frame
        };
        let pet_squash = if self.petted > 0 {
            if (self.clock / 6).is_multiple_of(2) { 2 } else { 1 }
        } else {
            0
        };
        // Gentle cozy breathing micro-squash while standing or sitting
        let breath_squash = match self.mode {
            Mode::Stand { .. } | Mode::Pose { .. } => {
                let p = self.clock % 140;
                if (55..85).contains(&p) { 1 } else { 0 }
            }
            Mode::Sleep { .. } if (self.clock / BREATH_FRAMES) % 2 == 1 => 1,
            _ => 0,
        };
        Shown {
            cx: self.cx,
            feet: self.feet,
            lift: self.lift,
            frame,
            flip: self.flip,
            squash: (self.squash + pet_squash + breath_squash).clamp(-4, 5),
            shadow: (self.cx, rx),
        }
    }

    pub fn sprite_rect(&self, v: Shown) -> Rect {
        let s = self.sprite;
        let f = &s.frames[v.frame];
        let x0 = if v.flip { s.canvas - f.x0 - f.w } else { f.x0 };
        let (sx, sy) = (SCALE * (16 + v.squash), SCALE * (16 - v.squash));
        let (half, base, bottom) = (s.canvas / 2, s.feet + 1, v.feet - v.lift);
        let xa = v.cx + ((x0 - half) * sx).div_euclid(16) - 1;
        let xb = v.cx + ((x0 + f.w - half) * sx + 15).div_euclid(16);
        let ya = bottom + ((f.y0 - base) * sy).div_euclid(16) - 1;
        let yb = bottom + ((f.y0 + f.h - base) * sy + 15).div_euclid(16);
        Rect::from_edges(xa, ya, xb, yb).unwrap_or(Rect::new(self.cx - 24, self.feet - 64, 48, 64))
    }

    /// Generous touch hit-box around the creature so petting feels effortless.
    pub fn hit_rect(&self) -> Rect {
        let r = self.sprite_rect(self.shown());
        Rect::new(r.x0 - 10, r.y0 - 8, r.w + 20, r.h + 14)
    }

    pub fn set_mood(&mut self, mood: usize) {
        if let Mode::Stand { blinking, .. } = &mut self.mode {
            *blinking = 0;
            self.frame = mood;
        }
        self.mood = mood;
    }

    pub fn stroke(&mut self) {
        self.petted = 24;
        self.shake_energy = (self.shake_energy + 55).min(100);
    }

    pub fn stand(&mut self, frames: Option<u32>) {
        self.mode = Mode::Stand { left: frames, blink_in: 30, blinking: 0 };
        self.frame = self.mood;
        self.flip = false;
        self.lift = 0;
    }

    pub fn pose(&mut self, frame: usize, frames: Option<u32>, flip: bool) {
        self.mode = Mode::Pose { left: frames };
        self.frame = frame;
        self.flip = flip;
        self.lift = 0;
    }

    /// True when the active sprite's unflipped art faces left (Noodle's iconic
    /// left-headed coiled silhouette), so directional moves flip when heading right.
    #[inline]
    pub fn faces_left(&self) -> bool {
        core::ptr::eq(self.sprite, crate::sprite::CREATURES[26])
    }

    #[inline]
    pub fn flip_for_target(&self, target_x: i32) -> bool {
        if self.faces_left() { target_x > self.cx } else { target_x < self.cx }
    }

    pub fn walk_to(&mut self, x: i32, feet: i32, fast: bool) {
        let steps = (x - self.cx).abs().max((feet - self.feet).abs());
        if x != self.cx {
            self.flip = self.flip_for_target(x);
        }
        self.mode = Mode::Walk {
            from: (self.cx, self.feet),
            to: (x, feet),
            steps,
            i: 0,
            every: if fast { 1 } else { 2 },
        };
        self.frame = WALK[0];
        self.lift = 0;
        self.clock = 0;
    }

    pub fn hop(&mut self, count: u32, height: i32, period: u32) {
        self.hop_facing(count, height, period, false);
    }

    pub fn hop_facing(&mut self, count: u32, height: i32, period: u32, flip: bool) {
        self.mode = Mode::Hop { count, height, period, t: 0 };
        self.frame = HAPPY;
        self.flip = flip;
        self.shake_energy = 100;
    }

    pub fn face_toward(&mut self, target_x: i32) {
        if target_x != self.cx {
            self.flip = self.flip_for_target(target_x);
        }
    }

    pub fn dance(&mut self, frames: u32) {
        self.mode = Mode::Dance { left: frames };
        self.clock = 0;
    }

    pub fn eat(&mut self, frames: u32) {
        self.mode = Mode::Eat { left: frames };
        self.frame = EAT[0];
        self.flip = false;
        self.lift = 0;
        self.clock = 0;
    }

    pub fn sleep(&mut self, frames: Option<u32>) {
        self.mode = Mode::Sleep { left: frames };
        self.frame = SLEEP[0];
        self.flip = false;
        self.lift = 0;
        self.squash = 0;
        self.clock = 0;
    }

    pub fn wake(&mut self) {
        self.stand(Some(60));
    }

    pub fn place(&mut self, x: i32, feet: i32) {
        self.cx = x;
        self.feet = feet;
    }

    pub fn zzz(&self, size: i32) -> Option<(i32, i32)> {
        if !self.asleep() {
            return None;
        }
        let r = self.sprite_rect(self.shown());
        let rise = (self.clock / ZZZ_FRAMES % ZZZ_STEPS) as i32 * 2;
        let x = if self.cx > 150 { self.cx - 6 - size } else { self.cx + 6 };
        Some((x, r.y0 - size - rise))
    }

    pub fn head(&self) -> i32 {
        self.sprite_rect(self.shown()).y0
    }

    /// Optional nocturnal bioluminescence spill `(x, y, rgb, strength)` cast onto
    /// the floor beneath glowing species.
    pub fn glow_spill(&self, species_idx: usize, aod_slow: bool) -> Option<(i32, i32, [u32; 3], u32)> {
        let happy_boost = self.petted > 0 || self.frame == HAPPY || self.lift > 0;
        fx::species_glow_spill(species_idx, self.cx, self.feet, self.clock, self.asleep(), happy_boost, aod_slow)
    }

    pub fn update(&mut self, rng: &mut Rng) -> bool {
        self.clock = self.clock.wrapping_add(1);
        self.petted = self.petted.saturating_sub(1);
        self.step_puff = false;
        let prev_lift = self.lift;
        let mut done = false;
        let mut squash = 0;
        match &mut self.mode {
            Mode::Stand { left, blink_in, blinking } => {
                if *blinking > 0 {
                    *blinking -= 1;
                    if *blinking == 0 {
                        self.frame = self.mood;
                        *blink_in = rng.range(60, 200) as u32;
                    }
                } else if *blink_in > 0 {
                    *blink_in -= 1;
                    if *blink_in == 0 && self.mood == IDLE {
                        self.frame = BLINK;
                        *blinking = BLINK_FRAMES;
                    } else if *blink_in == 0 {
                        *blink_in = rng.range(60, 200) as u32;
                    }
                }
                if let Some(l) = left {
                    *l = l.saturating_sub(1);
                    done = *l == 0 && *blinking == 0;
                }
            }
            Mode::Pose { left } => {
                if let Some(l) = left {
                    *l = l.saturating_sub(1);
                    done = *l == 0;
                }
            }
            Mode::Walk { from, to, steps, i, every } => {
                if *steps == 0 {
                    done = true;
                } else {
                    if self.clock.is_multiple_of(*every) && *i < *steps {
                        *i += 1;
                        self.cx = from.0 + (to.0 - from.0) * *i / *steps;
                        self.feet = from.1 + (to.1 - from.1) * *i / *steps;
                    }
                    let pace = (STEP_FRAMES / *every).max(1);
                    self.frame = WALK[(self.clock / pace % 2) as usize];
                    if *every == 1 && self.clock.is_multiple_of(12) {
                        self.step_puff = true;
                    }
                    done = *i >= *steps;
                }
            }
            Mode::Hop { count, height, period, t } => {
                *t += 1;
                let p = *period as i32;
                let k = (*t % *period) as i32;
                self.lift = 4 * *height * k * (p - k) / (p * p);
                squash = if k < 3 {
                    CROUCH
                } else if k < 8 {
                    STRETCH
                } else {
                    0
                };
                if *t == *count * *period {
                    self.lift = 0;
                    squash = 0;
                    self.settle = 0;
                    done = true;
                }
            }
            Mode::Dance { left } => {
                *left = left.saturating_sub(1);
                let beat = self.clock / DANCE_BEAT;
                let k = (self.clock % DANCE_BEAT) as i32;
                let p = DANCE_BEAT as i32;
                self.frame = WALK[(beat % 2) as usize];
                self.flip = beat % 2 == 1;
                self.lift = 4 * 5 * k * (p - k) / (p * p);
                squash = if k < 3 { CROUCH } else { 0 };
                if *left == 0 {
                    self.settle = 0;
                    done = true;
                }
            }
            Mode::Eat { left } => {
                *left = left.saturating_sub(1);
                self.frame = EAT[(self.clock / CHEW_FRAMES % 2) as usize];
                done = *left == 0;
            }
            Mode::Sleep { left } => {
                self.frame = SLEEP[(self.clock / BREATH_FRAMES % 2) as usize];
                if let Some(l) = left {
                    *l = l.saturating_sub(1);
                    done = *l == 0;
                }
            }
        }
        if self.settle < SETTLE.len() && squash == 0 {
            squash = SETTLE[self.settle];
            self.settle += 1;
        }
        self.squash = squash;
        // Landing dust puff when returning to floor from a jump (also shakes snowglobes!)
        if prev_lift > 3 && self.lift <= 1 {
            self.step_puff = true;
            self.shake_energy = (self.shake_energy + 75).min(100);
        }
        if matches!(self.mode, Mode::Dance { .. }) {
            self.shake_energy = self.shake_energy.max(65);
        } else {
            self.shake_energy = self.shake_energy.saturating_sub(2);
        }
        // Springy follow-through for wearable hats when jumping or dancing!
        let lift_vel = self.lift - self.prev_lift;
        self.prev_lift = self.lift;
        let target_lag = (-lift_vel * 2).clamp(-10, 10);
        self.hat_lag = (self.hat_lag * 3 + target_lag) / 4;
        if done {
            self.stand(None);
        }
        done
    }

    pub fn silhouette(&self) -> Silhouette {
        silhouette_for(self.sprite, self.shown())
    }

    pub fn draw(&self, c: &mut Canvas, scene: &Scene, species_idx: usize, hat_idx: u8, aod_slow: bool) {
        draw_creature(
            c,
            scene,
            self.sprite,
            self.shown(),
            species_idx,
            hat_idx,
            self.petted > 0,
            self.asleep(),
            self.clock,
            self.hat_lag,
            self.shake_energy,
            aod_slow,
        );
    }
}

fn sprite_rect_for(s: &'static Sprite, v: Shown) -> Rect {
    let f = &s.frames[v.frame % s.frames.len()];
    let x0 = if v.flip { s.canvas - f.x0 - f.w } else { f.x0 };
    let (sx, sy) = (SCALE * (16 + v.squash), SCALE * (16 - v.squash));
    let (half, base, bottom) = (s.canvas / 2, s.feet + 1, v.feet - v.lift);
    let xa = v.cx + ((x0 - half) * sx).div_euclid(16) - 1;
    let xb = v.cx + ((x0 + f.w - half) * sx + 15).div_euclid(16);
    let ya = bottom + ((f.y0 - base) * sy).div_euclid(16) - 1;
    let yb = bottom + ((f.y0 + f.h - base) * sy + 15).div_euclid(16);
    Rect::from_edges(xa, ya, xb, yb).unwrap_or(Rect::new(v.cx - 24, v.feet - 64, 48, 64))
}

fn silhouette_for(s: &'static Sprite, v: Shown) -> Silhouette {
    let f = &s.frames[v.frame % s.frames.len()];
    Silhouette {
        px: s.pixels,
        canvas: s.canvas,
        frame: (f.x0, f.y0, f.w, f.h, f.at),
        cx: v.cx,
        half: s.canvas / 2,
        base: s.feet + 1,
        bottom: v.feet - v.lift,
        step_x: (16 << 16) / (SCALE * (16 + v.squash)),
        step_y: (16 << 16) / (SCALE * (16 - v.squash)),
        flip: v.flip,
        rect: sprite_rect_for(s, v),
        feet: v.feet,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_creature(
    c: &mut Canvas,
    scene: &Scene,
    sprite: &'static Sprite,
    v: Shown,
    species_idx: usize,
    hat_idx: u8,
    petted: bool,
    asleep: bool,
    clock: u32,
    hat_lag: i32,
    shake_energy: u32,
    aod_slow: bool,
) {
    draw_shadow(c, v);
    let sil = silhouette_for(sprite, v);
    let r = sil.rect;
    let xa = r.x0.max(0);
    let xb = (r.x0 + r.w).min(c.w);
    let ya = r.y0.max(0);
    let yb = (r.y0 + r.h).min(c.h);

    let hats = &crate::sprite::HATS;
    let spec = &hats[(hat_idx as usize) % hats.len()];
    let fx_ctx = FxContext {
        species_idx,
        sprite_rect: r,
        cx: v.cx,
        feet: v.feet,
        lift: v.lift,
        frame: v.frame,
        flip: v.flip,
        asleep,
        happy_boost: petted || v.frame == HAPPY || v.lift > 0,
        shake_energy,
        clock,
        night: scene.room.night(),
        rain: scene.weather == Weather::Rain,
        aod_slow,
        wearing_hat: spec.icon.is_some(),
    };
    // Back FX layer (behind sprite: e.g. Astrolabe rear brass rings, Nixie warm bulb aura)
    fx::draw_layer(c, &fx_ctx, FxLayer::Back);

    let lamp_rgb = scene.lamp_rgb();
    let sun_rim_rgb = scene.sun_rim_rgb();
    let beam_dir_x = if scene.beam_kx() >= 0 { -2 } else { 2 };
    let lamp_step_x = if LAMP.0 >= v.cx { 2 } else { -2 };
    let lamp_step_y = if LAMP.1 <= v.feet - 20 { -2 } else { 2 };
    let is_biolum = matches!(species_idx, 2 | 3 | 6 | 8 | 11 | 15 | 16 | 17 | 18 | 19 | 21 | 22 | 23 | 24 | 27 | 28);
    let biolum_col = match species_idx {
        2 => [120, 236, 255],
        3 => [255, 204, 118],
        8 => [156, 230, 255],
        11 => [255, 224, 136],
        15 => [255, 218, 178],
        16 => [255, 226, 138],
        17 => [174, 244, 212],
        18 => [216, 176, 255],
        19 => [168, 228, 255],
        21 => [124, 246, 168],
        22 => [255, 226, 136],
        23 => [162, 232, 255],
        24 => [255, 146, 58],
        27 => [156, 236, 188],
        28 => [96, 226, 255],
        _ => [200, 188, 255],
    };

    for y in ya..yb {
        let row = c.row_mut(y);
        for x in xa..xb {
            if let Some(col) = sil.pixel(x, y) {
                let mut lit = scene.light(col, x, y, v.feet);

                // Nocturnal self-luminance for glowing species
                if is_biolum && scene.room.night() {
                    let [cr, cg, cb] = crate::color::unpack(col);
                    if species_idx == 28 {
                        // Kuro: keep obsidian fur sleek & dark while icy-cyan soul flames,
                        // eyes, and silver crescent blaze vividly in dark rooms!
                        if cb > 145 || (cr > 180 && cg > 180) {
                            lit = mix(lit, [cr, cg, cb], 195);
                        } else {
                            lit = mix(lit, [cr, cg, cb], 18);
                        }
                    } else {
                        let lift_amt = match species_idx {
                            3 => 84,
                            16 => 64,
                            27 => 26,
                            8 | 15 | 18 | 19 => 42,
                            11 | 17 => 48,
                            _ => 52,
                        };
                        lit = mix(lit, biolum_col, lift_amt / 2);
                        // Also preserve a portion of the un-darkened base color
                        lit = mix(lit, [cr, cg, cb], lift_amt);
                    }
                }

                // Directional silhouette rim lighting!
                match scene.room {
                    Room::Evening
                        if sil.pixel(x + lamp_step_x, y).is_none()
                            || sil.pixel(x + lamp_step_x, y + lamp_step_y).is_none() =>
                    {
                        let f = scene.lamp_falloff(x, y);
                        let a = (28 + ((f * 86) >> 8)).min(118);
                        lit = mix(lit, lamp_rgb, a);
                    }
                    Room::Day
                        if scene.weather != Weather::Rain
                            && (sil.pixel(x + beam_dir_x, y - 2).is_none() || sil.pixel(x, y - 2).is_none()) =>
                    {
                        let a = (38 + (scene.warmth() / 6)).min(84);
                        lit = mix(lit, sun_rim_rgb, a);
                    }
                    Room::Dark
                        if scene.weather != Weather::Rain
                            && (sil.pixel(x + beam_dir_x, y - 2).is_none() || sil.pixel(x, y - 2).is_none()) =>
                    {
                        lit = mix(lit, [168, 192, 255], 54);
                    }
                    _ => {}
                }

                if petted {
                    lit = mix(lit, [255, 185, 205], 28);
                }
                row[x as usize] = lit;
            }
        }
    }
    // Cute pixel cheek blush when petted
    if petted && !asleep {
        let bx = if species_idx == 26 {
            v.cx + if v.flip { 20 } else { -20 }
        } else {
            v.cx
        };
        let by = v.feet - v.lift - 28;
        let _ = rgb(255, 140, 175);
        c.mix_at(bx - 10, by, [255, 130, 170], 120);
        c.mix_at(bx - 9, by, [255, 130, 170], 120);
        c.mix_at(bx + 9, by, [255, 130, 170], 120);
        c.mix_at(bx + 10, by, [255, 130, 170], 120);
    }

    // Front FX layer (over sprite, before wearable hats: spinning front rings, dome snow, Nixie filament, flora, steam)
    fx::draw_layer(c, &fx_ctx, FxLayer::Front);

    // Wearable hat! Follows head position, squash, jump lift, and room lighting!
    // While asleep: the Sleepy Nightcap (index 6) hugs the actual curled head,
    // while other hats rest neatly on the floor beside the sleeping pet.
    if let Some(icon) = spec.icon {
        let glows = spec.glows;
        if asleep && hat_idx != 6 {
            let side = if v.cx > 120 { -30 } else { 30 };
            let hx = (v.cx + side - icon.w / 2).clamp(16, c.w - icon.w - 16);
            let floor_y = (v.feet + 2).min(c.h - 8);
            let hy = floor_y - icon.h;
            // Tiny contact shadow under resting hat
            let scx = hx + icon.w / 2;
            let rx = (icon.w / 2 - 2).max(4);
            let cw = c.w;
            for sy in (floor_y - 2).max(0)..=(floor_y + 1).min(c.h - 1) {
                let row = c.row_mut(sy);
                for sx in (scx - rx).max(0)..=(scx + rx).min(cw - 1) {
                    row[sx as usize] = shade(row[sx as usize], 195);
                }
            }
            icon.draw_flipped(c, hx, hy, 1, v.flip, |col, x, y| {
                if glows && scene.room.night() {
                    col
                } else {
                    scene.light(col, x, y, floor_y)
                }
            });
        } else {
            let sp_dy = crate::sprite::SPECIES[species_idx % crate::sprite::SPECIES.len()].hat_dy;
            // Subtle floating hover for floating hats (Star Halo has dy < 0)
            let float_bob = if spec.dy < 0 {
                let p = (clock / 12) % 4;
                match p {
                    1 => -1,
                    2 => -2,
                    3 => -1,
                    _ => 0,
                }
            } else {
                0
            };
            let (anchor_x, anchor_y) = if asleep {
                if species_idx == 26 {
                    let hx = v.cx + if v.flip { 24 } else { -24 };
                    (hx, v.feet - 20)
                } else {
                    let (cx_top, y_top) = top_head_anchor(&sil, v.cx, r.y0);
                    (cx_top, y_top + 2)
                }
            } else if species_idx == 26 {
                top_head_anchor(&sil, v.cx, r.y0)
            } else {
                (v.cx, r.y0)
            };
            let lag_px = (hat_lag / 3).clamp(-3, 2);
            let hx = anchor_x - icon.w / 2;
            let hy = anchor_y - icon.h + sp_dy + spec.dy + float_bob + lag_px;
            icon.draw_flipped(c, hx, hy, 1, v.flip, |col, x, y| {
                if glows && scene.room.night() {
                    col
                } else {
                    scene.light(col, x, y, v.feet)
                }
            });
        }
    }
}

/// Find the horizontal centroid and top y of the upper crown of a silhouette
/// so sleeping hats hug curled-up heads instead of floating off-center.
fn top_head_anchor(sil: &Silhouette, fallback_cx: i32, fallback_y0: i32) -> (i32, i32) {
    let r = sil.rect;
    let mut sum_x = 0i64;
    let mut count = 0i64;
    let mut top_y = None;
    let scan_end = (r.y0 + 12).min(r.y0 + r.h);
    for y in r.y0..scan_end {
        for x in r.x0..(r.x0 + r.w) {
            if sil.pixel(x, y).is_some() {
                if top_y.is_none() {
                    top_y = Some(y);
                }
                if let Some(ty) = top_y
                    && y <= ty + 6
                {
                    sum_x += x as i64;
                    count += 1;
                }
            }
        }
    }
    if count > 0 {
        ((sum_x / count) as i32, top_y.unwrap_or(fallback_y0))
    } else {
        (fallback_cx, fallback_y0)
    }
}

/// Remote friend's pet visiting our room during a live playdate.
/// Smoothly interpolates 15 Hz network poses to 60 FPS and renders with the
/// exact same lighting, shadows, bioluminescence, blush, and wearable hat engine.
pub struct VisitorPet {
    pub name: String,
    pub species: usize,
    pub hat: u8,
    pub bond_level: u16,
    cx_x16: i32,
    feet_x16: i32,
    lift_x16: i32,
    target_cx: i32,
    target_feet: i32,
    target_lift: i32,
    frame: usize,
    flip: bool,
    squash: i32,
    asleep: bool,
    remote_petted: bool,
    local_petted: u32,
    local_hop: u32,
    pub emote: Option<(u8, u32)>,
    clock: u32,
    hat_lag: i32,
    prev_lift: i32,
}

impl VisitorPet {
    pub fn new(name: String, species: usize, hat: u8, bond_level: u16, cx: i32, feet: i32) -> Self {
        let species = species % crate::sprite::CREATURES.len();
        VisitorPet {
            name,
            species,
            hat,
            bond_level,
            cx_x16: cx * 16,
            feet_x16: feet * 16,
            lift_x16: 0,
            target_cx: cx,
            target_feet: feet,
            target_lift: 0,
            frame: HAPPY,
            flip: cx > 120,
            squash: 0,
            asleep: false,
            remote_petted: false,
            local_petted: 0,
            local_hop: 24,
            emote: Some((0, 90)),
            clock: 0,
            hat_lag: 0,
            prev_lift: 0,
        }
    }

    pub fn sprite(&self) -> &'static Sprite {
        crate::sprite::CREATURES[self.species % crate::sprite::CREATURES.len()]
    }

    pub fn apply_sync(&mut self, sync: &crate::net::PetSync) {
        self.species = (sync.species as usize) % crate::sprite::CREATURES.len();
        self.hat = sync.hat;
        let tx = (sync.cx as i32).clamp(32, 208);
        let ty = (sync.feet as i32).clamp(crate::assets::CORE_Y + 170, crate::assets::CORE_Y + 275);
        let tl = (sync.lift as i32).clamp(0, 64);
        if ((tx * 16) - self.cx_x16).abs() > 80 * 16 {
            self.cx_x16 = tx * 16;
            self.feet_x16 = ty * 16;
        }
        self.target_cx = tx;
        self.target_feet = ty;
        self.target_lift = tl;
        let sprite = self.sprite();
        self.frame = (sync.frame as usize) % sprite.frames.len();
        self.flip = sync.flip;
        self.squash = (sync.squash as i32).clamp(-4, 5);
        self.asleep = sync.asleep;
        self.remote_petted = sync.petted;
        if sync.emote > 0 {
            self.emote = Some((sync.emote - 1, 70));
        }
    }

    pub fn stroke(&mut self) {
        self.local_petted = 36;
        if self.local_hop == 0 && !self.asleep {
            self.local_hop = 20;
        }
    }

    pub fn cheer(&mut self, emote: u8) {
        self.local_hop = 24;
        self.emote = Some((emote, 90));
    }

    pub fn tick(&mut self) {
        self.clock = self.clock.wrapping_add(1);
        let dx = self.target_cx * 16 - self.cx_x16;
        let dy = self.target_feet * 16 - self.feet_x16;
        let dl = self.target_lift * 16 - self.lift_x16;
        self.cx_x16 += dx / 4 + dx.signum() * i32::from(dx.abs() > 0 && dx.abs() < 4);
        self.feet_x16 += dy / 4 + dy.signum() * i32::from(dy.abs() > 0 && dy.abs() < 4);
        self.lift_x16 += dl / 3 + dl.signum() * i32::from(dl.abs() > 0 && dl.abs() < 3);

        if self.local_petted > 0 {
            self.local_petted -= 1;
        }
        if self.local_hop > 0 {
            self.local_hop -= 1;
        }
        if let Some((_, left)) = &mut self.emote {
            if *left > 1 {
                *left -= 1;
            } else {
                self.emote = None;
            }
        }
        let cur_lift = self.lift();
        let d_lift = cur_lift - self.prev_lift;
        self.hat_lag = ((self.hat_lag * 3) / 4 + d_lift * 2).clamp(-10, 8);
        self.prev_lift = cur_lift;
    }

    pub fn cx(&self) -> i32 {
        self.cx_x16 / 16
    }

    pub fn feet(&self) -> i32 {
        self.feet_x16 / 16
    }

    fn lift(&self) -> i32 {
        let base = self.lift_x16 / 16;
        let bonus = if self.local_hop > 0 {
            let t = 24 - self.local_hop.min(24);
            let half = 12i32;
            let k = (t as i32) - half;
            ((half * half - k * k) * 10 / (half * half)).max(0)
        } else {
            0
        };
        base + bonus
    }

    pub fn head(&self) -> i32 {
        let s = self.sprite();
        let f = &s.frames[IDLE];
        self.feet() - self.lift() - (s.feet + 1 - f.y0) * SCALE
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    pub fn shown(&self) -> Shown {
        let s = self.sprite();
        let lift = self.lift();
        let base = s.frames[IDLE].w * SCALE * 7 / 16;
        let rx = base * (40 - lift.min(30)) / 40;
        let petted = self.remote_petted || self.local_petted > 0;
        let frame = if petted && !self.asleep {
            if (self.clock / 12).is_multiple_of(2) { HAPPY } else { BLINK }
        } else {
            self.frame
        };
        let pet_squash = if petted {
            if (self.clock / 6).is_multiple_of(2) { 2 } else { 1 }
        } else {
            0
        };
        Shown {
            cx: self.cx(),
            feet: self.feet(),
            lift,
            frame,
            flip: self.flip,
            squash: (self.squash + pet_squash).clamp(-4, 5),
            shadow: (self.cx(), rx),
        }
    }

    pub fn hit_rect(&self) -> Rect {
        let r = sprite_rect_for(self.sprite(), self.shown());
        Rect::new(r.x0 - 10, r.y0 - 8, r.w + 20, r.h + 14)
    }

    pub fn silhouette(&self) -> Silhouette {
        silhouette_for(self.sprite(), self.shown())
    }

    pub fn glow_spill(&self, aod_slow: bool) -> Option<(i32, i32, [u32; 3], u32)> {
        let happy_boost = self.remote_petted || self.local_petted > 0 || self.frame == HAPPY || self.lift_x16 > 16;
        fx::species_glow_spill(self.species, self.cx(), self.feet(), self.clock, self.asleep, happy_boost, aod_slow)
    }

    pub fn draw(&self, c: &mut Canvas, scene: &Scene, aod_slow: bool) {
        let petted = self.remote_petted || self.local_petted > 0;
        let shake = if self.lift_x16 > 32 || petted { 75 } else { 0 };
        draw_creature(
            c,
            scene,
            self.sprite(),
            self.shown(),
            self.species,
            self.hat,
            petted,
            self.asleep,
            self.clock,
            self.hat_lag,
            shake,
            aod_slow,
        );
    }
}

pub struct Silhouette {
    px: &'static [u32],
    canvas: i32,
    frame: (i32, i32, i32, i32, usize),
    cx: i32,
    half: i32,
    base: i32,
    bottom: i32,
    step_x: i32,
    step_y: i32,
    flip: bool,
    rect: Rect,
    feet: i32,
}

impl Silhouette {
    #[inline(always)]
    pub fn pixel(&self, x: i32, y: i32) -> Option<u32> {
        let (fx, fy, fw, fh, at) = self.frame;
        let ay = self.base + (((y - self.bottom) * self.step_y) >> 16);
        let mut ax = ((x - self.cx) * self.step_x + (self.half << 16)) >> 16;
        if self.flip {
            ax = self.canvas - 1 - ax;
        }
        if ax < fx || ay < fy || ax >= fx + fw || ay >= fy + fh {
            return None;
        }
        let col = self.px[at + ((ay - fy) * fw + ax - fx) as usize];
        (alpha(col) > 0).then_some(col)
    }
}

impl Caster for Silhouette {
    fn rect(&self) -> Rect {
        self.rect
    }

    fn feet(&self) -> i32 {
        self.feet
    }

    #[inline(always)]
    fn hit(&self, x: i32, y: i32) -> bool {
        self.pixel(x, y).is_some()
    }
}

fn draw_shadow(c: &mut Canvas, v: Shown) {
    let (cx, rx) = v.shadow;
    if rx <= 0 {
        return;
    }
    let ry = rx / 4 + 1;
    let full = rx * rx * ry * ry;
    let ya = (v.feet - ry).max(0);
    let yb = (v.feet + ry).min(c.h - 1);
    let xa = (cx - rx).max(0);
    let xb = (cx + rx).min(c.w - 1);
    for y in ya..=yb {
        let dy = y - v.feet;
        let row = c.row_mut(y);
        for x in xa..=xb {
            let dx = x - cx;
            let d = dx * dx * ry * ry + dy * dy * rx * rx;
            if d <= full {
                let k = if d * 2 < full { 172 } else { 216 };
                row[x as usize] = shade(row[x as usize], k);
            }
        }
    }
}

/// Returns the horizontal `flip` flag needed so `species_idx` faces left (`face_left == true`)
/// or right (`face_left == false`), accounting for left-headed Noodle (index 26).
pub fn species_flip_facing(species_idx: usize, face_left: bool) -> bool {
    let sp = species_idx % CREATURES.len();
    if sp == 26 { !face_left } else { face_left }
}

/// Render a combatant in Cozy Pet Battle mode with full species FX, wearable hat,
/// room lighting, impact flash, and smooth platform-clipped fainting slide.
#[allow(clippy::too_many_arguments)]
pub fn draw_battle_fighter(
    c: &mut Canvas,
    scene: &Scene,
    species_idx: usize,
    hat_idx: u8,
    cx: i32,
    feet: i32,
    lift: i32,
    frame: usize,
    face_left: bool,
    squash: i32,
    clock: u32,
    hit_flash: u32,
    sink_px: i32,
) {
    let sp = species_idx % CREATURES.len();
    let sprite = CREATURES[sp];
    let flip = species_flip_facing(sp, face_left);
    let base = sprite.frames[IDLE].w * SCALE * 7 / 16;
    let rx = base * (40 - lift.min(30)) / 40;
    let shown = Shown {
        cx,
        feet: feet + sink_px,
        lift,
        frame: frame % sprite.frames.len(),
        flip,
        squash: squash.clamp(-4, 5),
        shadow: (cx, if sink_px > 0 { (rx - sink_px / 2).max(0) } else { rx }),
    };

    if sink_px <= 0 {
        let flash_now = hit_flash > 0 && (hit_flash / 3).is_multiple_of(2);
        if !flash_now {
            draw_creature(
                c,
                scene,
                sprite,
                shown,
                sp,
                hat_idx,
                false,
                false,
                clock,
                0,
                if hit_flash > 0 { 80 } else { 0 },
                false,
            );
            return;
        }
        // Impact flash: draw silhouette brightened to crisp white-gold!
        let sil = silhouette_for(sprite, shown);
        let r = sil.rect;
        let xa = r.x0.max(0);
        let xb = (r.x0 + r.w).min(c.w);
        let ya = r.y0.max(0);
        let yb = (r.y0 + r.h).min(c.h);
        for y in ya..yb {
            let row = c.row_mut(y);
            for x in xa..xb {
                if let Some(col) = sil.pixel(x, y) {
                    let lit = scene.light(col, x, y, shown.feet);
                    row[x as usize] = mix(lit, [255, 252, 236], 185);
                }
            }
        }
        return;
    }

    // Fainting slide: render sprite body clipped strictly above the platform line `feet`.
    let sil = silhouette_for(sprite, shown);
    let r = sil.rect;
    let xa = r.x0.max(0);
    let xb = (r.x0 + r.w).min(c.w);
    let ya = r.y0.max(0);
    let yb = (r.y0 + r.h).min(feet).min(c.h);
    for y in ya..yb {
        let row = c.row_mut(y);
        for x in xa..xb {
            if let Some(col) = sil.pixel(x, y) {
                let lit = scene.light(col, x, y, feet);
                row[x as usize] = shade(lit, (240 - sink_px * 3).clamp(110, 240) as u32);
            }
        }
    }
}
