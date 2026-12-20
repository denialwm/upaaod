//! 32-bit ARGB8888/XRGB8888 color math (`0xAARRGGBB`, little-endian bytes
//! `[B, G, R, A]` matching Wayland `WL_SHM_FORMAT_XRGB8888`) and a crisp
//! software pixel-art canvas.

/// Pack opaque RGB into `0xFFRRGGBB`.
#[inline(always)]
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    0xFF00_0000 | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

/// Pack ARGB into `0xAARRGGBB`.
#[inline(always)]
pub const fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[inline(always)]
pub const fn unpack(c: u32) -> [u32; 3] {
    [(c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF]
}

#[inline(always)]
pub const fn alpha(c: u32) -> u32 {
    (c >> 24) & 0xFF
}

#[inline(always)]
pub const fn pack(p: [u32; 3]) -> u32 {
    let r = if p[0] > 255 { 255 } else { p[0] };
    let g = if p[1] > 255 { 255 } else { p[1] };
    let b = if p[2] > 255 { 255 } else { p[2] };
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

/// Scale every RGB channel by `k / 256`.
#[inline(always)]
pub const fn shade(c: u32, k: u32) -> u32 {
    let p = unpack(c);
    pack([(p[0] * k) >> 8, (p[1] * k) >> 8, (p[2] * k) >> 8])
}

/// Scale each RGB channel independently by `k[i] / 256`.
#[inline(always)]
pub const fn tint(c: u32, k: [u32; 3]) -> u32 {
    let p = unpack(c);
    pack([(p[0] * k[0]) >> 8, (p[1] * k[1]) >> 8, (p[2] * k[2]) >> 8])
}

/// Boost every channel of `c` by `(256 + k[i]) / 256`.
#[inline(always)]
pub const fn boost(c: u32, k: [u32; 3]) -> u32 {
    let p = unpack(c);
    pack([p[0] + ((p[0] * k[0]) >> 8), p[1] + ((p[1] * k[1]) >> 8), p[2] + ((p[2] * k[2]) >> 8)])
}

/// Move `c` towards RGB `to` by `a / 256`.
#[inline(always)]
pub const fn mix(c: u32, to: [u32; 3], a: u32) -> u32 {
    let a = if a > 256 { 256 } else { a };
    let inv = 256 - a;
    let p = unpack(c);
    pack([(p[0] * inv + to[0] * a) >> 8, (p[1] * inv + to[1] * a) >> 8, (p[2] * inv + to[2] * a) >> 8])
}

/// Blend two opaque colors: `a` towards `b` by `k / 256`.
#[inline(always)]
pub const fn blend(a: u32, b: u32, k: u32) -> u32 {
    if k >= 256 {
        return b | 0xFF00_0000;
    }
    if k == 0 {
        return a;
    }
    mix(a, unpack(b), k)
}

/// Alpha-blend `src` (`0xAARRGGBB`) over opaque `dst`.
#[inline(always)]
pub const fn over(dst: u32, src: u32) -> u32 {
    let a = alpha(src);
    if a == 0 {
        return dst;
    }
    if a >= 255 {
        return src | 0xFF00_0000;
    }
    mix(dst, unpack(src), a + (a >> 7))
}

/// Five-eighths brightness for icons over the night room.
#[inline(always)]
pub const fn night(c: u32) -> u32 {
    shade(c, 165)
}

/// Integer axis-aligned rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x0: i32, y0: i32, w: i32, h: i32) -> Self {
        Rect { x0, y0, w, h }
    }

    pub fn from_edges(x0: i32, y0: i32, x1: i32, y1: i32) -> Option<Self> {
        (x0 <= x1 && y0 <= y1).then_some(Rect { x0, y0, w: x1 - x0 + 1, h: y1 - y0 + 1 })
    }

    #[inline(always)]
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && x < self.x0 + self.w && y >= self.y0 && y < self.y0 + self.h
    }

    pub fn union(self, o: Rect) -> Rect {
        let x0 = self.x0.min(o.x0);
        let y0 = self.y0.min(o.y0);
        let x1 = (self.x0 + self.w).max(o.x0 + o.w);
        let y1 = (self.y0 + self.h).max(o.y0 + o.h);
        Rect { x0, y0, w: x1 - x0, h: y1 - y0 }
    }
}

/// A 2D XRGB8888 pixel buffer we draw the room, pet, effects, and HUD into.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas { w, h, px: vec![0xFF00_0000; (w * h) as usize] }
    }

    #[inline(always)]
    pub fn row(&self, y: i32) -> &[u32] {
        let start = (y * self.w) as usize;
        &self.px[start..start + self.w as usize]
    }

    #[inline(always)]
    pub fn row_mut(&mut self, y: i32) -> &mut [u32] {
        let start = (y * self.w) as usize;
        &mut self.px[start..start + self.w as usize]
    }

    #[inline(always)]
    pub fn put(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            let idx = (y * self.w + x) as usize;
            self.px[idx] = over(self.px[idx], c);
        }
    }

    #[inline(always)]
    pub fn put_opaque(&mut self, x: i32, y: i32, c: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            self.px[(y * self.w + x) as usize] = c | 0xFF00_0000;
        }
    }

    #[inline(always)]
    pub fn mix_at(&mut self, x: i32, y: i32, to: [u32; 3], a: u32) {
        if x >= 0 && y >= 0 && x < self.w && y < self.h {
            let idx = (y * self.w + x) as usize;
            self.px[idx] = mix(self.px[idx], to, a);
        }
    }

    #[allow(dead_code)]
    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: u32) {
        if w <= 0 || h <= 0 || alpha(c) == 0 {
            return;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.w);
        let y1 = (y + h).min(self.h);
        let opaque = alpha(c) >= 255;
        for py in y0..y1 {
            let row = self.row_mut(py);
            if opaque {
                row[x0 as usize..x1 as usize].fill(c | 0xFF00_0000);
            } else {
                for px in &mut row[x0 as usize..x1 as usize] {
                    *px = over(*px, c);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn fill_round_rect(&mut self, x: i32, y: i32, w: i32, h: i32, r: i32, fill: u32, border: Option<u32>) {
        if w <= 0 || h <= 0 {
            return;
        }
        let r = r.min((w - 1) / 2).min((h - 1) / 2).max(0);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(self.w);
        let y1 = (y + h).min(self.h);
        let rx0 = x + r;
        let rx1 = x + w - 1 - r;
        let ry0 = y + r;
        let ry1 = y + h - 1 - r;
        let r2 = r * r;
        let inside = |px: i32, py: i32| -> bool {
            if px < x || px >= x + w || py < y || py >= y + h {
                return false;
            }
            let cx = px.clamp(rx0, rx1);
            let cy = py.clamp(ry0, ry1);
            let dx = px - cx;
            let dy = py - cy;
            dx * dx + dy * dy <= r2
        };
        for py in y0..y1 {
            let row = self.row_mut(py);
            for px in x0..x1 {
                if !inside(px, py) {
                    continue;
                }
                let on_edge = border.is_some()
                    && (!inside(px - 1, py) || !inside(px + 1, py) || !inside(px, py - 1) || !inside(px, py + 1));
                let c = if on_edge { border.unwrap() } else { fill };
                if alpha(c) > 0 {
                    row[px as usize] = over(row[px as usize], c);
                }
            }
        }
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, r: i32, c: u32) {
        if r <= 0 || alpha(c) == 0 {
            return;
        }
        let r2 = r * r;
        let y0 = (cy - r).max(0);
        let y1 = (cy + r).min(self.h - 1);
        let x0 = (cx - r).max(0);
        let x1 = (cx + r).min(self.w - 1);
        for py in y0..=y1 {
            let dy = py - cy;
            let row = self.row_mut(py);
            for px in x0..=x1 {
                let dx = px - cx;
                if dx * dx + dy * dy <= r2 {
                    row[px as usize] = over(row[px as usize], c);
                }
            }
        }
    }

    /// Bresenham line for crisp pixel clock hands and sparkles.
    pub fn draw_line(&mut self, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: u32) {
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.put(x0, y0, c);
            if x0 == x1 && y0 == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x0 += sx;
            }
            if e2 <= dx {
                err += dx;
                y0 += sy;
            }
        }
    }
}
