# UpaAOD

A cozy pixel-art virtual pet built by Doctor Logix to showcase Denial OS's
always-on display protocol (`denial_ambient_v1`), also playable on desktop Linux
and Android.

## How it works

One binary serves both the always-on display and the interactive fullscreen app
from a single live simulation, so the pet never desyncs when you open or close
the window:

- `upaaod --daemon` (run by `packaging/upaaod.service`) holds the `240x240`
  core room on Denial's always-on display (`denial_ambient_v1`), adapting to
  the compositor's granted cadence (`Event::AmbientInterval`), sleeping at
  0% CPU between ticks with audio/networking fully stopped, and listening on
  `$XDG_RUNTIME_DIR/upaaod.sock`.
- `upaaod` (launched from `org.denialwm.UpaAOD.desktop`) signals the running
  daemon to open the interactive fullscreen `xdg_toplevel` window on the same
  world, or opens a standalone window if no daemon is running.
- `upaaod-relay [--listen 0.0.0.0:41826]` is a standalone zero-dependency UDP
  room-code relay server for Internet playdates.

## World, Rooms, Items & Lighting

- **Always-on display (`240x240`):** The core room only (no HUD), presented by
  Denial as a faded squircle with the exact same lighting, lamp glow, and
  5-tap soft-penumbra shadows as the full app. Displays diegetic cues (an
  empty ceramic bowl when hungry, a soft moonlit dream bubble while sleeping,
  and an emerald sill glint when pals are online), your pet with its hat
  (non-nightcap hats rest neatly beside sleeping pets, while the Sleepy
  Nightcap hugs the curled head), room theme, left and right floor props, live
  wall clock, weather, and real lunar phase.
- **Fullscreen app (`240x560` extended canvas):** Seamless vertical extension
  with timber ceiling rafters, twinkling fairy lights, floating collectible
  shelf, 4 unlockable upper-wall decor styles (**Hanging Ivy Vines**,
  **Starlight Bunting**, **Friend Polaroid String**, and **Moon Dreamcatcher**),
  and extended flooring below. Scales at crisp nearest-neighbor to fill
  portrait phones edge-to-edge without black bars.
- **6 Unlockable Room Themes:** Cozy Cottage, Sakura Tatami, Botanical
  Conservatory, Starlight Attic, Seaside Cabin, and Autumn Hearth (each with
  Day, Evening Lamp, and Dark Night states plus its own lamp color signature).
- **11 Wearable Hats:** Sprout, Sakura Hairclip, Frog Bucket Hat, Knit Beanie,
  Sailor Cap, Sleepy Nightcap, Artist Beret, Ribbon Bow, Wizard Hat, Glowing
  Star Halo, and Golden Crown (shown on both the app and the AOD).
- **2-Slot Interactive Floor Props:** Place Sleeping Cat Plush, Blooming
  Cactus, Wooden Music Box (plays a real procedural wind-up lullaby and syncs
  duo dances during playdates), or Glowing Crystal Orb (casts a pulsing
  violet-indigo starlight pool and tells cozy fortunes) on both Left and Right
  floor spots.
- **Multi-Caster Lighting Engine:** Feathered 5-tap window floor patches and
  5-tap soft-penumbra lamp shadows cast by both your pet and visiting playdate
  friends, 32-sample Gaussian-blurred bilinear volumetric god rays, per-pixel
  directional rim lighting, nocturnal bioluminescence floor spill for glowing
  species (including visitors!), ambient Melody Orb room glow, firefly floor
  bounce light, continuous 24h golden-hour sunset & blue-hour twilight grading,
  and occasional distant rainstorm lightning.
- **Living details & Mini-Garden:** Real-time sun & astronomically phased moon
  arcs, wishable night shooting stars (tap one for `+15*` coins & `+10` bond!),
  daytime fluttering butterfly, dynamic weather (`Clear`, `Rainy`, `Snowy`,
  plus optional `Auto` sync with Denial OS `org.denialwm.Weather1`), sliding
  raindrop glass beads, snow corner frost, calendar seasonal petals/leaves,
  curtain breeze ripples (which make Furin chime!), daily watered potted plant
  that blooms and harvests gourmet pantry treats, live local wall clock, and
  tap-to-cycle framed pet portrait.

## Procedural Cozy Audio & Haptics

- **Zero-crate procedural synthesizer (`24 kHz` mono PCM):** warm pentatonic
  celesta pitches for Melody Orbs, wind-up Music Box lullaby, distinct
  per-species voice chirps/chimes/purrs, treat crunches, rising rally ball
  bounces, star-wish chimes, and gentle filtered rain ambience. Runs only while
  the interactive window is open and unmuted (0% CPU in AOD).
- **Backends:** dynamic `libpulse-simple` (PipeWire/PulseAudio) with ALSA
  fallback on Linux/Denial OS, and `AudioTrack` over JNI on Android.
- **Tactile haptics:** `hapticctl` (`hapticd`) on Denial OS and `Vibrator` on
  Android.

## Economy, Quests, Mini-Games & Multiplayer

- **Pantry & Gourmet Menu (9 Treats):** Onigiri is always free and unlimited;
  8 gourmet & magic treats (Berry Tart, Warm Soup, Cupcake, Star Candy, Honey
  Pancakes, Matcha Parfait, Golden Bento, and Dream Elixir) can be stocked in
  your pantry (including bonus drops from strong mini-game runs and daily plant
  harvests) or bought on the fly with Star Coins.
- **Daily Visit Streak & Rotating Cozy Quests:** Daily check-in coin bonuses
  scale up across consecutive days, and 3 rotating Daily Cozy Quests (out of 7)
  award Star Coins, Bond XP, and a `+25*` all-clear sweep bonus.
- **Species Quirks, Umbi Lineage, Creature FX & Custom Nicknames:** 29
  creatures, including the bright-eyed **Umbi** lineage (Crescent, Lantern,
  Furin, Teacup, Terrarium, Astrolabe, Snowglobe, Nixie, and more),
  folklore spirits like **Kodama** (carved bone-mask forest spirit) and
  **Kuro** (midnight soul-flame fox), and playful oddballs like **Stack**
  and **Noodle**, paired with a two-layer procedural **Creature FX system**
  (`src/fx.rs`: spinning 3D brass astrolabe rings, falling dome snow that
  flurries when hopped/petted, breathing glowing Nixie filament wire, swaying
  terrarium flora/spores, warm tea steam, pastel mochi sparkles, manic Noodle
  shock sparks, drifting Kodama forest wisps and maple petals, and flickering
  Kuro icy-cyan soul flames), distinct personality quirks, learned habits,
  and custom nicknames via the built-in tap pixel keypad.
- **5-Icon Care Dock:**
  1. **Feed:** 2-page Pantry & Gourmet Menu with stock counts, prices, and per-species favorites.
  2. **Play:** **Ball Rally+**, **Toy Box** (6 buyable animated pixel-art toys: Rubber Ducky, Yarn Ball, Wooden Train, Wind-Up Robot, Plush Teddy, and Star Scope; your pet autonomously pulls out bought toys on the floor in both the app and AOD, looks at them, and bounces happily), **Star & Berry Catch** with floor shadows, **Melody Orbs** with shaded chime lanterns & real pentatonic notes, plus **Visit** (LAN auto-discovery AND Phase 2 Internet 6-char room-code relay, petting each other's pet, gifting treats, postcards, **Co-op Ball Pass**, and synchronized **Duo Music Jam**).
  3. **Care:** Sparkle Grooming Brush, Warm Herbal Tea, Lamp Toggle, and Sleep/Wake.
  4. **Style Shop:** 4 tabs (**Hats**, **Rooms**, **Decor** with Left/Right/Wall slots, **Shelf**) with clean paging.
  5. **Pets, Diary & Quests:** Browse/adopt/rename all 29 creatures, read your pet's paginated timestamped **Diary** (up to 20 entries), and track **Daily Cozy Quests** and visit streaks.
- **Desktop shortcuts:** `1`-`5` dock buttons, `Space` toss ball, `F` open
  Friends / Visit drawer, `M` toggle sound mute, `W` cycle weather/auto, `L`
  toggle lamp, `T` cycle time-of-day preview, `A`/`D` or arrows to steer/browse,
  `Esc` close tray or exit mini-game.

## Build & Test

```bash
cargo test --locked -p upaaod
cargo build --release --locked -p upaaod --bins
./target/release/upaaod --window
./target/release/upaaod-relay --listen 0.0.0.0:41826
```

Android APK build (requires Rust `aarch64-linux-android` target, Android SDK/NDK, and JDK 11+):

```bash
./android/build.sh            # debug-signed dev build
./android/build.sh --release  # release build (requires UPAAOD_KEYSTORE* env vars)
```

Headless visual inspection:

```bash
./target/release/upaaod --screenshot /tmp/upaaod.png [--aod] [--day|--sunset|--night|--dark] [--rain|--snow] [--theme 0..5] [--hat 0..11] [--prop 0..4] [--prop-right 0..4] [--wall-decor 0..4] [--treats|--treats2|--games|--care|--wardrobe|--hats2|--rooms|--rooms2|--decor|--decor-wall|--diary|--quests|--rename|--join-code|--catch|--melody|--friends|--playdate|--shooting-star]
```

State is saved atomically to `$XDG_STATE_HOME/upaaod/pet`
(`~/.local/state/upaaod/pet`).

## License

Licensed under the GNU General Public License v3.0 or later ([LICENSE](LICENSE)).
