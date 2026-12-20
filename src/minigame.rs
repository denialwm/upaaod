//! Cozy in-room mini-games:
//! 1. **Star & Berry Catch:** Drag/steer your pet across the room to catch
//!    falling golden stars & magic strawberries while dodging grumpy pinecones!
//! 2. **Melody Orbs:** Watch 4 pastel musical orbs light up in a growing
//!    sequence as your pet dances, then tap them back in order!

use crate::assets::{CORE_Y, ROOM_W};
use crate::color::{Canvas, Rect, argb, rgb};
use crate::font;
use crate::hud::{Palette, Viewport};
use crate::pet::Rng;
use crate::sprite::{self, HAPPY, REACH, SIT, WALK};

/// Result returned when a mini-game finishes or awards live feedback.
#[derive(Clone, Debug)]
pub struct MiniReward {
    pub title: &'static str,
    pub score: u32,
    pub coins: u32,
    pub happy: i32,
    pub bond: u32,
    pub best_catch: Option<u32>,
    pub best_melody: Option<u32>,
}

// ---- Star & Berry Catch -----------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DropKind {
    Star,
    Berry,
    Pinecone,
}

struct FallingItem {
    kind: DropKind,
    /// Fixed point 1/16 px
    x: i32,
    y: i32,
    vy: i32,
}

pub struct StarCatch {
    pub score: u32,
    pub combo: u32,
    pub time_left: u32, // frames at 60fps (25s = 1500)
    pub target_x: i32,
    items: Vec<FallingItem>,
    spawn_cd: u32,
    pub finished: bool,
    pub bonked: u32,
}

impl Default for StarCatch {
    fn default() -> Self {
        Self::new()
    }
}

impl StarCatch {
    pub fn new() -> Self {
        StarCatch {
            score: 0,
            combo: 0,
            time_left: 25 * 60,
            target_x: 120,
            items: Vec::with_capacity(16),
            spawn_cd: 24,
            finished: false,
            bonked: 0,
        }
    }

    /// Tick one 60Hz frame. Returns `(caught_good_pos, bonk_pos, finished_reward)`.
    pub fn tick(
        &mut self,
        pet_x: i32,
        pet_y: i32,
        rng: &mut Rng,
    ) -> (Option<(i32, i32, DropKind)>, bool, Option<MiniReward>) {
        if self.finished {
            return (None, false, None);
        }
        self.bonked = self.bonked.saturating_sub(1);
        self.time_left = self.time_left.saturating_sub(1);

        if self.spawn_cd == 0 {
            let roll = rng.range(0, 100);
            let kind = if roll < 50 {
                DropKind::Star
            } else if roll < 76 {
                DropKind::Berry
            } else {
                DropKind::Pinecone
            };
            let x = rng.range(30, 210);
            let vy = match kind {
                DropKind::Star => rng.range(24, 34),
                DropKind::Berry => rng.range(28, 38),
                DropKind::Pinecone => rng.range(26, 36),
            };
            // Spawn cleanly below the upper collectible shelf so items never cover trinkets!
            self.items.push(FallingItem { kind, x: x * 16, y: 132 * 16, vy });
            // Speed up spawns slightly as the round gets exciting!
            self.spawn_cd = if self.time_left < 600 { 22 } else { 30 };
        } else {
            self.spawn_cd -= 1;
        }

        let mut caught = None;
        let mut bonk = false;
        let mut i = 0;
        while i < self.items.len() {
            let it = &mut self.items[i];
            it.y += it.vy;
            let ix = it.x >> 4;
            let iy = it.y >> 4;

            // Generous catch box around pet's body & head
            if (ix - pet_x).abs() <= 26 && iy >= pet_y - 54 && iy <= pet_y + 4 {
                let kind = it.kind;
                self.items.swap_remove(i);
                match kind {
                    DropKind::Star => {
                        self.combo += 1;
                        let mult = 1 + (self.combo / 5).min(3);
                        self.score += 10 * mult;
                        caught = Some((ix, iy, kind));
                    }
                    DropKind::Berry => {
                        self.combo += 1;
                        let mult = 1 + (self.combo / 5).min(3);
                        self.score += 20 * mult;
                        caught = Some((ix, iy, kind));
                    }
                    DropKind::Pinecone => {
                        self.combo = 0;
                        self.bonked = 30;
                        bonk = true;
                        caught = Some((ix, iy, kind));
                    }
                }
                continue;
            }

            if iy > CORE_Y + 245 {
                if it.kind != DropKind::Pinecone {
                    self.combo = 0;
                }
                self.items.swap_remove(i);
            } else {
                i += 1;
            }
        }

        if self.time_left == 0 {
            self.finished = true;
            let total_coins = (self.score / 22).clamp(2, 26);
            let reward = MiniReward {
                title: "STAR CATCH!",
                score: self.score,
                coins: total_coins,
                happy: 140 + (self.score.min(260) as i32) / 2,
                bond: (6 + self.score / 50).min(16),
                best_catch: Some(self.score),
                best_melody: None,
            };
            return (caught, bonk, Some(reward));
        }
        (caught, bonk, None)
    }

    pub fn draw(&self, c: &mut Canvas, vp: Viewport, night: bool) {
        // Draw ground alignment shadows + sparkle trails + falling collectibles & pinecones
        let floor_y = CORE_Y + 216;
        for it in &self.items {
            let cx = it.x >> 4;
            let cy = it.y >> 4;
            // Growing alignment shadow on the rug floor so catching X alignment reads cleanly
            let progress = ((cy - 132).clamp(0, floor_y - 132) * 256) / (floor_y - 132).max(1);
            let srx = (3 + (progress * 6) / 256).clamp(3, 9);
            let sa = (34 + (progress * 74) / 256).clamp(34, 108) as u8;
            let scol = if it.kind == DropKind::Pinecone {
                argb(sa, 38, 18, 26)
            } else {
                argb(sa, 24, 18, 32)
            };
            for dy in -2i32..=2 {
                let hw = srx - dy.abs() * 2;
                if hw > 0 {
                    c.fill_rect(cx - hw, floor_y + dy, hw * 2, 1, scol);
                }
            }
            // Delicate sparkle trail behind falling stars & magic berries
            if it.kind != DropKind::Pinecone {
                let trail_col = if it.kind == DropKind::Star {
                    argb(145, 255, 238, 138)
                } else {
                    argb(145, 255, 168, 198)
                };
                c.put(cx, cy - 13, trail_col);
                c.put(cx + if (cy / 4) % 2 == 0 { -2 } else { 2 }, cy - 18, argb(95, 255, 250, 224));
            }
            let x = cx - 10;
            let y = cy - 10;
            let icon = match it.kind {
                DropKind::Star => &sprite::MG_COIN,
                DropKind::Berry => &sprite::MG_BERRY,
                DropKind::Pinecone => &sprite::MG_PINECONE,
            };
            icon.draw(c, x, y, 1, |col, _, _| col);
        }

        // Top mini-game HUD bar
        let pal = Palette::for_night(night);
        // Subtle golden combo border aura when on a 4+ catch streak, or brief coral flash on bonk!
        if self.bonked > 20 {
            c.fill_rect(0, vp.view_y0, ROOM_W, 4, argb(140, 255, 110, 90));
            c.fill_rect(0, vp.view_y0 + vp.vis_h - 4, ROOM_W, 4, argb(140, 255, 110, 90));
        } else if self.combo >= 4 {
            let glow = argb(110, 255, 218, 92);
            c.fill_rect(0, vp.view_y0, ROOM_W, 2, glow);
            c.fill_rect(0, vp.view_y0 + vp.vis_h - 2, ROOM_W, 2, glow);
        }
        let ty = vp.top_hud_y();
        c.fill_round_rect(10, ty, ROOM_W - 20, 26, 7, pal.bg, Some(pal.active_border));
        let secs = self.time_left.div_ceil(60);
        font::draw(c, 18, ty + 9, &format!("SCORE:{}", self.score), pal.text, Some(pal.shadow));
        if self.combo >= 2 {
            font::draw_centered(c, ROOM_W / 2 + 4, ty + 9, &format!("X{}", self.combo), rgb(248, 178, 52), Some(pal.shadow));
        }
        let tcol = if secs <= 5 { rgb(250, 102, 102) } else { pal.text };
        font::draw(c, ROOM_W - 68, ty + 9, &format!("{secs:02}S"), tcol, None);
        // Exit button
        let ex = exit_rect(vp);
        c.fill_round_rect(ex.x0, ex.y0, ex.w, ex.h, 5, pal.bg_alt, Some(pal.border));
        font::draw_centered(c, ex.x0 + ex.w / 2, ex.y0 + 5, "X", pal.text, None);

        // Gentle bottom steering hint
        let by = vp.dock_y() + 8;
        c.fill_round_rect(26, by, ROOM_W - 52, 20, 7, pal.bg, Some(pal.border));
        font::draw_centered(c, ROOM_W / 2, by + 6, "DRAG LEFT / RIGHT TO CATCH!", pal.subtext, None);
    }
}

// ---- Melody Orbs (Cozy Rhythm Memory Dance) ---------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum MelodyPhase {
    PauseBeforeShow(u32),
    Showing { index: usize, timer: u32 },
    PlayerTurn { index: usize },
    RoundCleared(u32),
    Done,
}

pub struct MelodyOrbs {
    pub round: u32,
    pub score: u32,
    pub coins: u32,
    seq: Vec<usize>,
    phase: MelodyPhase,
    pub lit_orb: Option<(usize, u32)>,
    pub finished: bool,
}

const ORB_POS: [(i32, i32); 4] = [
    (48, CORE_Y + 130),
    (96, CORE_Y + 102),
    (144, CORE_Y + 102),
    (192, CORE_Y + 130),
];

const ORB_COLORS: [(u32, u32, u32, [u32; 3]); 4] = [
    (rgb(232, 102, 152), rgb(255, 198, 220), rgb(164, 56, 102), [248, 128, 174]), // Rose (C5)
    (rgb(84, 176, 238), rgb(196, 238, 255), rgb(44, 112, 178), [108, 196, 252]),  // Sky  (D5)
    (rgb(240, 184, 62), rgb(255, 244, 184), rgb(176, 116, 28), [252, 206, 88]),   // Gold (E5)
    (rgb(88, 198, 142), rgb(198, 250, 220), rgb(44, 128, 88), [112, 224, 164]),   // Mint (G5)
];

pub const ORB_POSES: [usize; 4] = [HAPPY, REACH, WALK[1], SIT];

impl MelodyOrbs {
    pub fn new(rng: &mut Rng) -> Self {
        let mut seq = Vec::new();
        for _ in 0..3 {
            seq.push(rng.range(0, 4) as usize);
        }
        MelodyOrbs {
            round: 1,
            score: 0,
            coins: 0,
            seq,
            phase: MelodyPhase::PauseBeforeShow(35),
            lit_orb: None,
            finished: false,
        }
    }

    pub fn orb_center(idx: usize) -> (i32, i32) {
        ORB_POS[idx % 4]
    }

    /// Ambient colored glow `(x, y, rgb, strength)` emitted into the room when an orb chimes!
    pub fn active_orb_glow(&self) -> Option<(i32, i32, [u32; 3], u32)> {
        let (idx, t) = self.lit_orb?;
        let (ox, oy) = ORB_POS[idx % 4];
        let rgb_col = ORB_COLORS[idx % 4].3;
        let strength = ((t * 78) / 24).clamp(18, 78);
        Some((ox, oy + 14, rgb_col, strength))
    }

    /// Tick one frame. Returns `Some(orb_idx)` whenever an orb flashes during playback!
    pub fn tick(&mut self, rng: &mut Rng) -> Option<usize> {
        if let Some((_, t)) = &mut self.lit_orb {
            *t = t.saturating_sub(1);
            if *t == 0 {
                self.lit_orb = None;
            }
        }
        match self.phase {
            MelodyPhase::PauseBeforeShow(t) => {
                if t <= 1 {
                    self.phase = MelodyPhase::Showing { index: 0, timer: 34 };
                    let orb = self.seq[0];
                    self.lit_orb = Some((orb, 24));
                    return Some(orb);
                } else {
                    self.phase = MelodyPhase::PauseBeforeShow(t - 1);
                }
            }
            MelodyPhase::Showing { index, timer } => {
                if timer <= 1 {
                    let next = index + 1;
                    if next >= self.seq.len() {
                        self.phase = MelodyPhase::PlayerTurn { index: 0 };
                    } else {
                        self.phase = MelodyPhase::Showing { index: next, timer: 34 };
                        let orb = self.seq[next];
                        self.lit_orb = Some((orb, 24));
                        return Some(orb);
                    }
                } else {
                    self.phase = MelodyPhase::Showing { index, timer: timer - 1 };
                }
            }
            MelodyPhase::RoundCleared(t) => {
                if t <= 1 {
                    self.round += 1;
                    self.seq.push(rng.range(0, 4) as usize);
                    self.phase = MelodyPhase::PauseBeforeShow(24);
                } else {
                    self.phase = MelodyPhase::RoundCleared(t - 1);
                }
            }
            MelodyPhase::PlayerTurn { .. } | MelodyPhase::Done => {}
        }
        None
    }

    /// Handle a tap at `(rx, ry)`. Returns `(tapped_orb_ok, finished_reward)`.
    pub fn tap(&mut self, rx: i32, ry: i32) -> (Option<(usize, bool)>, Option<MiniReward>) {
        let MelodyPhase::PlayerTurn { index } = self.phase else {
            return (None, None);
        };
        let mut hit_orb = None;
        for (i, &(ox, oy)) in ORB_POS.iter().enumerate() {
            let dx = rx - ox;
            let dy = ry - oy;
            if dx * dx + dy * dy <= 24 * 24 {
                hit_orb = Some(i);
                break;
            }
        }
        let Some(orb) = hit_orb else { return (None, None) };
        self.lit_orb = Some((orb, 20));
        if orb == self.seq[index] {
            self.score += 15;
            let next = index + 1;
            if next >= self.seq.len() {
                self.score += 30 * self.round;
                self.coins += 5;
                self.phase = MelodyPhase::RoundCleared(42);
            } else {
                self.phase = MelodyPhase::PlayerTurn { index: next };
            }
            (Some((orb, true)), None)
        } else {
            self.phase = MelodyPhase::Done;
            self.finished = true;
            let cleared = self.round.saturating_sub(1);
            let reward = MiniReward {
                title: "MELODY ORBS!",
                score: self.score,
                coins: (self.coins + if cleared > 0 { 2 } else { 1 }).min(28),
                happy: 110 + (cleared as i32 * 35).min(200),
                bond: (5 + cleared * 4).min(18),
                best_catch: None,
                best_melody: Some(cleared.max(1)),
            };
            (Some((orb, false)), Some(reward))
        }
    }

    pub fn draw(&self, c: &mut Canvas, vp: Viewport, night: bool) {
        let pal = Palette::for_night(night);

        // Draw the 4 hand-shaded luminous chime orbs with distinct pitch motifs!
        for (i, &(ox, oy)) in ORB_POS.iter().enumerate() {
            let lit_t = self.lit_orb.and_then(|(idx, t)| (idx == i).then_some(t));
            let lit = lit_t.is_some();
            let (base, bright, deep, glow_rgb) = ORB_COLORS[i];
            let r = if lit { 17 } else { 15 };
            if let Some(t) = lit_t {
                // Soft outer aura + expanding harmonic sound-wave ring
                let aura_a = ((t * 115) / 24).min(115) as u8;
                c.fill_circle(
                    ox,
                    oy,
                    r + 7,
                    argb(aura_a, glow_rgb[0] as u8, glow_rgb[1] as u8, glow_rgb[2] as u8),
                );
                let age = 24u32.saturating_sub(t) as i32;
                let wave_r = r + 3 + age / 2;
                let wa = (t * 9).min(210) as u8;
                let wcol = (bright & 0x00FF_FFFF) | ((wa as u32) << 24);
                for deg in (0..360).step_by(12) {
                    let rad = (deg as f64).to_radians();
                    let wx = ox + (rad.cos() * wave_r as f64).round() as i32;
                    let wy = oy + (rad.sin() * wave_r as f64).round() as i32;
                    c.put(wx, wy, wcol);
                }
            }
            // Tiny warm brass chime cap at the top of the glass lantern orb
            let brass_dk = rgb(124, 86, 54);
            let brass_hi = rgb(224, 178, 102);
            c.fill_rect(ox - 4, oy - r - 3, 9, 3, brass_dk);
            c.fill_rect(ox - 3, oy - r - 2, 7, 1, brass_hi);
            c.put_opaque(ox, oy - r - 4, brass_hi);

            // Shaded glass orb sphere (warm deep rim, shaded lower crescent, bright core)
            let rim = if lit { rgb(118, 86, 118) } else { rgb(74, 52, 74) };
            let r2 = r * r;
            let rim2 = (r + 1) * (r + 1);
            for dy in -(r + 1)..=(r + 1) {
                for dx in -(r + 1)..=(r + 1) {
                    let d2 = dx * dx + dy * dy;
                    if d2 > rim2 {
                        continue;
                    }
                    let px = ox + dx;
                    let py = oy + dy;
                    if d2 > r2 {
                        c.put_opaque(px, py, rim);
                    } else {
                        // Light from upper-left (-dx - dy)
                        let hi_d2 = (dx + r / 3) * (dx + r / 3) + (dy + r / 3) * (dy + r / 3);
                        let col = if lit {
                            if hi_d2 < (r * r) / 3 {
                                rgb(255, 254, 244)
                            } else if dx + dy > r / 2 {
                                base
                            } else {
                                bright
                            }
                        } else if dx + dy > r * 3 / 5 {
                            deep
                        } else if hi_d2 < (r * r) / 4 {
                            bright
                        } else {
                            base
                        };
                        c.put_opaque(px, py, col);
                    }
                }
            }
            // Crisp specular sparkle dot on upper-left glass curve
            c.fill_circle(ox - 6, oy - 6, 2, argb(225, 255, 255, 255));
            c.put(ox - 9, oy - 3, argb(180, 255, 255, 255));

            // Distinct pixel motif per pitch (Heart, Moon, Star, Musical Note)
            let glyph_col = if lit { deep } else { rgb(255, 252, 240) };
            let glyph_sh = if lit { argb(90, 255, 255, 255) } else { argb(130, 56, 36, 56) };
            draw_orb_motif(c, i, ox, oy, glyph_col, glyph_sh);
        }

        // Crisp sequence progress dots beneath the orbs so you know how many notes remain!
        let done_notes = match self.phase {
            MelodyPhase::PlayerTurn { index } => index,
            MelodyPhase::RoundCleared(_) => self.seq.len(),
            _ => 0,
        };
        let total = self.seq.len().min(10);
        let gap = 10;
        let dx0 = ROOM_W / 2 - (total as i32 - 1) * gap / 2;
        let dot_y = CORE_Y + 154;
        for i in 0..total {
            let filled = i < done_notes;
            let col = if filled { rgb(255, 214, 88) } else { pal.border };
            c.fill_circle(dx0 + i as i32 * gap, dot_y, if filled { 3 } else { 2 }, col);
        }

        // Top HUD bar
        let ty = vp.top_hud_y();
        c.fill_round_rect(10, ty, ROOM_W - 20, 26, 7, pal.bg, Some(pal.active_border));
        font::draw(c, 18, ty + 9, &format!("ROUND {}", self.round), pal.text, Some(pal.shadow));
        font::draw_centered(c, ROOM_W / 2 + 12, ty + 9, &format!("PTS:{}", self.score), pal.text, None);
        let ex = exit_rect(vp);
        c.fill_round_rect(ex.x0, ex.y0, ex.w, ex.h, 5, pal.bg_alt, Some(pal.border));
        font::draw_centered(c, ex.x0 + ex.w / 2, ex.y0 + 5, "X", pal.text, None);

        // Bottom prompt
        let by = vp.dock_y() + 8;
        let prompt = match self.phase {
            MelodyPhase::PauseBeforeShow(_) | MelodyPhase::Showing { .. } => "WATCH THE MELODY!",
            MelodyPhase::PlayerTurn { .. } => "YOUR TURN! TAP THE ORBS!",
            MelodyPhase::RoundCleared(_) => "LOVELY DANCE! NEXT ROUND!",
            MelodyPhase::Done => "GREAT RHYTHM!",
        };
        c.fill_round_rect(16, by, ROOM_W - 32, 20, 7, pal.bg, Some(pal.border));
        font::draw_centered(c, ROOM_W / 2, by + 6, prompt, pal.text, None);
    }
}

#[allow(clippy::large_enum_variant)]
pub enum ActiveMiniGame {
    Catch(StarCatch),
    Melody(MelodyOrbs),
    Battle(crate::battle::Battle),
    Summary { reward: MiniReward, kind: u8 },
}

pub fn exit_rect(vp: Viewport) -> Rect {
    Rect::new(ROOM_W - 36, vp.top_hud_y() + 4, 20, 18)
}

pub fn summary_rects(vp: Viewport) -> (Rect, Rect) {
    let cy = vp.view_y0 + vp.vis_h / 2 - 48;
    let again = Rect::new(26, cy + 72, 90, 22);
    let done = Rect::new(124, cy + 72, 90, 22);
    (again, done)
}

pub fn draw_summary(c: &mut Canvas, vp: Viewport, reward: &MiniReward, night: bool) {
    let pal = Palette::for_night(night);
    let cy = vp.view_y0 + vp.vis_h / 2 - 48;
    c.fill_round_rect(18, cy, ROOM_W - 36, 104, 10, pal.bg, Some(pal.active_border));
    font::draw_centered(c, ROOM_W / 2, cy + 10, reward.title, pal.text, Some(pal.shadow));
    font::draw_centered(c, ROOM_W / 2, cy + 26, &format!("SCORE: {}", reward.score), pal.text, None);
    font::draw_centered(
        c,
        ROOM_W / 2,
        cy + 40,
        &format!("+{} COINS  +{} BOND", reward.coins, reward.bond),
        rgb(242, 168, 42),
        Some(pal.shadow),
    );
    font::draw_centered(c, ROOM_W / 2, cy + 54, "YOUR FRIEND LOVED IT!", pal.subtext, None);

    let (again, done) = summary_rects(vp);
    c.fill_round_rect(again.x0, again.y0, again.w, again.h, 7, pal.active_bg, Some(pal.active_border));
    font::draw_centered(c, again.x0 + again.w / 2, again.y0 + 8, "PLAY AGAIN", pal.text, None);
    c.fill_round_rect(done.x0, done.y0, done.w, done.h, 7, pal.bg_alt, Some(pal.border));
    font::draw_centered(c, done.x0 + done.w / 2, done.y0 + 8, "DONE", pal.text, None);
}

fn draw_orb_motif(c: &mut Canvas, idx: usize, cx: i32, cy: i32, col: u32, sh: u32) {
    let pts: &[(i32, i32)] = match idx % 4 {
        // 0: Heart
        0 => &[
            (-2, -2), (-1, -2), (1, -2), (2, -2),
            (-3, -1), (-2, -1), (-1, -1), (0, -1), (1, -1), (2, -1), (3, -1),
            (-3, 0), (-2, 0), (-1, 0), (0, 0), (1, 0), (2, 0), (3, 0),
            (-2, 1), (-1, 1), (0, 1), (1, 1), (2, 1),
            (-1, 2), (0, 2), (1, 2),
            (0, 3),
        ],
        // 1: Crescent Moon
        1 => &[
            (0, -3), (1, -3), (2, -3),
            (-1, -2), (0, -2),
            (-2, -1), (-1, -1),
            (-2, 0), (-1, 0),
            (-2, 1), (-1, 1),
            (-1, 2), (0, 2),
            (0, 3), (1, 3), (2, 3),
        ],
        // 2: 4-Point Twinkling Star
        2 => &[
            (0, -4), (0, -3),
            (-1, -2), (0, -2), (1, -2),
            (-2, -1), (-1, -1), (0, -1), (1, -1), (2, -1),
            (-4, 0), (-3, 0), (-2, 0), (-1, 0), (0, 0), (1, 0), (2, 0), (3, 0), (4, 0),
            (-2, 1), (-1, 1), (0, 1), (1, 1), (2, 1),
            (-1, 2), (0, 2), (1, 2),
            (0, 3), (0, 4),
        ],
        // 3: Crisp Musical Eighth-Note
        _ => &[
            (0, -4), (1, -4), (2, -4),
            (0, -3), (2, -3), (3, -3),
            (0, -2), (3, -2),
            (0, -1),
            (0, 0),
            (-2, 1), (-1, 1), (0, 1),
            (-3, 2), (-2, 2), (-1, 2), (0, 2),
            (-2, 3), (-1, 3),
        ],
    };
    for &(dx, dy) in pts {
        c.put(cx + dx, cy + dy + 1, sh);
    }
    for &(dx, dy) in pts {
        c.put(cx + dx, cy + dy, col);
    }
}
