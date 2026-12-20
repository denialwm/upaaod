//! Extended 240x560 room canvases for all 6 unlockable room themes
//! (Cozy Cottage, Sakura Tatami, Botanical Conservatory, Starlight Attic,
//! Seaside Cabin, Autumn Hearth) across Day, Evening, and Dark lighting states
//! (32-bit XRGB8888, embedded in .rodata).
//! The 240x240 core room (shown on Denial's squircle AOD) sits at y = CORE_Y..CORE_Y+CORE_SIZE.

pub const ROOM_W: i32 = 240;
pub const ROOM_H: i32 = 560;
pub const CORE_Y: i32 = 160;
pub const CORE_SIZE: i32 = 240;

const PIXELS: usize = (ROOM_W * ROOM_H) as usize;

#[repr(C, align(4))]
struct Aligned([u8; PIXELS * 4]);

// Theme 0: Cozy Cottage
static COTTAGE_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_day.xrgb")));
static COTTAGE_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_night_lamp.xrgb")));
static COTTAGE_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_night_dark.xrgb")));

// Theme 1: Sakura Tatami
static SAKURA_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_sakura_day.xrgb")));
static SAKURA_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_sakura_night_lamp.xrgb")));
static SAKURA_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_sakura_night_dark.xrgb")));

// Theme 2: Botanical Conservatory
static CONS_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_conservatory_day.xrgb")));
static CONS_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_conservatory_night_lamp.xrgb")));
static CONS_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_conservatory_night_dark.xrgb")));

// Theme 3: Starlight Attic
static ATTIC_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_attic_day.xrgb")));
static ATTIC_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_attic_night_lamp.xrgb")));
static ATTIC_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_attic_night_dark.xrgb")));

// Theme 4: Seaside Cabin
static SEASIDE_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_seaside_day.xrgb")));
static SEASIDE_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_seaside_night_lamp.xrgb")));
static SEASIDE_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_seaside_night_dark.xrgb")));

// Theme 5: Autumn Hearth
static AUTUMN_DAY: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_autumn_day.xrgb")));
static AUTUMN_EVE: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_autumn_night_lamp.xrgb")));
static AUTUMN_DRK: Aligned = Aligned(*include_bytes!(concat!(env!("OUT_DIR"), "/room_autumn_night_dark.xrgb")));

static THEMES: [[&Aligned; 3]; 6] = [
    [&COTTAGE_DAY, &COTTAGE_EVE, &COTTAGE_DRK],
    [&SAKURA_DAY, &SAKURA_EVE, &SAKURA_DRK],
    [&CONS_DAY, &CONS_EVE, &CONS_DRK],
    [&ATTIC_DAY, &ATTIC_EVE, &ATTIC_DRK],
    [&SEASIDE_DAY, &SEASIDE_EVE, &SEASIDE_DRK],
    [&AUTUMN_DAY, &AUTUMN_EVE, &AUTUMN_DRK],
];

/// Room pixels for `theme` (0..6) and lighting state `room_idx` (0=Day, 1=Evening, 2=Dark).
#[inline(always)]
pub fn room(theme: usize, room_idx: usize) -> &'static [u32] {
    let raw = THEMES[theme % THEMES.len()][room_idx % 3];
    unsafe { core::slice::from_raw_parts(raw.0.as_ptr() as *const u32, PIXELS) }
}
