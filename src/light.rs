//! Next-generation pseudo-3D room light engine in 32-bit color (`240x560` room,
//! `240x240` core at `y = CORE_Y..CORE_Y+240`).
//!
//! Features:
//! - Exact per-theme window glass bitmasks (`THEME_PANES[theme]`) so clouds,
//!   moon, sun, stars, rain, snow, and light beams sit strictly behind every
//!   room's mullions, shoji lattice, ivy, and curtains.
//! - Window parallel light (`Beam`): soft-edged sun/moon floor patches (with
//!   5-tap anti-aliased edge feathering) and accurate pet shadows.
//! - Bilinearly-filtered, depth-attenuated 32-sample volumetric god rays
//!   (`Volume`) smoothed with a 3x3 Gaussian kernel.
//! - 5-sample weighted soft-penumbra bedside lamp shadows (`draw_lamp_shadow`)
//!   casting onto both the floor and back wall (shadow puppets).
//! - Fast radial point-light bounce (`draw_point_spill`) for fireflies,
//!   bioluminescent pets (Lantern, Jelly, Spirit), and glowing room props.

use crate::assets::{CORE_Y, ROOM_H, ROOM_W};
use crate::color::{Canvas, Rect, alpha, blend, mix, unpack};

pub struct SkySprite {
    pub w: i32,
    pub h: i32,
    pub px: &'static [u32],
}

impl SkySprite {
    #[inline(always)]
    pub fn alpha_at(&self, i: i32, j: i32, flip: bool) -> u8 {
        if i < 0 || j < 0 || i >= self.w || j >= self.h {
            return 0;
        }
        let i = if flip { self.w - 1 - i } else { i };
        alpha(self.px[(j * self.w + i) as usize]) as u8
    }

    /// Draw strictly behind `theme`'s window glass panes, passing each color through `tint`.
    pub fn draw(
        &self,
        c: &mut Canvas,
        theme: usize,
        x: i32,
        y: i32,
        flip: bool,
        tint: impl Fn(u32, i32, i32) -> Option<u32>,
    ) {
        let xa = x.max(0);
        let xb = (x + self.w).min(c.w);
        let ya = y.max(0);
        let yb = (y + self.h).min(c.h);
        for py in ya..yb {
            let row = c.row_mut(py);
            for px in xa..xb {
                let a = self.alpha_at(px - x, py - y, flip) as u32;
                if a == 0 || !glass(theme, px, py) {
                    continue;
                }
                let i = if flip { self.w - 1 - (px - x) } else { px - x };
                let Some(col) = tint(self.px[((py - y) * self.w + i) as usize], px, py) else { continue };
                let p = &mut row[px as usize];
                *p = if a >= 255 { col | 0xFF00_0000 } else { mix(*p, unpack(col), a) };
            }
        }
    }
}

include!(concat!(env!("OUT_DIR"), "/light.rs"));

/// Screen row where the floor meets the back wall in 240x560 space.
pub const WALL_BASE: i32 = CORE_Y + 165;
/// Depth of the extended bottom floor row.
const Z_FRONT: i32 = 2 * (ROOM_H - 1 - WALL_BASE);

#[inline(always)]
pub fn depth(y: i32) -> i32 {
    2 * (y - WALL_BASE)
}

#[inline(always)]
pub fn pane_mask(theme: usize) -> &'static PaneMask {
    &THEME_PANES[theme % THEME_PANES.len()]
}

#[inline(always)]
pub fn window_rect(theme: usize) -> Rect {
    let m = pane_mask(theme);
    Rect::new(m.x0, m.y0, m.w, m.h)
}

#[inline(always)]
pub fn glass(theme: usize, x: i32, y: i32) -> bool {
    let m = pane_mask(theme);
    let (i, j) = (x - m.x0, y - m.y0);
    i >= 0 && i < m.w && j >= 0 && j < m.h && ((m.rows[j as usize] >> (127 - i)) & 1 != 0)
}

/// Soft 5-tap glass transmission (0..=256) for silky feathered window patch edges!
#[inline(always)]
fn glass_soft(theme: usize, x: i32, y: i32) -> u32 {
    let c = glass(theme, x, y) as u32;
    let n = glass(theme, x - 1, y) as u32
        + glass(theme, x + 1, y) as u32
        + glass(theme, x, y - 1) as u32
        + glass(theme, x, y + 1) as u32;
    (c * 4 + n) * 32 // 0..=256
}

pub trait Caster {
    fn rect(&self) -> Rect;
    fn feet(&self) -> i32;
    fn hit(&self, x: i32, y: i32) -> bool;
}

#[inline(always)]
fn inside_y(r: &Rect, y: i32) -> bool {
    y >= r.y0 && y < r.y0 + r.h
}

// ---- window light -----------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Beam {
    pub kx: i32,
    pub ky: i32,
}

impl Beam {
    #[inline(always)]
    pub fn lit(&self, theme: usize, x: i32, h: i32, z: i32) -> bool {
        glass(theme, x - ((self.kx * z) >> 8), WALL_BASE - h - ((self.ky * z) >> 8))
    }

    pub fn patch(&self, theme: usize) -> Option<Rect> {
        let m = pane_mask(theme);
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for (wx, wy) in [
            (m.x0, m.y0),
            (m.x0 + m.w, m.y0),
            (m.x0, m.y0 + m.h),
            (m.x0 + m.w, m.y0 + m.h),
        ] {
            let z = (WALL_BASE - wy) * 256 / self.ky;
            let (x, y) = (wx + ((self.kx * z) >> 8), WALL_BASE + z / 2);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        Rect::from_edges((x0 - 3).max(0), (y0 - 3).max(WALL_BASE), (x1 + 3).min(ROOM_W - 1), (y1 + 3).min(ROOM_H - 1))
    }

    /// Draw soft-feathered window light patch on the floor with one shadow caster.
    pub fn draw_patch<C: Caster>(
        &self,
        c: &mut Canvas,
        theme: usize,
        caster: &C,
        apply: impl Fn(u32, i32, i32, u32) -> u32,
    ) {
        let casters: [&dyn Caster; 1] = [caster];
        self.draw_patch_many(c, theme, &casters, apply);
    }

    /// Draw soft-feathered window light patch on the floor with multiple casters
    /// (e.g. local pet + visiting playdate friend), with distance attenuation.
    pub fn draw_patch_many(
        &self,
        c: &mut Canvas,
        theme: usize,
        casters: &[&dyn Caster],
        apply: impl Fn(u32, i32, i32, u32) -> u32,
    ) {
        let Some(p) = self.patch(theme) else { return };
        let m = pane_mask(theme);
        let xa = p.x0.max(0);
        let xb = (p.x0 + p.w).min(c.w);
        let ya = p.y0.max(WALL_BASE).max(0);
        let yb = (p.y0 + p.h).min(c.h);
        let mut caster_meta: [(Rect, i32, i32); 4] = [(Rect::new(0, 0, 0, 0), 0, 0); 4];
        let n_casters = casters.len().min(caster_meta.len());
        for i in 0..n_casters {
            let r = casters[i].rect();
            let feet = casters[i].feet();
            caster_meta[i] = (r, feet, depth(feet));
        }
        for y in ya..yb {
            let z = depth(y);
            let wy = WALL_BASE - ((self.ky * z) >> 8);
            if wy < m.y0 - 1 || wy > m.y0 + m.h {
                continue;
            }
            let shift = (self.kx * z) >> 8;
            let depth_k = (256 - ((z * 64) / Z_FRONT.max(1)).min(72)) as u32;
            let mut active_blocks: [(usize, i32, i32); 4] = [(0, 0, 0); 4];
            let mut n_blocks = 0usize;
            for (i, &(cr, feet, zp)) in caster_meta.iter().enumerate().take(n_casters) {
                if z > zp {
                    let cy = feet - ((self.ky * (z - zp)) >> 8);
                    if inside_y(&cr, cy) {
                        active_blocks[n_blocks] = (i, cy, (self.kx * (z - zp)) >> 8);
                        n_blocks += 1;
                    }
                }
            }
            let row = c.row_mut(y);
            for x in xa..xb {
                let g = glass_soft(theme, x - shift, wy);
                if g == 0 {
                    continue;
                }
                let mut shadow_cov = 0u32;
                for &(ci, cy, side) in &active_blocks[..n_blocks] {
                    let sx = x - side;
                    let caster = casters[ci];
                    let hits = caster.hit(sx, cy) as u32 * 2
                        + caster.hit(sx - 1, cy) as u32
                        + caster.hit(sx + 1, cy) as u32;
                    shadow_cov = (shadow_cov + hits * 64).min(256);
                    if shadow_cov >= 256 {
                        break;
                    }
                }
                if shadow_cov >= 256 {
                    continue;
                }
                let weight = (((g * (256 - shadow_cov)) >> 8) * depth_k) >> 8;
                if weight > 0 {
                    let px = &mut row[x as usize];
                    *px = apply(*px, x, y, weight);
                }
            }
        }
    }
}

pub fn beam_box(theme: usize, b: Beam) -> Rect {
    let win = window_rect(theme);
    match b.patch(theme) {
        Some(p) => win.union(p),
        None => win,
    }
}

// ---- bilinear Gaussian-smoothed volumetric god rays -------------------------

const CELLS_W: i32 = ROOM_W / 2;
const CELLS_H: i32 = ROOM_H / 2;
const SAMPLES: i32 = 32;
const FULL: i32 = 1600;

/// Owned god-ray volume: 32 depth-attenuated ray samples + 3x3 Gaussian blur +
/// bilinear sampling for silky ethereal sunbeams & moonbeams.
pub struct Volume {
    baked: Option<(usize, Beam)>,
    air: Vec<u8>,
    spans: Vec<(u8, u8)>,
}

impl Default for Volume {
    fn default() -> Self {
        Self::new()
    }
}

impl Volume {
    pub fn new() -> Self {
        Volume {
            baked: None,
            air: vec![0; (CELLS_W * CELLS_H) as usize],
            spans: vec![(0, 0); CELLS_H as usize],
        }
    }

    pub fn bake_for(&mut self, theme: usize, b: Beam) {
        if self.baked == Some((theme, b)) {
            return;
        }
        self.baked = Some((theme, b));
        let mut raw = vec![0u8; (CELLS_W * CELLS_H) as usize];
        self.air.fill(0);
        self.spans.fill((0, 0));

        let within = beam_box(theme, b);
        let c0 = (within.x0 / 2 - 1).max(0);
        let c1 = ((within.x0 + within.w + 1) / 2 + 1).min(CELLS_W);
        let r0 = (within.y0 / 2 - 1).max(0);
        let r1 = ((within.y0 + within.h + 1) / 2 + 1).min(CELLS_H);

        for cy in r0..r1 {
            let y = cy * 2 + 1;
            for cx in c0..c1 {
                let x = cx * 2 + 1;
                let mut accum = 0i32;
                for k in 1..=SAMPLES {
                    let z = k * Z_FRONT / SAMPLES;
                    let h = WALL_BASE + z / 2 - y;
                    if h >= 0 && b.lit(theme, x, h, z) {
                        let atten = 256 - (k * 150 / SAMPLES);
                        accum += atten;
                    }
                }
                if accum > 0 {
                    raw[(cy * CELLS_W + cx) as usize] = (accum * 255 / FULL).min(255) as u8;
                }
            }
        }

        // 1-pass 3x3 Gaussian-weighted blur `[1,2,1; 2,4,2; 1,2,1] / 16` for buttery soft shafts!
        let br0 = r0.max(1);
        let br1 = r1.min(CELLS_H - 1);
        let bc0 = c0.max(1);
        let bc1 = c1.min(CELLS_W - 1);
        for cy in br0..br1 {
            let mut span = (u8::MAX, 0u8);
            let row_u = ((cy - 1) * CELLS_W) as usize;
            let row_m = (cy * CELLS_W) as usize;
            let row_d = ((cy + 1) * CELLS_W) as usize;
            for cx in bc0..bc1 {
                let x = cx as usize;
                let sum = raw[row_u + x - 1] as u32
                    + raw[row_u + x] as u32 * 2
                    + raw[row_u + x + 1] as u32
                    + raw[row_m + x - 1] as u32 * 2
                    + raw[row_m + x] as u32 * 4
                    + raw[row_m + x + 1] as u32 * 2
                    + raw[row_d + x - 1] as u32
                    + raw[row_d + x] as u32 * 2
                    + raw[row_d + x + 1] as u32;
                let v = (sum >> 4) as u8;
                self.air[row_m + x] = v;
                if v > 0 {
                    span = (span.0.min(cx as u8), (cx as u8).saturating_add(1));
                }
            }
            if span.1 > 0 {
                self.spans[cy as usize] = span;
            }
        }
    }

    pub fn draw(&self, c: &mut Canvas, colour: [u32; 3], strength: u32, on: Option<&dyn Fn(i32, i32) -> bool>) {
        if self.baked.is_none() || strength == 0 {
            return;
        }
        let max_cy = (CELLS_H - 2) as usize;
        let max_cx = (CELLS_W - 2) as usize;
        for y in 0..c.h {
            let cy = ((y >> 1) as usize).min(max_cy);
            let fy = (y & 1) as u32;
            let (s0a, s1a) = self.spans[cy];
            let (s0b, s1b) = self.spans[cy + 1];
            let s0 = s0a.min(s0b);
            let s1 = s1a.max(s1b);
            if s1 == 0 {
                continue;
            }
            let xa = (s0 as i32 * 2).max(0);
            let xb = (s1 as i32 * 2 + 2).min(c.w);
            if xa >= xb {
                continue;
            }
            let r0 = &self.air[cy * CELLS_W as usize..][..CELLS_W as usize];
            let r1 = &self.air[(cy + 1) * CELLS_W as usize..][..CELLS_W as usize];
            let row = c.row_mut(y);
            for x in xa..xb {
                let cx = ((x >> 1) as usize).min(max_cx);
                let fx = (x & 1) as u32;
                let top = r0[cx] as u32 * (2 - fx) + r0[cx + 1] as u32 * fx;
                let bot = r1[cx] as u32 * (2 - fx) + r1[cx + 1] as u32 * fx;
                let v = (top * (2 - fy) + bot * fy) >> 2;
                if v == 0 || on.is_some_and(|on| !on(x, y)) {
                    continue;
                }
                let p = &mut row[x as usize];
                *p = mix(*p, colour, (v * strength) >> 8);
            }
        }
    }
}

// ---- bedside lamp 5-tap soft-penumbra point light ---------------------------

pub const LAMP_X: i32 = 191;
pub const LAMP_Y: i32 = CORE_Y + 145;
pub const LAMP_FOOT: i32 = CORE_Y + 178;
const LZ: i32 = 2 * (LAMP_FOOT - WALL_BASE);
const LH: i32 = LAMP_FOOT - LAMP_Y;
const BULB_HALF: i32 = 6;

/// 5 bell-weighted horizontal samples across the warm lampshade (sum = 9).
const BULB_TAPS: [(i32, u32); 5] = [(-5, 1), (-2, 2), (0, 3), (2, 2), (5, 1)];

pub fn lamp_shadow(r: Rect, feet: i32) -> Option<Rect> {
    let zp = depth(feet);
    let s = if zp > LZ {
        let zb = depth(ROOM_H - 1);
        let s = ((zb - zp) << 16) / (zb - LZ);
        let away = |x: i32| ((x << 16) - s * LAMP_X) / ((1 << 16) - s).max(1);
        let (a, b) = (away(r.x0 - BULB_HALF), away(r.x0 + r.w + BULB_HALF));
        Rect::from_edges(
            r.x0.min(a).min(b).max(0),
            (feet - 1).max(CORE_Y + 36),
            (r.x0 + r.w).max(a).max(b).min(ROOM_W - 1),
            ROOM_H - 1,
        )?
    } else if zp < LZ {
        let s = (zp << 16) / LZ;
        let k = (1 << 16) - s;
        let out = |x: i32| ((x << 16) - s * LAMP_X) / k;
        let up = |h: i32| ((h << 16) - s * LH) / k;
        let (a, b) = (out(r.x0 - BULB_HALF), out(r.x0 + r.w + BULB_HALF));
        let top = WALL_BASE - up(feet - r.y0);
        Rect::from_edges(
            r.x0.min(a).max(0),
            (top - 1).max(CORE_Y + 36),
            (r.x0 + r.w).max(b).min(ROOM_W - 1),
            (feet + 1).min(ROOM_H - 1),
        )?
    } else {
        return None;
    };
    Some(s)
}

pub fn draw_lamp_shadow<C: Caster>(c: &mut Canvas, caster: &C, shade_fn: impl Fn(u32, i32, i32, u32) -> u32) {
    let casters: [&dyn Caster; 1] = [caster];
    draw_lamp_shadow_many(c, &casters, shade_fn);
}

pub fn draw_lamp_shadow_many(
    c: &mut Canvas,
    casters: &[&dyn Caster],
    shade_fn: impl Fn(u32, i32, i32, u32) -> u32,
) {
    if casters.is_empty() {
        return;
    }
    let mut union_rect: Option<Rect> = None;
    let mut meta: [(Rect, i32, i32); 4] = [(Rect::new(0, 0, 0, 0), 0, 0); 4];
    let n = casters.len().min(meta.len());
    for i in 0..n {
        let cr = casters[i].rect();
        let feet = casters[i].feet();
        meta[i] = (cr, feet, depth(feet));
        if let Some(sr) = lamp_shadow(cr, feet) {
            union_rect = Some(match union_rect {
                Some(u) => u.union(sr),
                None => sr,
            });
        }
    }
    let Some(r) = union_rect else { return };
    let xa = r.x0.max(0);
    let xb = (r.x0 + r.w).min(c.w);
    let ya = r.y0.max(0);
    let yb = (r.y0 + r.h).min(c.h);

    for y in ya..yb {
        let mut active: [(usize, i32, i32); 4] = [(0, 0, 0); 4];
        let mut n_act = 0usize;
        for (i, &(cr, feet, zp)) in meta.iter().enumerate().take(n) {
            let (s, h) = if y >= WALL_BASE {
                let (a, b) = (depth(y) - zp, depth(y) - LZ);
                if a == 0 || (a > 0) != (b > 0) || a.abs() >= b.abs() {
                    continue;
                }
                let s = (a << 16) / b;
                (s, (s * LH) >> 16)
            } else {
                if zp >= LZ {
                    continue;
                }
                let s = (zp << 16) / LZ;
                let wh = WALL_BASE - y;
                (s, wh + ((s * (LH - wh)) >> 16))
            };
            let cy = feet - h;
            if inside_y(&cr, cy) {
                active[n_act] = (i, s, cy);
                n_act += 1;
            }
        }
        if n_act == 0 {
            continue;
        }
        let row = c.row_mut(y);
        for x in xa..xb {
            let mut acc = 0u32;
            for &(off, w) in &BULB_TAPS {
                let mut hit_any = false;
                for &(ci, s, cy) in &active[..n_act] {
                    if casters[ci].hit(x + ((s * (LAMP_X + off - x)) >> 16), cy) {
                        hit_any = true;
                        break;
                    }
                }
                if hit_any {
                    acc += w;
                }
            }
            if acc > 0 {
                let k = (acc * 256 / 9).min(256);
                let p = &mut row[x as usize];
                *p = shade_fn(*p, x, y, k);
            }
        }
    }
}

// ---- radial point-light floor/wall spill ------------------------------------

/// Soft elliptical radial light spill (for fireflies on the floor, Lantern/Jelly
/// bioluminescence, and glowing room props like the Crystal Orb).
pub fn draw_point_spill(c: &mut Canvas, cx: i32, cy: i32, rx: i32, ry: i32, colour: [u32; 3], max_alpha: u32) {
    if rx <= 0 || ry <= 0 || max_alpha == 0 {
        return;
    }
    let y0 = (cy - ry).max(0);
    let y1 = (cy + ry).min(c.h - 1);
    let x0 = (cx - rx).max(0);
    let x1 = (cx + rx).min(c.w - 1);
    let rx2 = (rx * rx) as i64;
    let ry2 = (ry * ry) as i64;
    let full = rx2 * ry2;
    for y in y0..=y1 {
        let dy = (y - cy) as i64;
        let dy_term = dy * dy * rx2;
        let row = c.row_mut(y);
        for x in x0..=x1 {
            let dx = (x - cx) as i64;
            let d = dx * dx * ry2 + dy_term;
            if d < full {
                let f = ((full - d) * 256 / full) as u32;
                let a = (((f * f) >> 8) * max_alpha) >> 8;
                if a > 0 {
                    row[x as usize] = mix(row[x as usize], colour, a);
                }
            }
        }
    }
}

// ---- moon -------------------------------------------------------------------

const HALO: i32 = 18;

/// Compute astronomical lunar phase in `0..=255` from Unix timestamp seconds:
/// `0` = New Moon, `64` = First Quarter, `128` = Full Moon, `192` = Last Quarter.
pub fn lunar_phase_256(unix_secs: u64) -> u8 {
    // Reference known New Moon: 2000-01-06 18:14 UTC = 947182440
    const REF_NEW_MOON: f64 = 947_182_440.0;
    const SYNODIC_SECS: f64 = 29.530_588_853 * 86_400.0;
    let elapsed = (unix_secs as f64 - REF_NEW_MOON).rem_euclid(SYNODIC_SECS);
    ((elapsed / SYNODIC_SECS) * 256.0) as u8
}

pub fn draw_moon(c: &mut Canvas, theme: usize, cx: i32, cy: i32, on: impl Fn(i32, i32) -> bool) {
    draw_moon_phased(c, theme, cx, cy, 128, on);
}

/// Draw the moon behind window glass with a gentle atmospheric halo and real
/// lunar phase terminator shading (`phase`: 0=new, 128=full, 255=waning sliver).
pub fn draw_moon_phased(
    c: &mut Canvas,
    theme: usize,
    cx: i32,
    cy: i32,
    phase: u8,
    on: impl Fn(i32, i32) -> bool,
) {
    // Illumination fraction (0.25..=1.0) so even near New Moon a delicate silver crescent glows.
    let angle = (phase as f64) * std::f64::consts::TAU / 256.0;
    let illum = (1.0 - angle.cos()) * 0.5;
    let halo_str = (36.0 + illum * 62.0) as u32;

    let y0 = (cy - HALO).max(0);
    let y1 = (cy + HALO).min(c.h - 1);
    let x0 = (cx - HALO).max(0);
    let x1 = (cx + HALO).min(c.w - 1);
    for y in y0..=y1 {
        let row = c.row_mut(y);
        for x in x0..=x1 {
            let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
            if d2 < HALO * HALO && glass(theme, x, y) && on(x, y) {
                let p = &mut row[x as usize];
                let f = ((HALO * HALO - d2) * 256 / (HALO * HALO)) as u32;
                let a = (((f * f) >> 8) * halo_str) >> 8;
                *p = mix(*p, [196, 214, 255], a);
            }
        }
    }

    let rad = (MOON.w.max(MOON.h) as f64) * 0.48;
    let waxing = phase < 128;
    let term_x = angle.cos(); // +1 at new moon, 0 at quarter, -1 at full moon
    let sky_dim = [38u32, 44, 78];

    MOON.draw(c, theme, cx - MOON.w / 2, cy - MOON.h / 2, false, |col, x, y| {
        if !on(x, y) {
            return None;
        }
        let dx = (x - cx) as f64 / rad;
        let dy = (y - cy) as f64 / rad;
        let r2 = dx * dx + dy * dy;
        if r2 <= 1.05 {
            let z = (1.0 - dy * dy).max(0.0).sqrt();
            // Signed horizontal coordinate of the sunlit terminator on the sphere
            let lit = if waxing {
                dx >= term_x * z - 0.12
            } else {
                dx <= -term_x * z + 0.12
            };
            if !lit {
                // Soft earthshine on the dark side of the lunar disc
                return Some(mix(col, sky_dim, 188));
            }
        }
        Some(col)
    });
}

pub fn blend_shadow(a: u32, b: u32, k: u32) -> u32 {
    blend(a, b, k)
}
