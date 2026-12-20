//! Creature sprites, icons, gourmet pantry treats, wearable hats, room themes,
//! interactive floor props, shelf trinkets, and species personalities.

use crate::color::{Canvas, alpha, over, shade};

pub struct Frame {
    pub x0: i32,
    pub y0: i32,
    pub w: i32,
    pub h: i32,
    pub at: usize,
}

pub struct Sprite {
    pub canvas: i32,
    pub feet: i32,
    pub pixels: &'static [u32],
    pub frames: [Frame; 17],
}

pub const IDLE: usize = 0;
pub const BLINK: usize = 1;
pub const WALK: [usize; 2] = [2, 3];
pub const EAT: [usize; 2] = [4, 5];
pub const HAPPY: usize = 6;
pub const SAD: usize = 7;
pub const HUNGRY: usize = 8;
pub const TIRED: usize = 9;
pub const SLEEP: [usize; 2] = [10, 11];
pub const SICK: usize = 12;
pub const SIT: usize = 13;
pub const BACK: usize = 14;
pub const YAWN: usize = 15;
pub const REACH: usize = 16;

pub struct Icon {
    pub w: i32,
    pub h: i32,
    pub pixels: &'static [u32],
}

impl Icon {
    /// Draw with top-left at `(x, y)` at integer pixel scale `scale` (1 or 2).
    pub fn draw(&self, c: &mut Canvas, x: i32, y: i32, scale: i32, light: impl Fn(u32, i32, i32) -> u32) {
        self.draw_flipped(c, x, y, scale, false, light);
    }

    pub fn draw_flipped(
        &self,
        c: &mut Canvas,
        x: i32,
        y: i32,
        scale: i32,
        flip: bool,
        light: impl Fn(u32, i32, i32) -> u32,
    ) {
        let sw = self.w * scale;
        let sh = self.h * scale;
        let xa = x.max(0);
        let xb = (x + sw).min(c.w);
        let ya = y.max(0);
        let yb = (y + sh).min(c.h);
        for sy in ya..yb {
            let v = (sy - y) / scale;
            let src_row = &self.pixels[(v * self.w) as usize..][..self.w as usize];
            let dst = c.row_mut(sy);
            for sx in xa..xb {
                let mut u = (sx - x) / scale;
                if flip {
                    u = self.w - 1 - u;
                }
                let p = src_row[u as usize];
                if alpha(p) > 0 {
                    let lit = (p & 0xFF00_0000) | (light(p, sx, sy) & 0x00FF_FFFF);
                    dst[sx as usize] = over(dst[sx as usize], lit);
                }
            }
        }
    }

    /// Draw square icon rotated clockwise by `quarters` quarter turns.
    pub fn draw_turned(
        &self,
        c: &mut Canvas,
        x: i32,
        y: i32,
        scale: i32,
        quarters: i32,
        light: impl Fn(u32, i32, i32) -> u32,
    ) {
        let n = self.w - 1;
        let sw = self.w * scale;
        let sh = self.h * scale;
        let xa = x.max(0);
        let xb = (x + sw).min(c.w);
        let ya = y.max(0);
        let yb = (y + sh).min(c.h);
        for sy in ya..yb {
            let v = (sy - y) / scale;
            let dst = c.row_mut(sy);
            for sx in xa..xb {
                let u = (sx - x) / scale;
                let (i, j) = match quarters & 3 {
                    0 => (u, v),
                    1 => (v, n - u),
                    2 => (n - u, n - v),
                    _ => (n - v, u),
                };
                let p = self.pixels[(j * self.w + i) as usize];
                if alpha(p) > 0 {
                    let lit = (p & 0xFF00_0000) | (light(p, sx, sy) & 0x00FF_FFFF);
                    dst[sx as usize] = over(dst[sx as usize], lit);
                }
            }
        }
    }

    /// Draw a food icon with progressive curved bite chunks carved out (`bites` in 0..=4).
    /// `from_right` = true when the pet is biting from the right side of the plate.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_bitten(
        &self,
        c: &mut Canvas,
        x: i32,
        y: i32,
        scale: i32,
        bites: u8,
        from_right: bool,
        light: impl Fn(u32, i32, i32) -> u32,
    ) {
        if bites >= 4 {
            return;
        }
        if bites == 0 {
            self.draw(c, x, y, scale, light);
            return;
        }
        // Normalized 0..100 bite circles (cx, cy, radius) taken sequentially from the front side.
        // Tuned so each chomp removes ~25% cleanly without leaving stray pixels:
        // Bite 1 -> ~75% left, Bite 2 -> ~50% left, Bite 3 -> solid final morsel (~25% left), Bite 4 -> gone!
        let circles: [(i32, i32, i32); 3] = [
            (22, 28, 23), // Bite 1: crisp upper-front chomp
            (32, 58, 25), // Bite 2: scalloped half-eaten treat
            (54, 34, 29), // Bite 3: chunky lower-back last morsel
        ];
        let active = (bites as usize).min(circles.len());
        let eaten = |u: i32, v: i32| -> (bool, bool) {
            let nu = if from_right {
                ((self.w - 1 - u) * 100) / self.w.max(1)
            } else {
                (u * 100) / self.w.max(1)
            };
            let nv = (v * 100) / self.h.max(1);
            let mut cut = false;
            let mut rim = false;
            for &(cx, cy, r) in &circles[..active] {
                let dx = nu - cx;
                let dy = nv - cy;
                let d2 = dx * dx + dy * dy;
                if d2 <= r * r {
                    cut = true;
                    break;
                }
                if d2 <= (r + 10) * (r + 10) {
                    rim = true;
                }
            }
            (cut, rim)
        };

        let sw = self.w * scale;
        let sh = self.h * scale;
        let xa = x.max(0);
        let xb = (x + sw).min(c.w);
        let ya = y.max(0);
        let yb = (y + sh).min(c.h);
        for sy in ya..yb {
            let v = (sy - y) / scale;
            let src_row = &self.pixels[(v * self.w) as usize..][..self.w as usize];
            let dst = c.row_mut(sy);
            for sx in xa..xb {
                let u = (sx - x) / scale;
                let (cut, rim) = eaten(u, v);
                if cut {
                    continue;
                }
                let p = src_row[u as usize];
                if alpha(p) > 0 {
                    let mut lit = (p & 0xFF00_0000) | (light(p, sx, sy) & 0x00FF_FFFF);
                    if rim {
                        lit = (lit & 0xFF00_0000) | (shade(lit, 185) & 0x00FF_FFFF);
                    }
                    dst[sx as usize] = over(dst[sx as usize], lit);
                }
            }
        }
    }

    /// Sample a representative opaque pixel color from this icon for matching crumbs.
    pub fn sample_crumb_color(&self, seed: usize) -> u32 {
        let len = self.pixels.len().max(1);
        for step in 0..len {
            let p = self.pixels[(seed * 17 + step * 7) % len];
            if alpha(p) > 200 {
                let r = (p >> 16) & 0xFF;
                let g = (p >> 8) & 0xFF;
                let b = p & 0xFF;
                // Avoid pure dark outline pixels so crumbs look appetizing!
                if r + g + b > 220 {
                    return p | 0xFF00_0000;
                }
            }
        }
        0xFFFF_D28C
    }
}

#[allow(dead_code)]
mod generated {
    use super::{Frame, Icon, Sprite};
    include!(concat!(env!("OUT_DIR"), "/creatures.rs"));
}
pub use generated::*;

/// The 9 pantry treats (index 0 Onigiri is a free unlimited staple; 1..8 can be
/// stocked in the pantry or quick-bought with Star Coins).
pub struct Treat {
    pub name: &'static str,
    pub short: &'static str,
    pub icon: &'static Icon,
    pub scale: i32,
    pub cost: u32,
    pub hunger: i32,
    pub happy: i32,
    pub energy: i32,
    pub bond: u32,
    pub elixir: bool,
}

pub const TREATS: [Treat; 9] = [
    Treat {
        name: "ONIGIRI",
        short: "ONIGIRI",
        icon: &FOOD,
        scale: 2,
        cost: 0,
        hunger: 250,
        happy: 35,
        energy: 20,
        bond: 4,
        elixir: false,
    },
    Treat {
        name: "BERRY TART",
        short: "TART",
        icon: &FOOD_TART,
        scale: 1,
        cost: 12,
        hunger: 220,
        happy: 115,
        energy: 15,
        bond: 10,
        elixir: false,
    },
    Treat {
        name: "WARM SOUP",
        short: "SOUP",
        icon: &FOOD_SOUP,
        scale: 1,
        cost: 15,
        hunger: 320,
        happy: 65,
        energy: 75,
        bond: 10,
        elixir: false,
    },
    Treat {
        name: "CUPCAKE",
        short: "CAKE",
        icon: &FOOD_CUPCAKE,
        scale: 1,
        cost: 18,
        hunger: 175,
        happy: 165,
        energy: 35,
        bond: 12,
        elixir: false,
    },
    Treat {
        name: "STAR CANDY",
        short: "CANDY",
        icon: &FOOD_CANDY,
        scale: 1,
        cost: 22,
        hunger: 120,
        happy: 195,
        energy: 125,
        bond: 14,
        elixir: false,
    },
    Treat {
        name: "PANCAKES",
        short: "CAKES",
        icon: &FOOD_PANCAKES,
        scale: 1,
        cost: 24,
        hunger: 290,
        happy: 155,
        energy: 85,
        bond: 16,
        elixir: false,
    },
    Treat {
        name: "PARFAIT",
        short: "PARFAIT",
        icon: &FOOD_PARFAIT,
        scale: 1,
        cost: 28,
        hunger: 210,
        happy: 220,
        energy: 65,
        bond: 18,
        elixir: false,
    },
    Treat {
        name: "GOLD BENTO",
        short: "BENTO",
        icon: &FOOD_BENTO,
        scale: 1,
        cost: 38,
        hunger: 460,
        happy: 220,
        energy: 180,
        bond: 24,
        elixir: false,
    },
    Treat {
        name: "DREAM ELIXIR",
        short: "ELIXIR",
        icon: &FOOD_POTION,
        scale: 1,
        cost: 50,
        hunger: 420,
        happy: 360,
        energy: 420,
        bond: 36,
        elixir: true,
    },
];

/// Personality & profile for each of the 27 creatures.
pub struct Species {
    pub name: &'static str,
    pub title: &'static str,
    pub bio: &'static str,
    pub quip: &'static str,
    pub favorite_treat: usize,
    /// Extra activity affinity: 0=sunbathe, 1=evening/fireflies, 2=dance, 3=ball, 4=moon
    pub affinity: usize,
    /// Vertical fine-tune offset (art px) for sitting hats snugly on top of the head.
    pub hat_dy: i32,
}

pub const SPECIES: [Species; 29] = [
    Species {
        name: "BELLCAP",
        title: "FOREST SPROUT",
        bio: "LOVES SUNBEAMS AND WARM BERRY TARTS.",
        quip: "CHIRP CHIRP ^",
        favorite_treat: 1,
        affinity: 0,
        hat_dy: 4,
    },
    Species {
        name: "DUSK",
        title: "TWILIGHT BAT",
        bio: "COMES ALIVE WHEN FIREFLIES GLOW.",
        quip: "FLAP FLAP ^",
        favorite_treat: 4,
        affinity: 1,
        hat_dy: 4,
    },
    Species {
        name: "JELLY",
        title: "SEA GLIMMER",
        bio: "DANCES ON THE RUG FOR MATCHA PARFAIT.",
        quip: "BLOOP BLOOP ^",
        favorite_treat: 6,
        affinity: 2,
        hat_dy: 3,
    },
    Species {
        name: "LANTERN",
        title: "HEARTH SPRITE",
        bio: "WARMS THE ROOM WITH SHADOW PUPPETS.",
        quip: "WARM & COZY ^",
        favorite_treat: 2,
        affinity: 1,
        hat_dy: 5,
    },
    Species {
        name: "MUSHROOM",
        title: "COZY TOADSTOOL",
        bio: "NAPS IN SUNLIGHT AND LOVES PANCAKES.",
        quip: "BOING BOING ^",
        favorite_treat: 5,
        affinity: 0,
        hat_dy: 3,
    },
    Species {
        name: "ORIGAMI",
        title: "PAPER FOX",
        bio: "QUICK ON ITS FEET FOR BALL RALLIES.",
        quip: "CRISP FOLDS ^",
        favorite_treat: 7,
        affinity: 3,
        hat_dy: 5,
    },
    Species {
        name: "SPIRIT",
        title: "MOON WISP",
        bio: "GAZES AT STARS AND LOVES STAR CANDY.",
        quip: "STARRY WISP ^",
        favorite_treat: 4,
        affinity: 4,
        hat_dy: 3,
    },
    Species {
        name: "MOCHI",
        title: "SAKURA BUNNY",
        bio: "HOPS AFTER PETALS AND LOVES CUPCAKES.",
        quip: "BOUNCE BOUNCE ^",
        favorite_treat: 3,
        affinity: 2,
        hat_dy: 11,
    },
    Species {
        name: "FROST",
        title: "SNOW SPIRIT",
        bio: "LOVES SNOWY WINDOWS AND WARM SOUP.",
        quip: "CRISP & COZY ^",
        favorite_treat: 2,
        affinity: 4,
        hat_dy: 5,
    },
    Species {
        name: "HONEY",
        title: "BUMBLE SPRITE",
        bio: "SUNBATHES AND BUZZES FOR PANCAKES.",
        quip: "BZZ BZZ ^",
        favorite_treat: 5,
        affinity: 0,
        hat_dy: 7,
    },
    Species {
        name: "TEACUP",
        title: "CERAMIC SPRITE",
        bio: "SIPS QUIET AFTERNOONS WITH ONIGIRI.",
        quip: "STEEP & SIP ^",
        favorite_treat: 0,
        affinity: 0,
        hat_dy: 9,
    },
    Species {
        name: "COMET",
        title: "STARLIGHT CAT",
        bio: "STARGAZES AT NIGHT FOR DREAM ELIXIR.",
        quip: "PURR STAR ^",
        favorite_treat: 8,
        affinity: 4,
        hat_dy: 6,
    },
    Species {
        name: "HEDGEHOG",
        title: "BERRY SPIKE",
        bio: "CURLS UP BY SUNBEAMS FOR BERRY TARTS.",
        quip: "SNUFFLE SNUFF ^",
        favorite_treat: 1,
        affinity: 0,
        hat_dy: 7,
    },
    Species {
        name: "FAWN",
        title: "FOREST DEER",
        bio: "PRANCES ON THE RUG FOR HONEY PANCAKES.",
        quip: "PRANCE PRANCE ^",
        favorite_treat: 5,
        affinity: 3,
        hat_dy: 8,
    },
    Species {
        name: "CAPYBARA",
        title: "YUZU PAL",
        bio: "STAYS ZEN WITH YUZU AND WARM SOUP.",
        quip: "SO CHILL ^",
        favorite_treat: 2,
        affinity: 0,
        hat_dy: 8,
    },
    Species {
        name: "KITSUNE",
        title: "MYSTIC FOX",
        bio: "WEAVES MOONLIT MAGIC FOR GOLD BENTO.",
        quip: "YIP YIP ^",
        favorite_treat: 7,
        affinity: 4,
        hat_dy: 8,
    },
    Species {
        name: "CRESCENT",
        title: "LUNAR CRADLE",
        bio: "DRIFTS UNDER STARLIGHT FOR STAR CANDY.",
        quip: "MOONBEAM ^",
        favorite_treat: 4,
        affinity: 4,
        hat_dy: 8,
    },
    Species {
        name: "KIRIN",
        title: "MIST DEER",
        bio: "BRINGS SERENE MIST AND DREAM ELIXIRS.",
        quip: "GENTLE MIST ^",
        favorite_treat: 8,
        affinity: 1,
        hat_dy: 10,
    },
    Species {
        name: "WITCH",
        title: "MINI MAGE",
        bio: "BREWS COZY SPELLS FOR SWEET CUPCAKES.",
        quip: "HOCUS COZY ^",
        favorite_treat: 3,
        affinity: 1,
        hat_dy: 11,
    },
    Species {
        name: "FURIN",
        title: "WIND CHIME",
        bio: "CHIMES IN THE BREEZE FOR PARFAITS.",
        quip: "TING A LING ^",
        favorite_treat: 6,
        affinity: 2,
        hat_dy: 7,
    },
    Species {
        name: "BAMBOO",
        title: "WISH SPROUT",
        bio: "HANGS STAR WISHES AND LOVES ONIGIRI.",
        quip: "RUSTLE WISH ^",
        favorite_treat: 0,
        affinity: 2,
        hat_dy: 7,
    },
    Species {
        name: "TERRARIUM",
        title: "BOTTLE GARDEN",
        bio: "CARRIES A LUSH FOREST INSIDE ITS JAR.",
        quip: "DEWY BLOOM ^",
        favorite_treat: 1,
        affinity: 0,
        hat_dy: 4,
    },
    Species {
        name: "ASTROLABE",
        title: "STAR COMPASS",
        bio: "SPINS BRASS RINGS UNDER THE NIGHT SKY.",
        quip: "STAR ORBIT ^",
        favorite_treat: 4,
        affinity: 4,
        hat_dy: 6,
    },
    Species {
        name: "SNOWGLOBE",
        title: "WINTER DOME",
        bio: "SWIRLS SOFT SNOW WHENEVER IT HOPS.",
        quip: "FLURRY HOP ^",
        favorite_treat: 2,
        affinity: 1,
        hat_dy: 4,
    },
    Species {
        name: "NIXIE",
        title: "WARM FILAMENT",
        bio: "GLOWS BRIGHTER WHEN HAPPY AND COZY.",
        quip: "WARM HUM ^",
        favorite_treat: 5,
        affinity: 1,
        hat_dy: 3,
    },
    Species {
        name: "STACK",
        title: "MOCHI TRIO",
        bio: "THREE SQUISHY BEANS WOBBLING TOGETHER.",
        quip: "SQUISH SQUISH ^",
        favorite_treat: 3,
        affinity: 2,
        hat_dy: 4,
    },
    Species {
        name: "NOODLE",
        title: "CHAOS PRETZEL",
        bio: "UNHINGED LOOPY GREMLIN WITH WILD EYES.",
        quip: "NYEHEHE!! *",
        favorite_treat: 4,
        affinity: 3,
        hat_dy: 5,
    },
    Species {
        name: "KODAMA",
        title: "FOREST MASK",
        bio: "CARVED BONE SPIRIT WITH A RED MAPLE LEAF.",
        quip: "CLACK CLACK ^",
        favorite_treat: 6,
        affinity: 1,
        hat_dy: 12,
    },
    Species {
        name: "KURO",
        title: "SOUL FOX",
        bio: "MIDNIGHT FOX WITH ICY CYAN SOUL FLAMES.",
        quip: "MOON YIP *",
        favorite_treat: 4,
        affinity: 4,
        hat_dy: 10,
    },
];

/// Unlockable wearable hats! Drawn right on the pet in BOTH the app AND the AOD!
pub struct HatSpec {
    pub name: &'static str,
    pub short: &'static str,
    pub cost: u32,
    pub icon: Option<&'static Icon>,
    /// Extra vertical offset (negative = floats slightly above head, like Star Halo!)
    pub dy: i32,
    /// Glows brightly even in the dark night room!
    pub glows: bool,
}

pub const HATS: [HatSpec; 12] = [
    HatSpec { name: "NONE", short: "NONE", cost: 0, icon: None, dy: 0, glows: false },
    HatSpec { name: "SPROUT", short: "SPROUT", cost: 65, icon: Some(&HAT_SPROUT), dy: 2, glows: false },
    HatSpec { name: "SAKURA", short: "SAKURA", cost: 85, icon: Some(&HAT_SAKURA), dy: 3, glows: false },
    HatSpec { name: "FROG HAT", short: "FROG", cost: 110, icon: Some(&HAT_FROG), dy: 4, glows: false },
    HatSpec { name: "BEANIE", short: "BEANIE", cost: 130, icon: Some(&HAT_BEANIE), dy: 5, glows: false },
    HatSpec { name: "SAILOR CAP", short: "SAILOR", cost: 150, icon: Some(&HAT_SAILOR), dy: 4, glows: false },
    HatSpec { name: "NIGHTCAP", short: "SLEEPY", cost: 170, icon: Some(&HAT_NIGHTCAP), dy: 5, glows: false },
    HatSpec { name: "BERET", short: "BERET", cost: 195, icon: Some(&HAT_BERET), dy: 4, glows: false },
    HatSpec { name: "RIBBON BOW", short: "RIBBON", cost: 220, icon: Some(&HAT_BOW), dy: 3, glows: false },
    HatSpec { name: "WIZARD HAT", short: "WIZARD", cost: 260, icon: Some(&HAT_WIZARD), dy: 4, glows: false },
    HatSpec { name: "STAR HALO", short: "HALO", cost: 310, icon: Some(&HAT_HALO), dy: -4, glows: true },
    HatSpec { name: "GOLD CROWN", short: "CROWN", cost: 380, icon: Some(&HAT_CROWN), dy: 3, glows: true },
];

/// Unlockable room themes with per-theme lamp glow color, live clock coordinates,
/// and left wall frame inner rectangle (240x560 canvas coords).
pub struct ThemeSpec {
    pub name: &'static str,
    pub desc: &'static str,
    pub cost: u32,
    pub lamp_rgb: (i32, i32, i32),
    pub clock_xy: (i32, i32),
    pub frame_rect: (i32, i32, i32, i32),
}

pub const ROOM_THEMES: [ThemeSpec; 6] = [
    ThemeSpec {
        name: "COZY COTTAGE",
        desc: "PASTEL STRIPES & OAK",
        cost: 0,
        lamp_rgb: (255, 200, 120),
        clock_xy: (207, 216),
        frame_rect: (25, 214, 18, 19),
    },
    ThemeSpec {
        name: "SAKURA TATAMI",
        desc: "BLOSSOMS & TATAMI",
        cost: 250,
        lamp_rgb: (255, 184, 154),
        clock_xy: (207, 225),
        frame_rect: (25, 223, 18, 19),
    },
    ThemeSpec {
        name: "CONSERVATORY",
        desc: "IVY RAFTERS & SAGE",
        cost: 340,
        lamp_rgb: (248, 212, 134),
        clock_xy: (207, 219),
        frame_rect: (25, 216, 18, 19),
    },
    ThemeSpec {
        name: "STARLIGHT ATTIC",
        desc: "INDIGO STARS & VELVET",
        cost: 420,
        lamp_rgb: (255, 206, 128),
        clock_xy: (207, 223),
        frame_rect: (25, 221, 18, 18),
    },
    ThemeSpec {
        name: "SEASIDE CABIN",
        desc: "SEAFOAM & DRIFTWOOD",
        cost: 480,
        lamp_rgb: (255, 234, 178),
        clock_xy: (207, 232),
        frame_rect: (25, 230, 18, 19),
    },
    ThemeSpec {
        name: "AUTUMN HEARTH",
        desc: "MAPLE LEAVES & TIFFANY",
        cost: 560,
        lamp_rgb: (255, 174, 96),
        clock_xy: (207, 222),
        frame_rect: (25, 219, 18, 18),
    },
];

/// Interactive floor room props (placed beside the rug, shown in app & AOD!).
pub struct PropSpec {
    pub name: &'static str,
    pub desc: &'static str,
    pub cost: u32,
    pub icon: Option<&'static Icon>,
    pub glows: bool,
}

pub const PROPS: [PropSpec; 5] = [
    PropSpec {
        name: "NONE",
        desc: "CLEAR FLOOR SPACE",
        cost: 0,
        icon: None,
        glows: false,
    },
    PropSpec {
        name: "CAT PLUSH",
        desc: "CUDDLY NAP BUDDY",
        cost: 180,
        icon: Some(&PROP_CAT),
        glows: false,
    },
    PropSpec {
        name: "CACTUS",
        desc: "BLOOMING DESERT PAL",
        cost: 220,
        icon: Some(&PROP_CACTUS),
        glows: false,
    },
    PropSpec {
        name: "MUSIC BOX",
        desc: "PLAYS DANCE TUNES",
        cost: 290,
        icon: Some(&PROP_MUSICBOX),
        glows: false,
    },
    PropSpec {
        name: "STAR ORB",
        desc: "STARLIGHT FLOOR GLOW",
        cost: 360,
        icon: Some(&PROP_ORB),
        glows: true,
    },
];

/// Named creature lineages in the UpaAOD world.
/// `Umbi` are small velvet-shadow folk with bright luminous eyes inhabiting cool objects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SpeciesKind {
    Umbi,
    Companion,
}

pub fn species_kind(idx: usize) -> SpeciesKind {
    match idx % CREATURES.len() {
        0 | 3 | 4 | 10 | 16 | 18 | 19 | 21 | 22 | 23 | 24 => SpeciesKind::Umbi,
        _ => SpeciesKind::Companion,
    }
}

/// Distinct behavioral personality archetype for each of the 25 species.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quirk {
    Sunbather,
    Nocturnal,
    Lounger,
    Acrobat,
    Melodic,
}

pub fn species_quirk(idx: usize) -> Quirk {
    match idx % CREATURES.len() {
        0 | 4 | 9 | 21 => Quirk::Sunbather,                          // Bellcap, Mushroom, Honey, Terrarium
        1 | 3 | 6 | 15 | 16 | 18 | 22 | 24 | 28 => Quirk::Nocturnal, // Dusk..Witch, Astrolabe, Nixie, Kuro
        7 | 10 | 14 | 20 | 23 | 25 => Quirk::Lounger,                // Mochi..Snowglobe, Stack
        5 | 11 | 12 | 13 | 26 => Quirk::Acrobat,                     // Origami..Fawn, Noodle
        _ => Quirk::Melodic,                                         // Jelly, Frost, Kirin, Furin, Kodama
    }
}

/// Upper-wall decor styles for the tall portrait room wall (above the window).
pub struct WallDecorSpec {
    pub name: &'static str,
    pub desc: &'static str,
    pub cost: u32,
}

pub const WALL_DECORS: [WallDecorSpec; 5] = [
    WallDecorSpec { name: "NONE", desc: "CLEAN WALL SPACE", cost: 0 },
    WallDecorSpec { name: "IVY VINES", desc: "DRAPING GREEN VINES", cost: 140 },
    WallDecorSpec { name: "BUNTING", desc: "COZY STAR GARLAND", cost: 190 },
    WallDecorSpec { name: "POLAROIDS", desc: "FRIEND PHOTO STRING", cost: 240 },
    WallDecorSpec { name: "DREAMWEB", desc: "MOON DREAMCATCHER", cost: 310 },
];

/// Buyable toys kept in the Toy Box. Pets autonomously bring out owned toys on
/// the floor, look at them, and act happy (or players can pull one out anytime).
pub struct ToySpec {
    pub name: &'static str,
    pub short: &'static str,
    pub desc: &'static str,
    pub cost: u32,
}

pub const TOYS: [ToySpec; 6] = [
    ToySpec { name: "RUBBER DUCKY", short: "DUCKY", desc: "SQUEAKY BATH PAL", cost: 20 },
    ToySpec { name: "YARN BALL", short: "YARN", desc: "COZY KNIT SPOOL", cost: 28 },
    ToySpec { name: "WOODEN TRAIN", short: "TRAIN", desc: "TINY CHOO-CHOO", cost: 36 },
    ToySpec { name: "WIND-UP ROBOT", short: "ROBOT", desc: "BEEP-BOOP PAL", cost: 45 },
    ToySpec { name: "PLUSH TEDDY", short: "TEDDY", desc: "SOFT CUDDLE BEAR", cost: 55 },
    ToySpec { name: "STAR SCOPE", short: "SCOPE", desc: "BRASS TELESCOPE", cost: 68 },
];

pub fn species_fav_toy(idx: usize) -> usize {
    match idx % CREATURES.len() {
        2 | 10 | 14 | 21 => 0,       // Jelly, Teacup, Capybara, Terrarium -> Rubber Ducky
        0 | 7 | 12 | 15 | 26 => 1,   // Bellcap, Mochi, Hedgehog, Kitsune, Noodle -> Yarn Ball
        4 | 5 | 9 | 20 | 27 => 2,    // Mushroom, Origami, Honey, Bamboo, Kodama -> Wooden Train
        3 | 8 | 11 | 24 => 3,        // Lantern, Frost, Comet, Nixie -> Wind-Up Robot
        13 | 17 | 19 | 23 | 25 => 4, // Fawn, Kirin, Furin, Snowglobe, Stack -> Plush Teddy
        _ => 5,                      // Dusk, Spirit, Crescent, Witch, Astrolabe, Kuro -> Star Scope
    }
}

/// Unlockable shelf collectibles sitting on the floating wooden wall shelf.
pub struct Trinket {
    pub name: &'static str,
    pub short: &'static str,
    pub hint: &'static str,
    pub icon: &'static Icon,
}

pub const TRINKETS: [Trinket; 6] = [
    Trinket { name: "GOLDEN ACORN", short: "ACORN", hint: "PET YOUR FRIEND 5 TIMES", icon: &TRINKET_ACORN },
    Trinket { name: "PAPER CRANE", short: "CRANE", hint: "TRY 5 DIFFERENT TREATS", icon: &TRINKET_CRANE },
    Trinket { name: "MINI LANTERN", short: "LANTERN", hint: "SPEND AN EVENING TOGETHER", icon: &TRINKET_LANTERN },
    Trinket { name: "TOADSTOOL LAMP", short: "TOADSTOOL", hint: "REACH BOND LEVEL 3", icon: &TRINKET_MUSHROOM },
    Trinket { name: "FIREFLY JAR", short: "FIREFLIES", hint: "CATCH OR SCATTER FIREFLIES", icon: &TRINKET_FIREFLIES },
    Trinket { name: "RALLY TROPHY", short: "TROPHY", hint: "HIT A 5X BALL RALLY OR PLAY", icon: &TRINKET_TROPHY },
];
