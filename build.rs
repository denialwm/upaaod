// Build step: turns PNGs in assets/ into raw 32-bit ARGB8888 pixels and Rust
// tables using the Python standard library only.

use std::path::Path;
use std::process::Command;

const ROOMS: &[(&str, &str)] = &[
    // Theme 0: Cozy Cottage
    ("room_day_240x560.png", "room_day"),
    ("room_night_lamp_240x560.png", "room_night_lamp"),
    ("room_night_dark_240x560.png", "room_night_dark"),
    // Theme 1: Sakura Tatami
    ("room_sakura_day_240x560.png", "room_sakura_day"),
    ("room_sakura_night_lamp_240x560.png", "room_sakura_night_lamp"),
    ("room_sakura_night_dark_240x560.png", "room_sakura_night_dark"),
    // Theme 2: Botanical Conservatory
    ("room_conservatory_day_240x560.png", "room_conservatory_day"),
    ("room_conservatory_night_lamp_240x560.png", "room_conservatory_night_lamp"),
    ("room_conservatory_night_dark_240x560.png", "room_conservatory_night_dark"),
    // Theme 3: Starlight Attic
    ("room_attic_day_240x560.png", "room_attic_day"),
    ("room_attic_night_lamp_240x560.png", "room_attic_night_lamp"),
    ("room_attic_night_dark_240x560.png", "room_attic_night_dark"),
    // Theme 4: Seaside Cabin
    ("room_seaside_day_240x560.png", "room_seaside_day"),
    ("room_seaside_night_lamp_240x560.png", "room_seaside_night_lamp"),
    ("room_seaside_night_dark_240x560.png", "room_seaside_night_dark"),
    // Theme 5: Autumn Hearth
    ("room_autumn_day_240x560.png", "room_autumn_day"),
    ("room_autumn_night_lamp_240x560.png", "room_autumn_night_lamp"),
    ("room_autumn_night_dark_240x560.png", "room_autumn_night_dark"),
];

const CREATURES: &[&str] = &[
    "bellcap", "dusk", "jelly", "lantern", "mushroom", "origami", "spirit", "mochi", "frost", "honey", "teacup",
    "comet", "hedgehog", "fawn", "capybara", "kitsune", "crescent", "kirin", "witch", "furin", "bamboo",
    "terrarium", "astrolabe", "snowglobe", "nixie", "stack", "noodle", "kodama", "kuro",
];
const FRAMES: &[&str] = &[
    "idle", "blink", "walk_1", "walk_2", "eat_1", "eat_2", "happy", "sad", "hungry", "tired", "sleep_1", "sleep_2",
    "sick", "sit", "back", "yawn", "reach",
];

const ICONS: &[&str] = &[
    // Classic 12x12 icons (drawn at 2x = 24x24)
    "icon_feed",
    "icon_play",
    "icon_sleep",
    "food",
    "zzz",
    "emote_heart",
    "emote_note",
    "emote_alert",
    "emote_question",
    "emote_dots",
    "ball",
    // V1 20x20 food & UI icons
    "food_tart",
    "food_soup",
    "food_cupcake",
    "food_candy",
    "ui_brush",
    "ui_tea",
    "ui_lamp",
    "ui_paw",
    "ui_weather",
    "ui_sparkle",
    "ui_bubble",
    "ui_settings",
    // Shelf collectibles (16x16)
    "trinket_acorn",
    "trinket_crane",
    "trinket_lantern",
    "trinket_mushroom",
    "trinket_fireflies",
    "trinket_trophy",
    // V2 wearable hats
    "hat_crown",
    "hat_sprout",
    "hat_wizard",
    "hat_sakura",
    "hat_beanie",
    "hat_halo",
    "hat_nightcap",
    // V2 diary, minigame, & room icons
    "ui_diary",
    "mg_berry",
    "mg_coin",
    "mg_pinecone",
    "mg_butterfly",
    "ui_house",
    "ui_melody",
    "ui_shooting_star",
    "ui_gift",
    // V3 wearable hats, gourmet pantry treats, and interactive floor props
    "hat_frog",
    "hat_sailor",
    "hat_beret",
    "hat_bow",
    "food_parfait",
    "food_pancakes",
    "food_bento",
    "food_potion",
    "prop_cat",
    "prop_cactus",
    "prop_musicbox",
    "prop_orb",
];

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = std::env::var("OUT_DIR").unwrap();
    println!("cargo:rerun-if-changed=tools/png2raw.py");
    println!("cargo:rerun-if-changed=tools/sprites.py");
    println!("cargo:rerun-if-changed=tools/light.py");

    for (png, stem) in ROOMS {
        let src = Path::new(&dir).join("assets").join(png);
        println!("cargo:rerun-if-changed={}", src.display());
        let status = Command::new("python3")
            .arg("-I")
            .arg(Path::new(&dir).join("tools/png2raw.py"))
            .arg(&src)
            .arg(Path::new(&out).join(format!("{stem}.xrgb")))
            .status()
            .expect("python3 is needed to convert room assets");
        assert!(status.success(), "converting {png} failed");
    }

    for name in CREATURES {
        for frame in FRAMES {
            println!("cargo:rerun-if-changed={dir}/assets/{name}_{frame}.png");
        }
    }
    for name in ICONS {
        println!("cargo:rerun-if-changed={dir}/assets/{name}.png");
    }
    let status = Command::new("python3")
        .arg("-I")
        .arg(Path::new(&dir).join("tools/sprites.py"))
        .arg(Path::new(&dir).join("assets"))
        .arg(Path::new(&out).join("creatures.rs"))
        .args(CREATURES)
        .arg("--")
        .args(ICONS)
        .status()
        .expect("python3 is needed to pack sprites");
    assert!(status.success(), "packing sprites failed");

    println!("cargo:rerun-if-changed={dir}/assets/room_night_lamp_240x240.png");
    println!("cargo:rerun-if-changed={dir}/assets/moon.png");
    for n in 1..=9 {
        println!("cargo:rerun-if-changed={dir}/assets/cloud_{n}.png");
    }
    let status = Command::new("python3")
        .arg("-I")
        .arg(Path::new(&dir).join("tools/light.py"))
        .arg(Path::new(&dir).join("assets"))
        .arg(Path::new(&out).join("light.rs"))
        .status()
        .expect("python3 is needed for the light engine's data");
    assert!(status.success(), "packing window and sky failed");
}
