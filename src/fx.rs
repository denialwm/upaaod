//! Modular two-layer procedural Creature FX system (`Back` + `Front` layers).
//!
//! Fixed sprite frames keep character poses crisp, expressive, and compact,
//! while this FX system layers real-time dynamic elements cleanly behind and
//! in front of any creature (both the local pet and visiting playdate pals, in
//! both the full interactive app and the 240x240 squircle AOD):
//! - `RisingSteam`: gentle cozy tea / onsen steam wisps (Teacup, Capybara)
//! - `SpinningRings`: 3D-projected rotating orbital brass rings split across
//!   Back (`z < 0`) and Front (`z >= 0`) layers with orbiting stars (Astrolabe)
//! - `DomeSnow`: swirling falling snowflakes clipped strictly inside a circular
//!   glass dome that flurry when the creature hops or is petted (Snowglobe)
//! - `GlowingFilament`: breathing, intensity-modulating incandescent Nixie coil
//!   wire with warm glass bloom and matching floor glow spill (Nixie)
//! - `TerrariumFlora`: swaying interior fern tips, dewdrop glints, and drifting
//!   forest spore motes inside a lush glass terrarium (Terrarium)

use crate::color::{Canvas, Rect};
use crate::sprite::{BLINK, IDLE, SIT};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FxLayer {
    Back,
    Front,
}

#[derive(Clone, Copy, Debug)]
pub struct FxContext {
    pub species_idx: usize,
    pub sprite_rect: Rect,
    pub cx: i32,
    pub feet: i32,
    pub lift: i32,
    pub frame: usize,
    pub flip: bool,
    pub asleep: bool,
    pub happy_boost: bool,
    /// `0..=100` impulse that spikes on hops, fast steps, and petting (shakes snowglobes!).
    pub shake_energy: u32,
    pub clock: u32,
    pub night: bool,
    pub rain: bool,
    pub aod_slow: bool,
    pub wearing_hat: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Effect {
    RisingSteam {
        offset_y: i32,
    },
    SpinningRings {
        col_hi: [u32; 3],
        col_mid: [u32; 3],
        col_lo: [u32; 3],
        bead_col: [u32; 3],
    },
    DomeSnow {
        radius: i32,
        flakes: u8,
    },
    GlowingFilament {
        base_col: [u32; 3],
        hot_col: [u32; 3],
    },
    TerrariumFlora,
    /// Pastel twinkling heart/star charms floating gently around Stack's top baby bean!
    StackCharm,
    /// Unhinged manic twitch sparks & comic energy pops erupting around Noodle's wild head!
    NoodleChaos,
    /// Pale forest-spirit wisps & drifting crimson maple leaf petals around Kodama!
    KodamaWisps,
    /// Flickering icy-cyan will-o'-the-wisp soul flames rising from Kuro's ruff and tail!
    KuroFlames,
}

static STEAM_FX: [Effect; 1] = [Effect::RisingSteam { offset_y: -3 }];
static TERRARIUM_FX: [Effect; 1] = [Effect::TerrariumFlora];
static ASTROLABE_FX: [Effect; 1] = [Effect::SpinningRings {
    col_hi: [255, 240, 152],
    col_mid: [232, 182, 72],
    col_lo: [164, 114, 44],
    bead_col: [255, 250, 212],
}];
static SNOWGLOBE_FX: [Effect; 1] = [Effect::DomeSnow { radius: 20, flakes: 24 }];
static NIXIE_FX: [Effect; 1] = [Effect::GlowingFilament {
    base_col: [255, 114, 28],
    hot_col: [255, 236, 162],
}];
static STACK_FX: [Effect; 1] = [Effect::StackCharm];
static NOODLE_FX: [Effect; 1] = [Effect::NoodleChaos];
static KODAMA_FX: [Effect; 1] = [Effect::KodamaWisps];
static KURO_FX: [Effect; 1] = [Effect::KuroFlames];

/// Declarative list of live procedural FX attached to a given species index.
pub fn species_effects(species_idx: usize) -> &'static [Effect] {
    match species_idx {
        10 | 14 => &STEAM_FX,     // Teacup, Capybara
        21 => &TERRARIUM_FX,      // Terrarium Umbi
        22 => &ASTROLABE_FX,      // Astrolabe Umbi
        23 => &SNOWGLOBE_FX,      // Snowglobe Umbi
        24 => &NIXIE_FX,          // Nixie Umbi
        25 => &STACK_FX,          // Stack mochi trio
        26 => &NOODLE_FX,         // Unhinged Noodle
        27 => &KODAMA_FX,         // Kodama forest mask spirit
        28 => &KURO_FX,           // Kuro soul-flame fox
        _ => &[],
    }
}

/// Compute Nixie's live glowing filament intensity in `0.0..=1.0`.
/// Smoothly breathes while awake, surges warmly on happy/hops/petting, and dims
/// to a cozy hypnotic ember while asleep.
pub fn nixie_intensity(clock: u32, asleep: bool, happy_boost: bool, aod_slow: bool) -> f32 {
    if aod_slow {
        return if asleep { 0.30 } else if happy_boost { 0.92 } else { 0.72 };
    }
    let t = clock as f32;
    let breath = 0.5 + 0.5 * (t * 0.042).sin();
    let shimmer = 0.5 + 0.5 * (t * 0.165).sin() * (t * 0.073).cos();
    if asleep {
        0.24 + breath * 0.14
    } else if happy_boost {
        (0.88 + shimmer * 0.12).min(1.0)
    } else {
        (0.50 + breath * 0.34 + shimmer * 0.12).clamp(0.42, 0.96)
    }
}

/// Dynamic nocturnal floor glow spill for bioluminescent & luminous-FX species.
pub fn species_glow_spill(
    species_idx: usize,
    cx: i32,
    feet: i32,
    clock: u32,
    asleep: bool,
    happy_boost: bool,
    aod_slow: bool,
) -> Option<(i32, i32, [u32; 3], u32)> {
    let pulse = {
        let p = clock % 120;
        let tri = if p < 60 { p } else { 120 - p };
        190 + tri * 66 / 60
    };
    match species_idx {
        // Jelly: aqua-cyan bioluminescent sea-glimmer
        2 => Some((cx, feet - 2, [110, 232, 255], (44 * pulse) >> 8)),
        // Lantern: cozy hearth-amber glow
        3 => Some((cx, feet - 2, [255, 190, 96], (58 * pulse) >> 8)),
        // Spirit: subtle moonlit violet-silver mist
        6 => Some((cx, feet - 2, [186, 174, 255], (38 * pulse) >> 8)),
        // Frost: crisp glacier-cyan winter shimmer
        8 => Some((cx, feet - 2, [148, 224, 255], (36 * pulse) >> 8)),
        // Comet: warm starlight-gold celestial glimmer
        11 => Some((cx, feet - 2, [255, 220, 128], (42 * pulse) >> 8)),
        // Kitsune: warm shrine spirit-gold shimmer
        15 => Some((cx, feet - 2, [255, 212, 168], (34 * pulse) >> 8)),
        // Crescent: luminous lunar-gold moonlight pool
        16 => Some((cx, feet - 2, [255, 224, 130], (52 * pulse) >> 8)),
        // Kirin: serene celadon-mint mist aura
        17 => Some((cx, feet - 2, [166, 242, 206], (38 * pulse) >> 8)),
        // Witch: cozy twilight-violet lantern magic
        18 => Some((cx, feet - 2, [210, 168, 255], (36 * pulse) >> 8)),
        // Furin: glassy sky-blue breeze shimmer
        19 => Some((cx, feet - 2, [162, 224, 255], (36 * pulse) >> 8)),
        // Terrarium Umbi: subtle mossy emerald fairy glow
        21 => Some((cx, feet - 2, [118, 242, 162], (28 * pulse) >> 8)),
        // Astrolabe Umbi: soft golden celestial shimmer
        22 => Some((cx, feet - 2, [252, 212, 118], (34 * pulse) >> 8)),
        // Snowglobe Umbi: cool pale-ice frost glimmer
        23 => Some((cx, feet - 2, [156, 226, 255], (26 * pulse) >> 8)),
        // Nixie Umbi: warm amber floor spill pulsing directly with filament intensity!
        24 => {
            let level = nixie_intensity(clock, asleep, happy_boost, aod_slow);
            let strength = (18.0 + level * 48.0) as u32;
            Some((cx, feet - 2, [255, 142, 48], strength))
        }
        // Kodama: subtle pale forest-mint spirit aura
        27 => Some((cx, feet - 2, [146, 232, 180], (24 * pulse) >> 8)),
        // Kuro: icy-cyan will-o'-the-wisp soul flame floor spill
        28 => {
            let base = if asleep { 24 } else if happy_boost { 52 } else { 42 };
            Some((cx, feet - 2, [86, 218, 255], (base * pulse) >> 8))
        }
        _ => None,
    }
}

/// Render all declared FX for `ctx.species_idx` on `layer` (`Back` before sprite, `Front` after sprite).
pub fn draw_layer(c: &mut Canvas, ctx: &FxContext, layer: FxLayer) {
    for &fx in species_effects(ctx.species_idx) {
        match fx {
            Effect::RisingSteam { offset_y } => {
                if layer == FxLayer::Front {
                    draw_rising_steam(c, ctx, offset_y);
                }
            }
            Effect::SpinningRings { col_hi, col_mid, col_lo, bead_col } => {
                draw_spinning_rings(c, ctx, layer, col_hi, col_mid, col_lo, bead_col);
            }
            Effect::DomeSnow { radius, flakes } => {
                if layer == FxLayer::Front {
                    draw_dome_snow(c, ctx, radius, flakes);
                }
            }
            Effect::GlowingFilament { base_col, hot_col } => {
                draw_glowing_filament(c, ctx, layer, base_col, hot_col);
            }
            Effect::TerrariumFlora => {
                if layer == FxLayer::Front {
                    draw_terrarium_flora(c, ctx);
                }
            }
            Effect::StackCharm => {
                if layer == FxLayer::Front {
                    draw_stack_charm(c, ctx);
                }
            }
            Effect::NoodleChaos => {
                if layer == FxLayer::Front {
                    draw_noodle_chaos(c, ctx);
                }
            }
            Effect::KodamaWisps => {
                if layer == FxLayer::Front {
                    draw_kodama_wisps(c, ctx);
                }
            }
            Effect::KuroFlames => {
                if layer == FxLayer::Front {
                    draw_kuro_flames(c, ctx);
                }
            }
        }
    }
}

/// Compute the live horizontal center of an Umbi vessel/head (tracks curled sleeping poses!).
fn vessel_cx(ctx: &FxContext) -> i32 {
    if ctx.asleep {
        ctx.cx + if ctx.flip { 8 } else { -8 }
    } else {
        ctx.cx
    }
}

fn draw_rising_steam(c: &mut Canvas, ctx: &FxContext, offset_y: i32) {
    if ctx.asleep || ctx.wearing_hat || !matches!(ctx.frame, IDLE | BLINK | SIT) {
        return;
    }
    let ph = (ctx.clock / 14) % 12;
    let wy = ctx.sprite_rect.y0 + offset_y - (ph as i32 / 2);
    let sway = if ph % 4 < 2 { -1 } else { 1 };
    let a = if ph < 8 { 135u32 } else { (12 - ph) * 32 };
    let steam = [255u32, 250, 242];
    for &(dx, dy) in &[(-4 + sway, 0), (-3, -2), (4 - sway, -1), (5, -3)] {
        let px = ctx.cx + dx;
        let py = wy + dy;
        if px >= 0 && px < c.w && py >= 0 && py < c.h {
            c.mix_at(px, py, steam, a);
        }
    }
}

fn draw_spinning_rings(
    c: &mut Canvas,
    ctx: &FxContext,
    layer: FxLayer,
    col_hi: [u32; 3],
    col_mid: [u32; 3],
    col_lo: [u32; 3],
    bead_col: [u32; 3],
) {
    let hx = vessel_cx(ctx);
    let hy = ctx.sprite_rect.y0 + 20;
    let speed = if ctx.asleep {
        0.35f32
    } else if ctx.happy_boost || ctx.lift > 0 {
        1.75
    } else {
        1.0
    };
    let t = (ctx.clock as f32) * 0.032 * speed;

    // 3 interlocking tilted 3D brass rings:
    // (radius, tilt_x, tilt_z, spin_phase, precession_y, has_bead)
    let rings: [(f32, f32, f32, f32, f32, bool); 3] = [
        (25.5, 0.42, 0.16, t * 1.0, t * 0.48, true),
        (22.5, 1.15, -0.78, -t * 1.32 + 1.1, t * 0.36, true),
        (19.0, 0.92, 0.86, t * 1.65 + 2.3, -t * 0.42, false),
    ];

    let outline = [34u32, 24, 46];
    let want_front = layer == FxLayer::Front;

    for &(rad, tilt_x, tilt_z, spin, prec, has_bead) in &rings {
        let (sx, cx_t) = tilt_x.sin_cos();
        let (sz, cz_t) = tilt_z.sin_cos();
        let (sp, cp) = prec.sin_cos();

        let project = |ang: f32| -> (i32, i32, f32) {
            let (sa, ca) = ang.sin_cos();
            // Point on circle in XY plane
            let x0 = rad * ca;
            let y0 = rad * sa;
            // Rotate around X (inclination)
            let y1 = y0 * cx_t;
            let z1 = y0 * sx;
            let x1 = x0;
            // Rotate around Z (cant)
            let x2 = x1 * cz_t - y1 * sz;
            let y2 = x1 * sz + y1 * cz_t;
            let z2 = z1;
            // Precess smoothly around Y so the rings visibly turn in 3D space!
            let x3 = x2 * cp + z2 * sp;
            let z3 = -x2 * sp + z2 * cp;
            let y3 = y2 * 0.92;
            (hx + x3.round() as i32, hy + y3.round() as i32, z3)
        };

        const STEPS: usize = 128;
        for s in 0..STEPS {
            let ang = spin + (s as f32) * std::f32::consts::TAU / STEPS as f32;
            let (px, py, pz) = project(ang);
            if (pz >= 0.0) != want_front {
                continue;
            }
            if px < 1 || px >= c.w - 1 || py < 1 || py >= c.h - 1 {
                continue;
            }
            // Depth-graded metallic gold shading (brighter in front & upper-left!)
            let front_k = ((pz / rad + 1.0) * 0.5).clamp(0.0, 1.0);
            let spec = if px <= hx + 2 && py <= hy { 0.25 } else { 0.0 };
            let col = if front_k + spec > 0.70 {
                col_hi
            } else if front_k > 0.34 {
                col_mid
            } else {
                col_lo
            };
            let alpha = if want_front { 248 } else { 208 };
            c.mix_at(px, py + 1, outline, if want_front { 140 } else { 85 });
            c.mix_at(px, py, col, alpha);
            if want_front {
                c.mix_at(px + 1, py, if front_k > 0.60 { col_hi } else { col_mid }, 175);
            }
        }

        // Orbiting sparkling golden star charm mounted onto the ring!
        if has_bead {
            let (bx, by, bz) = project(spin * 1.4 + 0.6);
            if (bz >= 0.0) == want_front && bx >= 2 && bx < c.w - 2 && by >= 2 && by < c.h - 2 {
                let a_core = if want_front { 255 } else { 190 };
                let a_arm = if want_front { 190 } else { 120 };
                c.mix_at(bx, by, bead_col, a_core);
                c.mix_at(bx - 1, by, col_hi, a_arm);
                c.mix_at(bx + 1, by, col_hi, a_arm);
                c.mix_at(bx, by - 1, col_hi, a_arm);
                c.mix_at(bx, by + 1, col_hi, a_arm);
            }
        }
    }
}

fn draw_dome_snow(c: &mut Canvas, ctx: &FxContext, radius: i32, flakes: u8) {
    let gx = vessel_cx(ctx);
    let gy = ctx.sprite_rect.y0 + 23;
    let r_clip = (radius - 1).max(8);
    let r2_max = r_clip * r_clip;
    // Keep snow strictly above the mahogany collar
    let y_floor = gy + r_clip - 5;

    let t = ctx.clock as f32;
    let speed_mul = if ctx.asleep { 0.42 } else { 1.0 };
    let shake = (ctx.shake_energy.min(100) as f32) / 100.0;

    let count = flakes.clamp(6, 28) as usize;
    for i in 0..count {
        let fi = i as f32;
        let h1 = ((i * 73 + 19) % 97) as f32 / 97.0;
        let h2 = ((i * 41 + 7) % 89) as f32 / 89.0;
        let fall_speed = (0.14 + (i % 4) as f32 * 0.055) * speed_mul;

        let span = (r_clip * 2 - 4) as f32;
        let base_y = (h2 * span + t * fall_speed) % span;
        let mut dy = -r_clip as f32 + 2.0 + base_y;
        let mut dx = (h1 * 2.0 - 1.0) * (r_clip as f32 - 2.0)
            + (t * (0.032 + (i % 3) as f32 * 0.012) + fi * 1.7).sin() * 3.2;

        // Shake flurry: hops, fast walks, and pets swirl the snow upward inside the globe!
        if shake > 0.02 {
            let swirl_ang = t * 0.16 + fi * 0.95;
            let swirl_r = (5.0 + h1 * (r_clip as f32 - 7.0)) * shake;
            dx = dx * (1.0 - shake * 0.55) + swirl_ang.cos() * swirl_r;
            dy = dy * (1.0 - shake * 0.45) - shake * (4.0 + h2 * 7.0) + swirl_ang.sin() * (swirl_r * 0.5);
        }

        let ix = dx.round() as i32;
        let iy = dy.round() as i32;
        let px = gx + ix;
        let py = gy + iy;
        if ix * ix + iy * iy > r2_max || py >= y_floor {
            continue;
        }
        if px < 0 || px >= c.w || py < 0 || py >= c.h {
            continue;
        }
        let foreground = i % 2 == 0;
        let col = if foreground { [254u32, 255, 255] } else { [214u32, 238, 255] };
        let alpha = if foreground { 248 } else { 198 };
        c.mix_at(px, py, col, alpha);
        if foreground && (i % 4 == 0) && (ix + 1) * (ix + 1) + iy * iy <= r2_max && px + 1 < c.w {
            c.mix_at(px + 1, py, col, 185);
            if py + 1 < y_floor {
                c.mix_at(px, py + 1, col, 155);
            }
        }
    }
}

fn draw_glowing_filament(
    c: &mut Canvas,
    ctx: &FxContext,
    layer: FxLayer,
    base_col: [u32; 3],
    hot_col: [u32; 3],
) {
    let hx = vessel_cx(ctx);
    // Upper glowing filament chamber inside the domed Nixie vacuum bulb
    let coil_y = ctx.sprite_rect.y0 + 18;
    let level = nixie_intensity(ctx.clock, ctx.asleep, ctx.happy_boost, ctx.aod_slow);

    if layer == FxLayer::Back {
        // Warm atmospheric amber aura radiating behind the glass bulb
        let aura_r = 22;
        let max_a = ((if ctx.night { 64.0 } else { 26.0 }) * level) as u32;
        if max_a == 0 {
            return;
        }
        let y0 = (coil_y - aura_r).max(0);
        let y1 = (coil_y + aura_r).min(c.h - 1);
        let x0 = (hx - aura_r).max(0);
        let x1 = (hx + aura_r).min(c.w - 1);
        let r2 = aura_r * aura_r;
        for y in y0..=y1 {
            let dy = y - coil_y;
            for x in x0..=x1 {
                let dx = x - hx;
                let d2 = dx * dx + dy * dy;
                if d2 < r2 {
                    let f = ((r2 - d2) * 256 / r2) as u32;
                    let a = (((f * f) >> 8) * max_a) >> 8;
                    if a > 0 {
                        c.mix_at(x, y, base_col, a);
                    }
                }
            }
        }
        return;
    }

    // Front layer:
    // 1. Warm interior glass bloom illuminating the upper vacuum chamber
    let bloom_rx = 14;
    let bloom_ry = 12;
    let bloom_max = (32.0 + level * 105.0) as u32;
    let rx2 = bloom_rx * bloom_rx;
    let ry2 = bloom_ry * bloom_ry;
    let full = rx2 * ry2;
    for y in (coil_y - bloom_ry).max(0)..=(coil_y + bloom_ry).min(c.h - 1) {
        let dy = y - coil_y;
        for x in (hx - bloom_rx).max(0)..=(hx + bloom_rx).min(c.w - 1) {
            let dx = x - hx;
            let d = dx * dx * ry2 + dy * dy * rx2;
            if d < full {
                let f = ((full - d) * 256 / full) as u32;
                let a = (((f * f) >> 8) * bloom_max) >> 8;
                if a > 0 {
                    c.mix_at(x, y, base_col, a);
                }
            }
        }
    }

    // 2. Crisp glowing helical Nixie tungsten coil wire (4 tight glowing loops!)
    let mix_u = (level.clamp(0.0, 1.0) * 256.0) as u32;
    let wire_core = [0, 1, 2].map(|i| {
        let dim = (base_col[i] * 175) >> 8;
        let bright = hot_col[i];
        (dim * (256 - mix_u) + bright * mix_u) >> 8
    });
    let halo_a = (45.0 + level * 155.0) as u32;
    let core_a = (140.0 + level * 115.0).min(255.0) as u32;

    // Smooth helical tungsten coil filament (4 rounded loops + vertical leads down to posts)
    const COIL_STEPS: i32 = 76;
    for s in 0..=COIL_STEPS {
        let u = s as f32 / COIL_STEPS as f32;
        let loops = u * 4.0 * std::f32::consts::TAU;
        let fx = (u * 2.0 - 1.0) * 9.2 - loops.sin() * 1.85;
        let fy = loops.cos() * 3.2 - 0.8;
        let px = hx + fx.round() as i32;
        let py = coil_y + fy.round() as i32;
        if px >= 1 && px < c.w - 1 && py >= 1 && py < c.h - 1 {
            c.mix_at(px - 1, py, base_col, halo_a / 2);
            c.mix_at(px + 1, py, base_col, halo_a / 2);
            c.mix_at(px, py - 1, base_col, halo_a);
            c.mix_at(px, py + 1, base_col, halo_a);
            c.mix_at(px, py, wire_core, core_a);
        }
    }
    // Glowing support lead wires connecting both ends of the coil cleanly down to the electrode posts
    for side in [-1, 1] {
        let lx = hx + side * 9;
        for dy in 1..=6 {
            let py = coil_y + dy;
            if lx >= 1 && lx < c.w - 1 && py >= 1 && py < c.h - 1 {
                let fade = (core_a * (8 - dy as u32)) / 8;
                c.mix_at(lx, py, base_col, fade);
            }
        }
    }
}

fn draw_terrarium_flora(c: &mut Canvas, ctx: &FxContext) {
    let jx = vessel_cx(ctx);
    let jy = ctx.sprite_rect.y0 + 27;

    // 1. Subtle swaying bright fern tips inside the left and right glass arches
    let sway = if ctx.asleep || (ctx.clock / 28).is_multiple_of(2) { 0 } else { 1 };
    let leaf_hi = [132u32, 236, 128];
    let leaf_md = [78u32, 188, 92];
    for &(dx, dy, col) in &[
        (-13 + sway, -9, leaf_hi),
        (-12 + sway, -8, leaf_md),
        (13 - sway, -9, leaf_hi),
        (12 - sway, -8, leaf_md),
        (2 + sway, -11, leaf_hi),
    ] {
        let px = jx + dx;
        let py = jy + dy;
        if px >= 0 && px < c.w && py >= 0 && py < c.h {
            c.mix_at(px, py, col, 210);
        }
    }

    // 2. Drifting tiny luminous forest spore motes inside the jar (extra lively when raining or happy!)
    let n_spores = if ctx.rain || ctx.happy_boost { 6 } else { 4 };
    let t = ctx.clock as i32;
    for i in 0..n_spores {
        let ph = (t / 6 + i * 19) % 24;
        let sx = jx - 12 + ((i * 11 + 5) % 25) + if ph % 6 < 3 { 0 } else { 1 };
        let sy = jy + 6 - (ph * 18 / 24);
        let dx = sx - jx;
        let dy = sy - jy;
        if dx * dx * 256 + dy * dy * 361 <= 18 * 18 * 256 && sx >= 0 && sx < c.w && sy >= 0 && sy < c.h {
            let fade = if ph < 6 { ph as u32 * 34 } else if ph > 18 { (24 - ph) as u32 * 34 } else { 205 };
            let scol = if i % 2 == 0 { [186u32, 255, 198] } else { [255u32, 246, 172] };
            c.mix_at(sx, sy, scol, fade);
        }
    }

    // 3. Occasional sparkling crystal dewdrop glint on the wildflowers/glass
    if (ctx.clock / 22).is_multiple_of(3) {
        let gx = jx - 14;
        let gy = jy - 6;
        if gx >= 1 && gx < c.w - 1 && gy >= 1 && gy < c.h - 1 {
            c.mix_at(gx, gy, [246, 255, 252], 215);
            c.mix_at(gx, gy - 1, [202, 250, 236], 130);
        }
    }
}

fn draw_stack_charm(c: &mut Canvas, ctx: &FxContext) {
    if ctx.asleep {
        return;
    }
    let top_y = ctx.sprite_rect.y0;
    let pastel: [[u32; 3]; 3] = [[255, 118, 168], [255, 206, 76], [78, 218, 172]];
    let n = if ctx.happy_boost || ctx.shake_energy > 15 { 3 } else { 2 };
    for i in 0..n {
        let ph = (ctx.clock / 10 + i as u32 * 11) % 24;
        if ph > 19 {
            continue;
        }
        let side = if i % 2 == 0 { -1 } else { 1 };
        let sx = ctx.cx + side * (15 + (i as i32 * 4)) + if ph % 6 < 3 { 0 } else { side };
        let sy = top_y + 7 - (ph as i32 / 2);
        let a = if ph < 3 { 120 + ph * 45 } else if ph > 15 { (20 - ph) * 55 } else { 245 };
        if sx >= 1 && sx < c.w - 1 && sy >= 1 && sy < c.h - 1 {
            let col = pastel[i % pastel.len()];
            c.mix_at(sx, sy, [255, 254, 248], a);
            c.mix_at(sx - 1, sy, col, a * 4 / 5);
            c.mix_at(sx + 1, sy, col, a * 4 / 5);
            c.mix_at(sx, sy - 1, col, a * 4 / 5);
            c.mix_at(sx, sy + 1, col, a * 4 / 5);
        }
    }
}

fn draw_noodle_chaos(c: &mut Canvas, ctx: &FxContext) {
    if ctx.asleep {
        return;
    }
    // Locate Noodle's manic head (left side when unflipped, right when flipped!)
    let hx = ctx.cx + if ctx.flip { 20 } else { -20 };
    let hy = ctx.sprite_rect.y0 + 7;
    let chaotic = ctx.happy_boost || ctx.shake_energy > 10 || ctx.lift > 0;

    // Periodic erratic gremlin twitch burst even while idling!
    let burst_phase = ctx.clock % 72;
    let active = chaotic || burst_phase < 24;
    if !active {
        return;
    }

    let j = (ctx.clock.wrapping_mul(1103515245) >> 24) as i32;
    let jx = (j % 3) - 1;
    let jy = ((j / 3) % 3) - 1;

    // Comic unhinged shock/energy ticks popping off Noodle's manic forehead!
    let tick_col = if (ctx.clock / 6).is_multiple_of(2) { [255u32, 92, 148] } else { [255u32, 232, 74] };
    let dir = if ctx.flip { 1 } else { -1 };
    let rays: [(i32, i32, i32, i32); 3] = [
        (dir * 9, -8, dir * 13, -12),
        (dir * 2, -11, dir * 3, -15),
        (-dir * 5, -9, -dir * 8, -13),
    ];
    let count = if chaotic { 3 } else { 2 };
    for &(x0, y0, x1, y1) in &rays[..count] {
        let ax = hx + x0 + jx;
        let ay = hy + y0 + jy;
        let bx = hx + x1 + jx;
        let by = hy + y1 + jy;
        for step in 0..=3 {
            let px = ax + (bx - ax) * step / 3;
            let py = ay + (by - ay) * step / 3;
            if px >= 0 && px < c.w && py >= 0 && py < c.h {
                c.mix_at(px, py, tick_col, 230);
            }
        }
    }

    // Extra frantic zig-zag chaos spark when hyped/hopping/petted!
    if chaotic {
        let sx = hx - dir * 9 + jx;
        let sy = hy - 4 - jy;
        for &(dx, dy) in &[(0, 0), (1, -1), (0, -2), (1, -3)] {
            let px = sx + dx;
            let py = sy + dy;
            if px >= 0 && px < c.w && py >= 0 && py < c.h {
                c.mix_at(px, py, [120, 242, 255], 235);
            }
        }
    }
}

fn draw_kodama_wisps(c: &mut Canvas, ctx: &FxContext) {
    let base_y = ctx.feet - ctx.lift;
    let lively = ctx.happy_boost || ctx.shake_energy > 12;
    let wisp_count = if ctx.asleep { 2 } else if lively { 4 } else { 3 };
    let speed = if ctx.aod_slow { 18 } else if lively { 6 } else { 10 };

    // 1. Pale forest-spirit wisps drifting quietly upward around Kodama's cloak & antlers
    for i in 0..wisp_count {
        let ph = (ctx.clock / speed + i as u32 * 13) % 32;
        if ph > 24 {
            continue;
        }
        let side = if i % 2 == 0 { -1 } else { 1 };
        let sway = match (ph / 3) % 4 {
            1 => 1,
            3 => -1,
            _ => 0,
        };
        let wx = ctx.cx + side * (16 + (i % 2) * 5) + sway * side;
        let wy = base_y - 12 - (ph as i32 * 2) + (i % 2) * 6;
        let a = if ph < 4 { 70 + ph * 40 } else if ph > 18 { (25 - ph) * 32 } else { 220 };
        let col = if i % 2 == 0 { [168, 242, 194] } else { [244, 232, 164] };
        if wx >= 1 && wx < c.w - 1 && wy >= 1 && wy < c.h - 1 {
            c.mix_at(wx, wy, [244, 255, 246], a);
            c.mix_at(wx - 1, wy, col, a / 2);
            c.mix_at(wx + 1, wy, col, a / 2);
            c.mix_at(wx, wy + 1, col, a * 2 / 3);
        }
    }

    // 2. Single crisp crimson maple petal fluttering gently down from the right antler
    if !ctx.asleep {
        let leaf_ph = (ctx.clock / if ctx.aod_slow { 16 } else { 8 }) % 56;
        if leaf_ph < 28 {
            let dir = if ctx.flip { -1 } else { 1 };
            let sway = ((leaf_ph as f32 * 0.45).sin() * 3.5) as i32;
            let lx = ctx.cx + dir * 20 + sway;
            let ly = ctx.sprite_rect.y0 + 10 + (leaf_ph as i32 * 3) / 2;
            let a = if leaf_ph > 22 { (28 - leaf_ph) * 38 } else { 225 };
            if lx >= 1 && lx < c.w - 1 && ly >= 1 && ly < c.h - 1 && ly < base_y + 2 {
                c.mix_at(lx, ly, [234, 82, 80], a);
                c.mix_at(lx + 1, ly, [186, 44, 56], a * 4 / 5);
                c.mix_at(lx, ly + 1, [148, 34, 48], a * 2 / 3);
            }
        }
    }
}

fn draw_kuro_flames(c: &mut Canvas, ctx: &FxContext) {
    let base_y = ctx.feet - ctx.lift;
    let lively = ctx.happy_boost || ctx.shake_energy > 12;
    let speed = if ctx.aod_slow { 14 } else if lively { 4 } else { 7 };
    let count = if ctx.asleep { 2 } else if lively { 5 } else { 4 };
    let dir = if ctx.flip { -1 } else { 1 };

    // Flickering icy-cyan will-o'-the-wisp soul embers rising from Kuro's ruff & flame tail!
    for i in 0..count {
        let ph = (ctx.clock / speed + i as u32 * 9) % 24;
        if ph > 18 {
            continue;
        }
        let from_tail = i % 2 == 1;
        let anchor_x = if ctx.asleep {
            ctx.cx + dir * 16
        } else if from_tail {
            ctx.cx + dir * 22
        } else {
            ctx.cx + if i == 0 { -16 } else { 15 }
        };
        let anchor_y = if ctx.asleep {
            base_y - 10
        } else if from_tail {
            base_y - 18
        } else {
            base_y - 22
        };
        let jitter = match (ph + i as u32) % 4 {
            1 => 1,
            3 => -1,
            _ => 0,
        };
        let fx = anchor_x + jitter;
        let fy = anchor_y - (ph as i32 * 3) / 2;
        let a = if ph < 3 { 120 + ph * 45 } else if ph > 13 { (19 - ph) * 42 } else { 235 };
        if fx >= 1 && fx < c.w - 1 && fy >= 1 && fy < c.h - 1 {
            c.mix_at(fx, fy, [226, 252, 255], a);
            c.mix_at(fx, fy - 1, [112, 228, 255], a * 3 / 4);
            c.mix_at(fx - 1, fy, [58, 174, 228], a / 2);
            c.mix_at(fx + 1, fy, [58, 174, 228], a / 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nixie_intensity_modulates_across_awake_happy_and_sleep() {
        let sleep_v = nixie_intensity(10, true, false, false);
        let happy_v = nixie_intensity(10, false, true, false);
        assert!(sleep_v < 0.45, "sleeping Nixie should dim to cozy ember, got {sleep_v}");
        assert!(happy_v > 0.85, "happy Nixie should surge brightly, got {happy_v}");

        let mut min_v = 1.0f32;
        let mut max_v = 0.0f32;
        for c in 0..300 {
            let v = nixie_intensity(c, false, false, false);
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        assert!(max_v - min_v > 0.35, "awake Nixie filament must visibly modulate intensity ({min_v}..{max_v})");
    }

    #[test]
    fn all_four_umbi_fx_render_back_and_front_cleanly() {
        for sp in [21usize, 22, 23, 24, 25, 26, 27, 28] {
            let mut canvas = Canvas::new(120, 120);
            let ctx = FxContext {
                species_idx: sp,
                sprite_rect: Rect::new(36, 20, 48, 60),
                cx: 60,
                feet: 80,
                lift: 0,
                frame: IDLE,
                flip: false,
                asleep: false,
                happy_boost: true,
                shake_energy: 80,
                clock: 42,
                night: true,
                rain: true,
                aod_slow: false,
                wearing_hat: false,
            };
            draw_layer(&mut canvas, &ctx, FxLayer::Back);
            draw_layer(&mut canvas, &ctx, FxLayer::Front);
            assert!(
                canvas.px.iter().any(|&p| p != 0),
                "species {sp} FX should render visible pixels"
            );
        }
    }
}
