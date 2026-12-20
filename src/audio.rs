//! Zero-dependency procedural cozy audio synthesizer and tactile haptics for UpaAOD.
//!
//! Architecture:
//! - `Synth` is a pure-Rust polyphonic soft-timbre PCM synthesizer (24 kHz mono i16)
//!   with warm lowpass smoothing, pentatonic music-box / kalimba tones, distinct
//!   per-species creature voices, a wind-up Music Box lullaby sequencer, and gentle
//!   filtered rain ambience.
//! - On Linux / Denial OS, `LinuxAudio` dynamically loads `libpulse-simple.so.0`
//!   (PipeWire & PulseAudio) with automatic fallback to `libasound.so.2` (ALSA),
//!   running ONLY while the interactive window is open and unmuted (strictly 0% CPU
//!   and zero open devices in AOD mode).
//! - On Denial OS, `LinuxHaptics` dispatches crisp tactile cues to `hapticctl`
//!   (`hapticd`) on a rate-limited background thread when available.
//! - On Android, `AndroidSession` drives the exact same `Synth` via JNI `AudioTrack`
//!   and passes compact `HapticCue` codes in `metaBuf` to `MainActivity`.

use std::f32::consts::TAU;

pub const SAMPLE_RATE: u32 = 24_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundCue {
    PetChirp { species: u8, variant: u8 },
    EatCrunch { final_bite: bool },
    BallBounce { rally: u32 },
    StarCatch { combo: u32, berry: bool },
    PineconeBonk,
    MelodyNote { orb: u8 },
    MelodyRoundClear,
    MelodyWrong,
    MusicBoxLullaby,
    CoinChime,
    QuestComplete,
    LevelUp,
    UiTap,
    UiBack,
    LampClick { on: bool },
    WaterDrop,
    ShootingStarWish,
    CrystalChime,
    FriendArrival,
    PostcardChime,
    BreezeChime { with_furin: bool },
    ToyPlay { toy: u8 },
    BattleHit { super_eff: bool },
    BattleHeal,
    BattleBuff,
    BattleFaint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum HapticCue {
    LightTick = 1,
    SoftPurr = 2,
    Bounce = 3,
    Sparkle = 4,
    Bonk = 5,
    Chime = 6,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Wave {
    Sine,
    Triangle,
    Bell,
    Noise,
}

#[derive(Clone, Copy)]
struct Voice {
    active: bool,
    wave: Wave,
    delay: u32,
    pos: u32,
    attack: u32,
    dur: u32,
    freq0: f32,
    freq1: f32,
    phase: f32,
    phase2: f32,
    gain: f32,
}

impl Voice {
    const fn empty() -> Self {
        Voice {
            active: false,
            wave: Wave::Sine,
            delay: 0,
            pos: 0,
            attack: 1,
            dur: 1,
            freq0: 440.0,
            freq1: 440.0,
            phase: 0.0,
            phase2: 0.0,
            gain: 0.0,
        }
    }
}

const MAX_VOICES: usize = 32;

/// Pure-Rust polyphonic soft cozy synthesizer (zero external crates).
pub struct Synth {
    voices: [Voice; MAX_VOICES],
    lp_state: f32,
    rain_lp1: f32,
    rain_lp2: f32,
    rain_env: f32,
    rain_target: f32,
    noise_seed: u32,
    muted: bool,
}

impl Synth {
    pub fn new() -> Self {
        Synth {
            voices: [Voice::empty(); MAX_VOICES],
            lp_state: 0.0,
            rain_lp1: 0.0,
            rain_lp2: 0.0,
            rain_env: 0.0,
            rain_target: 0.0,
            noise_seed: 0x1234_5679,
            muted: false,
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted {
            for v in &mut self.voices {
                v.active = false;
            }
            self.rain_env = 0.0;
        }
    }

    pub fn set_rain(&mut self, active: bool) {
        self.rain_target = if active { 1.0 } else { 0.0 };
    }

    #[inline]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.noise_seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.noise_seed = x;
        ((x as i32) as f32) * (1.0 / 2_147_483_648.0)
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn(&mut self, wave: Wave, delay_ms: u32, attack_ms: u32, dur_ms: u32, freq0: f32, freq1: f32, gain: f32) {
        if self.muted {
            return;
        }
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                // Evict the oldest nearly-finished voice
                self.voices
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, v)| v.pos)
                    .map_or(0, |(i, _)| i)
            });
        let sr = SAMPLE_RATE as u64;
        let delay = (delay_ms as u64 * sr / 1000) as u32;
        let attack = ((attack_ms as u64 * sr / 1000) as u32).max(16);
        let dur = ((dur_ms as u64 * sr / 1000) as u32).max(attack + 32);
        self.voices[slot] = Voice {
            active: true,
            wave,
            delay,
            pos: 0,
            attack,
            dur,
            freq0,
            freq1,
            phase: 0.0,
            phase2: 0.0,
            gain,
        };
    }

    pub fn trigger(&mut self, cue: SoundCue) {
        if self.muted {
            return;
        }
        // Pentatonic scale notes (C5, D5, E5, G5, A5, C6, D6, E6)
        const PENTA: [f32; 8] = [523.25, 587.33, 659.25, 783.99, 880.00, 1046.50, 1174.66, 1318.51];

        match cue {
            SoundCue::PetChirp { species, variant } => {
                let vshift = match variant % 3 {
                    1 => 1.06,
                    2 => 0.95,
                    _ => 1.0,
                };
                match species % 29 {
                    // Kodama: hollow woody forest rattle-knock + airy bamboo flute chime
                    27 => {
                        let base = 440.0 * vshift;
                        self.spawn(Wave::Triangle, 0, 2, 48, base * 1.35, base * 0.92, 0.21);
                        self.spawn(Wave::Triangle, 58, 2, 52, base * 1.55, base * 1.04, 0.19);
                        self.spawn(Wave::Sine, 105, 8, 210, base * 1.5, base * 1.52, 0.15);
                    }
                    // Kuro: crystalline nocturnal fox-bell chirp & icy fifth shimmer
                    28 => {
                        let base = 698.46 * vshift;
                        self.spawn(Wave::Triangle, 0, 3, 90, base * 0.85, base * 1.18, 0.19);
                        self.spawn(Wave::Bell, 55, 4, 260, base * 1.5, base * 1.49, 0.18);
                    }
                    // Stack: sweet rising 3-bean pastel chime chord
                    25 => {
                        let base = 523.25 * vshift;
                        self.spawn(Wave::Bell, 0, 3, 140, base, base, 0.17);
                        self.spawn(Wave::Bell, 50, 3, 160, base * 1.25, base * 1.25, 0.18);
                        self.spawn(Wave::Bell, 100, 3, 210, base * 1.5, base * 1.5, 0.19);
                    }
                    // Noodle: unhinged rubbery spring-boing gremlin warble
                    26 => {
                        let base = 370.0 * vshift;
                        self.spawn(Wave::Triangle, 0, 2, 85, base, base * 2.55, 0.22);
                        self.spawn(Wave::Sine, 70, 2, 95, base * 2.1, base * 0.92, 0.18);
                        self.spawn(Wave::Triangle, 145, 2, 70, base * 1.4, base * 3.1, 0.17);
                    }
                    // Terrarium Umbi: soft dewy glass-forest chime
                    21 => {
                        let base = 587.33 * vshift;
                        self.spawn(Wave::Sine, 0, 6, 110, base, base * 1.32, 0.19);
                        self.spawn(Wave::Bell, 55, 4, 210, base * 1.5, base * 1.5, 0.16);
                    }
                    // Astrolabe Umbi: metallic celestial ring shimmer
                    22 => {
                        let base = 880.0 * vshift;
                        self.spawn(Wave::Bell, 0, 3, 280, base, base * 1.01, 0.19);
                        self.spawn(Wave::Bell, 70, 3, 300, base * 1.25, base * 1.25, 0.16);
                    }
                    // Snowglobe Umbi: crystalline winter celesta twinkle
                    23 => {
                        let base = 987.77 * vshift;
                        self.spawn(Wave::Bell, 0, 3, 220, base, base, 0.17);
                        self.spawn(Wave::Bell, 55, 3, 260, base * 1.335, base * 1.335, 0.16);
                    }
                    // Nixie Umbi: warm analog tube hum-chirp
                    24 => {
                        let base = 392.0 * vshift;
                        self.spawn(Wave::Triangle, 0, 10, 180, base, base * 1.18, 0.22);
                        self.spawn(Wave::Sine, 50, 8, 220, base * 1.5, base * 1.52, 0.16);
                    }
                    // Bright playful sprouts & critters: Bellcap, Mochi, Honey, Fawn
                    0 | 7 | 9 | 13 => {
                        let base = 620.0 * vshift;
                        self.spawn(Wave::Triangle, 0, 8, 120, base, base * 1.24, 0.22);
                        self.spawn(Wave::Sine, 70, 6, 130, base * 1.28, base * 1.48, 0.17);
                    }
                    // Crystalline / glassy chimes: Jelly, Spirit, Frost, Comet, Crescent, Furin
                    2 | 6 | 8 | 11 | 16 | 19 => {
                        let base = (740.0 + (species as f32 % 4.0) * 60.0) * vshift;
                        self.spawn(Wave::Bell, 0, 4, 240, base, base * 1.02, 0.20);
                        self.spawn(Wave::Sine, 65, 5, 220, base * 1.25, base * 1.25, 0.14);
                    }
                    // Warm low cozy loungers: Mushroom, Teacup, Hedgehog, Capybara, Bamboo
                    4 | 10 | 12 | 14 | 20 => {
                        let base = 310.0 * vshift;
                        self.spawn(Wave::Triangle, 0, 14, 175, base, base * 1.15, 0.24);
                        self.spawn(Wave::Sine, 90, 12, 160, base * 1.12, base * 1.25, 0.18);
                    }
                    // Magical / mystical / brisk: Dusk, Lantern, Origami, Kitsune, Kirin, Witch
                    _ => {
                        let base = 495.0 * vshift;
                        self.spawn(Wave::Bell, 0, 6, 150, base, base * 1.18, 0.19);
                        self.spawn(Wave::Triangle, 75, 6, 170, base * 1.33, base * 1.5, 0.16);
                    }
                }
            }
            SoundCue::EatCrunch { final_bite } => {
                self.spawn(Wave::Noise, 0, 2, 55, 1.0, 1.0, 0.18);
                self.spawn(Wave::Triangle, 8, 3, 65, 290.0, 190.0, 0.14);
                if final_bite {
                    self.spawn(Wave::Bell, 70, 5, 180, PENTA[2], PENTA[2], 0.17);
                    self.spawn(Wave::Bell, 140, 5, 220, PENTA[5], PENTA[5], 0.19);
                }
            }
            SoundCue::BallBounce { rally } => {
                let idx = (rally as usize).min(PENTA.len() - 1);
                let f = PENTA[idx] * 0.65;
                self.spawn(Wave::Triangle, 0, 3, 115, f * 0.78, f * 1.12, 0.24);
                if rally >= 3 {
                    self.spawn(Wave::Bell, 24, 4, 140, PENTA[idx], PENTA[idx], 0.12);
                }
            }
            SoundCue::StarCatch { combo, berry } => {
                let idx = (combo as usize) % PENTA.len();
                let f = PENTA[idx];
                self.spawn(Wave::Bell, 0, 3, 210, f, f * 1.01, 0.22);
                if berry {
                    self.spawn(Wave::Bell, 55, 4, 240, f * 1.25, f * 1.25, 0.18);
                }
            }
            SoundCue::PineconeBonk => {
                self.spawn(Wave::Triangle, 0, 2, 130, 195.0, 92.0, 0.28);
                self.spawn(Wave::Noise, 0, 2, 50, 1.0, 1.0, 0.14);
            }
            SoundCue::MelodyNote { orb } => {
                // Warm celesta pentatonic pitches: C5, D5, E5, G5
                let f = PENTA[(orb as usize) % 4];
                self.spawn(Wave::Bell, 0, 4, 340, f, f, 0.25);
                self.spawn(Wave::Sine, 0, 8, 300, f * 0.5, f * 0.5, 0.11);
            }
            SoundCue::MelodyRoundClear => {
                for (i, &f) in [PENTA[0], PENTA[2], PENTA[3], PENTA[5]].iter().enumerate() {
                    self.spawn(Wave::Bell, i as u32 * 70, 4, 260, f, f, 0.19);
                }
            }
            SoundCue::MelodyWrong => {
                self.spawn(Wave::Triangle, 0, 8, 190, 330.0, 305.0, 0.21);
                self.spawn(Wave::Triangle, 140, 8, 260, 262.0, 235.0, 0.19);
            }
            SoundCue::MusicBoxLullaby => {
                // Cozy 16-note wind-up music box tune with gentle ritardando at the end
                let notes: &[(u32, usize)] = &[
                    (0, 0),
                    (220, 2),
                    (440, 3),
                    (660, 4),
                    (920, 3),
                    (1140, 2),
                    (1360, 1),
                    (1620, 2),
                    (1840, 3),
                    (2060, 5),
                    (2320, 4),
                    (2560, 3),
                    (2820, 2),
                    (3120, 1),
                    (3460, 0),
                ];
                for &(ms, idx) in notes {
                    let f = PENTA[idx];
                    self.spawn(Wave::Bell, ms, 3, 360, f, f, 0.16);
                }
            }
            SoundCue::CoinChime => {
                self.spawn(Wave::Bell, 0, 3, 170, 987.77, 987.77, 0.18);
                self.spawn(Wave::Bell, 65, 3, 240, 1318.51, 1318.51, 0.20);
            }
            SoundCue::QuestComplete => {
                for (i, &f) in [523.25, 659.25, 783.99, 1046.50].iter().enumerate() {
                    self.spawn(Wave::Bell, i as u32 * 65, 4, 280, f, f, 0.20);
                }
            }
            SoundCue::LevelUp => {
                for (i, &f) in [523.25, 587.33, 659.25, 783.99, 1046.50].iter().enumerate() {
                    self.spawn(Wave::Bell, i as u32 * 70, 4, 320, f, f, 0.21);
                }
            }
            SoundCue::UiTap => {
                self.spawn(Wave::Triangle, 0, 2, 42, 660.0, 740.0, 0.12);
            }
            SoundCue::UiBack => {
                self.spawn(Wave::Triangle, 0, 2, 46, 520.0, 410.0, 0.11);
            }
            SoundCue::LampClick { on } => {
                let (f0, f1) = if on { (420.0, 610.0) } else { (560.0, 360.0) };
                self.spawn(Wave::Triangle, 0, 2, 55, f0, f1, 0.16);
            }
            SoundCue::WaterDrop => {
                self.spawn(Wave::Sine, 0, 3, 95, 540.0, 1060.0, 0.18);
                self.spawn(Wave::Sine, 80, 3, 110, 680.0, 1240.0, 0.15);
            }
            SoundCue::ShootingStarWish => {
                for (i, &f) in [783.99, 987.77, 1174.66, 1567.98].iter().enumerate() {
                    self.spawn(Wave::Bell, i as u32 * 55, 3, 320, f, f * 1.01, 0.18);
                }
            }
            SoundCue::CrystalChime => {
                self.spawn(Wave::Bell, 0, 5, 380, 659.25, 662.0, 0.18);
                self.spawn(Wave::Bell, 90, 5, 420, 987.77, 990.0, 0.15);
            }
            SoundCue::FriendArrival => {
                self.spawn(Wave::Bell, 0, 4, 210, 587.33, 587.33, 0.19);
                self.spawn(Wave::Bell, 95, 4, 240, 880.00, 880.00, 0.21);
                self.spawn(Wave::Bell, 195, 4, 300, 1174.66, 1174.66, 0.18);
            }
            SoundCue::PostcardChime => {
                self.spawn(Wave::Bell, 0, 4, 190, 659.25, 659.25, 0.16);
                self.spawn(Wave::Bell, 85, 4, 250, 987.77, 987.77, 0.18);
            }
            SoundCue::BreezeChime { with_furin } => {
                self.spawn(Wave::Noise, 0, 45, 260, 1.0, 1.0, 0.06);
                if with_furin {
                    self.spawn(Wave::Bell, 25, 3, 320, 1318.51, 1318.51, 0.16);
                    self.spawn(Wave::Bell, 130, 3, 350, 1567.98, 1567.98, 0.14);
                    self.spawn(Wave::Bell, 255, 3, 380, 1174.66, 1174.66, 0.13);
                }
            }
            SoundCue::ToyPlay { toy } => match toy % 6 {
                // Rubber Ducky: cute double squeak
                0 => {
                    self.spawn(Wave::Sine, 0, 4, 85, 860.0, 1380.0, 0.20);
                    self.spawn(Wave::Sine, 100, 4, 95, 920.0, 1480.0, 0.18);
                }
                // Yarn Ball: soft playful pluck bounce
                1 => {
                    self.spawn(Wave::Triangle, 0, 2, 120, 392.0, 523.25, 0.20);
                    self.spawn(Wave::Bell, 70, 3, 160, 659.25, 659.25, 0.14);
                }
                // Wooden Train: cheerful two-tone choo-choo whistle
                2 => {
                    self.spawn(Wave::Triangle, 0, 8, 130, 587.33, 587.33, 0.16);
                    self.spawn(Wave::Sine, 0, 8, 130, 739.99, 739.99, 0.14);
                    self.spawn(Wave::Triangle, 145, 8, 170, 587.33, 587.33, 0.16);
                    self.spawn(Wave::Sine, 145, 8, 170, 739.99, 739.99, 0.14);
                }
                // Wind-Up Robot: retro cozy chiptune bleep-bloop
                3 => {
                    self.spawn(Wave::Triangle, 0, 2, 70, 784.0, 784.0, 0.18);
                    self.spawn(Wave::Triangle, 75, 2, 70, 1046.5, 1046.5, 0.18);
                    self.spawn(Wave::Triangle, 150, 2, 110, 1318.5, 1174.7, 0.16);
                }
                // Plush Teddy: warm cuddly lullaby third
                4 => {
                    self.spawn(Wave::Bell, 0, 5, 220, 523.25, 523.25, 0.17);
                    self.spawn(Wave::Bell, 85, 5, 280, 659.25, 659.25, 0.19);
                }
                // Star Scope: twinkling starry arpeggio
                _ => {
                    self.spawn(Wave::Bell, 0, 3, 220, 880.0, 880.0, 0.15);
                    self.spawn(Wave::Bell, 65, 3, 250, 1174.66, 1174.66, 0.16);
                    self.spawn(Wave::Bell, 135, 3, 320, 1567.98, 1567.98, 0.17);
                }
            },
            SoundCue::BattleHit { super_eff } => {
                self.spawn(Wave::Noise, 0, 2, 75, 0.0, 0.0, 0.24);
                self.spawn(Wave::Triangle, 0, 2, 115, 240.0, 95.0, 0.26);
                if super_eff {
                    self.spawn(Wave::Bell, 55, 2, 160, 880.0, 1174.66, 0.20);
                    self.spawn(Wave::Bell, 120, 2, 220, 1318.5, 1318.5, 0.19);
                }
            }
            SoundCue::BattleHeal => {
                self.spawn(Wave::Bell, 0, 4, 180, 523.25, 523.25, 0.17);
                self.spawn(Wave::Bell, 70, 4, 190, 659.25, 659.25, 0.18);
                self.spawn(Wave::Bell, 140, 4, 240, 783.99, 783.99, 0.20);
                self.spawn(Wave::Bell, 210, 4, 300, 1046.5, 1046.5, 0.18);
            }
            SoundCue::BattleBuff => {
                self.spawn(Wave::Triangle, 0, 3, 100, 440.0, 587.33, 0.18);
                self.spawn(Wave::Bell, 75, 3, 180, 783.99, 987.77, 0.18);
            }
            SoundCue::BattleFaint => {
                self.spawn(Wave::Triangle, 0, 4, 140, 440.0, 392.0, 0.20);
                self.spawn(Wave::Triangle, 125, 4, 160, 349.23, 293.66, 0.20);
                self.spawn(Wave::Sine, 260, 5, 240, 246.94, 164.81, 0.18);
            }
        }
    }

    pub fn has_active_sound(&self) -> bool {
        !self.muted && (self.rain_env > 0.001 || self.rain_target > 0.0 || self.voices.iter().any(|v| v.active))
    }

    /// Render `out.len()` mono 16-bit PCM samples at `SAMPLE_RATE` (24 kHz).
    pub fn render_pcm(&mut self, out: &mut [i16]) {
        if self.muted {
            out.fill(0);
            return;
        }
        let inv_sr = 1.0 / SAMPLE_RATE as f32;
        for sample in out.iter_mut() {
            let mut mix = 0.0f32;

            // 1. Active synth voices
            for i in 0..MAX_VOICES {
                if !self.voices[i].active {
                    continue;
                }
                if self.voices[i].delay > 0 {
                    self.voices[i].delay -= 1;
                    continue;
                }
                let v = &mut self.voices[i];
                let t = v.pos as f32 / v.dur.max(1) as f32;
                let env = if v.pos < v.attack {
                    v.pos as f32 / v.attack as f32
                } else {
                    let rem = 1.0 - ((v.pos - v.attack) as f32 / (v.dur - v.attack).max(1) as f32);
                    rem * rem
                };
                let freq = v.freq0 + (v.freq1 - v.freq0) * t;
                let raw = match v.wave {
                    Wave::Sine => {
                        v.phase = (v.phase + freq * inv_sr) % 1.0;
                        (v.phase * TAU).sin()
                    }
                    Wave::Triangle => {
                        v.phase = (v.phase + freq * inv_sr) % 1.0;
                        4.0 * (v.phase - 0.5).abs() - 1.0
                    }
                    Wave::Bell => {
                        v.phase = (v.phase + freq * inv_sr) % 1.0;
                        v.phase2 = (v.phase2 + freq * 2.0 * inv_sr) % 1.0;
                        let overtone_env = (1.0 - t).powi(3);
                        (v.phase * TAU).sin() * 0.78 + (v.phase2 * TAU).sin() * 0.28 * overtone_env
                    }
                    Wave::Noise => 0.0,
                };
                let wave_val = if v.wave == Wave::Noise {
                    let gain = v.gain;
                    let pos = v.pos + 1;
                    let dur = v.dur;
                    v.pos = pos;
                    if pos >= dur {
                        v.active = false;
                    }
                    let n = self.next_noise();
                    mix += n * env * gain;
                    continue;
                } else {
                    raw
                };
                mix += wave_val * env * v.gain;
                v.pos += 1;
                if v.pos >= v.dur {
                    v.active = false;
                }
            }

            // 2. Subtle cozy rain patter bed when raining
            let diff = self.rain_target - self.rain_env;
            if diff.abs() > 0.0001 {
                self.rain_env += diff * 0.0012;
            }
            if self.rain_env > 0.001 {
                let n = self.next_noise();
                // Two-stage soft lowpass gives warm cozy window rain hiss
                self.rain_lp1 += (n - self.rain_lp1) * 0.14;
                self.rain_lp2 += (self.rain_lp1 - self.rain_lp2) * 0.09;
                mix += self.rain_lp2 * 0.12 * self.rain_env;
            }

            // 3. Warm master lowpass + soft tanh-like limiter
            self.lp_state += (mix - self.lp_state) * 0.48;
            let limited = (self.lp_state * 0.92) / (1.0 + self.lp_state.abs() * 0.35);
            *sample = (limited.clamp(-1.0, 1.0) * 30_000.0) as i16;
        }
    }
}

impl Default for Synth {
    fn default() -> Self {
        Self::new()
    }
}

// ---- Linux / Denial OS zero-dependency audio & haptic backends --------------

#[cfg(all(unix, not(target_os = "android")))]
pub mod linux {
    use super::{HapticCue, SAMPLE_RATE, SoundCue, Synth};
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    const RTLD_LAZY: c_int = 1;
    const PA_STREAM_PLAYBACK: c_int = 1;
    const PA_SAMPLE_S16LE: c_int = 3;

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    struct PaBufferAttr {
        maxlength: u32,
        tlength: u32,
        prebuf: u32,
        minreq: u32,
        fragsize: u32,
    }

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    enum AudioSink {
        Pulse {
            lib: *mut c_void,
            handle: *mut c_void,
            write_fn: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int,
            free_fn: unsafe extern "C" fn(*mut c_void),
        },
        Alsa {
            lib: *mut c_void,
            handle: *mut c_void,
            writei_fn: unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> isize,
            prepare_fn: unsafe extern "C" fn(*mut c_void) -> c_int,
            close_fn: unsafe extern "C" fn(*mut c_void) -> c_int,
        },
    }

    impl AudioSink {
        fn open() -> Option<Self> {
            Self::open_pulse().or_else(Self::open_alsa)
        }

        fn open_pulse() -> Option<Self> {
            unsafe {
                let name = CString::new("libpulse-simple.so.0").ok()?;
                let lib = dlopen(name.as_ptr(), RTLD_LAZY);
                if lib.is_null() {
                    return None;
                }
                let sym_new = dlsym(lib, c"pa_simple_new".as_ptr());
                let sym_write = dlsym(lib, c"pa_simple_write".as_ptr());
                let sym_free = dlsym(lib, c"pa_simple_free".as_ptr());
                if sym_new.is_null() || sym_write.is_null() || sym_free.is_null() {
                    dlclose(lib);
                    return None;
                }
                type PaNew = unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    c_int,
                    *const c_char,
                    *const c_char,
                    *const PaSampleSpec,
                    *const c_void,
                    *const PaBufferAttr,
                    *mut c_int,
                ) -> *mut c_void;
                let new_fn: PaNew = core::mem::transmute(sym_new);
                let write_fn: unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int =
                    core::mem::transmute(sym_write);
                let free_fn: unsafe extern "C" fn(*mut c_void) = core::mem::transmute(sym_free);

                let spec = PaSampleSpec { format: PA_SAMPLE_S16LE, rate: SAMPLE_RATE, channels: 1 };
                // Low-latency ~40ms buffer so taps & Melody Orbs feel snappy
                let bytes_40ms = (SAMPLE_RATE / 25) * 2;
                let attr = PaBufferAttr {
                    maxlength: bytes_40ms * 4,
                    tlength: bytes_40ms,
                    prebuf: u32::MAX,
                    minreq: u32::MAX,
                    fragsize: u32::MAX,
                };
                let mut err: c_int = 0;
                let handle = new_fn(
                    core::ptr::null(),
                    c"UpaAOD".as_ptr(),
                    PA_STREAM_PLAYBACK,
                    core::ptr::null(),
                    c"Cozy Pet".as_ptr(),
                    &spec,
                    core::ptr::null(),
                    &attr,
                    &mut err,
                );
                if handle.is_null() {
                    dlclose(lib);
                    return None;
                }
                Some(AudioSink::Pulse { lib, handle, write_fn, free_fn })
            }
        }

        fn open_alsa() -> Option<Self> {
            unsafe {
                let name = CString::new("libasound.so.2").ok()?;
                let lib = dlopen(name.as_ptr(), RTLD_LAZY);
                if lib.is_null() {
                    return None;
                }
                let sym_open = dlsym(lib, c"snd_pcm_open".as_ptr());
                let sym_params = dlsym(lib, c"snd_pcm_set_params".as_ptr());
                let sym_writei = dlsym(lib, c"snd_pcm_writei".as_ptr());
                let sym_prepare = dlsym(lib, c"snd_pcm_prepare".as_ptr());
                let sym_close = dlsym(lib, c"snd_pcm_close".as_ptr());
                if sym_open.is_null()
                    || sym_params.is_null()
                    || sym_writei.is_null()
                    || sym_prepare.is_null()
                    || sym_close.is_null()
                {
                    dlclose(lib);
                    return None;
                }
                let open_fn: unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int =
                    core::mem::transmute(sym_open);
                let params_fn: unsafe extern "C" fn(*mut c_void, c_int, c_int, u32, u32, c_int, u32) -> c_int =
                    core::mem::transmute(sym_params);
                let writei_fn: unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> isize =
                    core::mem::transmute(sym_writei);
                let prepare_fn: unsafe extern "C" fn(*mut c_void) -> c_int = core::mem::transmute(sym_prepare);
                let close_fn: unsafe extern "C" fn(*mut c_void) -> c_int = core::mem::transmute(sym_close);

                let mut handle: *mut c_void = core::ptr::null_mut();
                if open_fn(&mut handle, c"default".as_ptr(), 0, 0) < 0 || handle.is_null() {
                    dlclose(lib);
                    return None;
                }
                // SND_PCM_FORMAT_S16_LE = 2, SND_PCM_ACCESS_RW_INTERLEAVED = 3
                if params_fn(handle, 2, 3, 1, SAMPLE_RATE, 1, 60_000) < 0 {
                    close_fn(handle);
                    dlclose(lib);
                    return None;
                }
                Some(AudioSink::Alsa { lib, handle, writei_fn, prepare_fn, close_fn })
            }
        }

        fn write(&mut self, pcm: &[i16]) -> bool {
            unsafe {
                match self {
                    AudioSink::Pulse { handle, write_fn, .. } => {
                        let mut err = 0;
                        write_fn(*handle, pcm.as_ptr() as *const c_void, std::mem::size_of_val(pcm), &mut err) >= 0
                    }
                    AudioSink::Alsa { handle, writei_fn, prepare_fn, .. } => {
                        let res = writei_fn(*handle, pcm.as_ptr() as *const c_void, pcm.len());
                        if res < 0 {
                            let _ = prepare_fn(*handle);
                            writei_fn(*handle, pcm.as_ptr() as *const c_void, pcm.len()) >= 0
                        } else {
                            true
                        }
                    }
                }
            }
        }
    }

    impl Drop for AudioSink {
        fn drop(&mut self) {
            unsafe {
                match self {
                    AudioSink::Pulse { lib, handle, free_fn, .. } => {
                        free_fn(*handle);
                        dlclose(*lib);
                    }
                    AudioSink::Alsa { lib, handle, close_fn, .. } => {
                        close_fn(*handle);
                        dlclose(*lib);
                    }
                }
            }
        }
    }

    const CHUNK_SAMPLES: usize = 512; // ~21.3ms chunks at 24 kHz
    const IDLE_CLOSE_AFTER: Duration = Duration::from_secs(4);
    const REOPEN_BACKOFF: Duration = Duration::from_secs(1);

    /// Background audio playback engine: lives ONLY while the interactive window is open.
    pub struct LinuxAudio {
        synth: Arc<Mutex<Synth>>,
        wake: Arc<Condvar>,
        stop: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl LinuxAudio {
        pub fn new() -> Self {
            LinuxAudio {
                synth: Arc::new(Mutex::new(Synth::new())),
                wake: Arc::new(Condvar::new()),
                stop: Arc::new(AtomicBool::new(false)),
                thread: None,
            }
        }

        pub fn start(&mut self) {
            if self.thread.is_some() {
                return;
            }
            self.stop.store(false, Ordering::SeqCst);
            let synth = Arc::clone(&self.synth);
            let wake = Arc::clone(&self.wake);
            let stop = Arc::clone(&self.stop);
            self.thread = thread::Builder::new()
                .name("upaaod-audio".into())
                .spawn(move || {
                    let mut sink: Option<AudioSink> = None;
                    let mut idle_since: Option<Instant> = None;
                    let mut reopen_after: Option<Instant> = None;
                    let mut buf = [0i16; CHUNK_SAMPLES];

                    while !stop.load(Ordering::Acquire) {
                        enum Action {
                            WriteChunk,
                            DropSink,
                            OpenSink,
                            Continue,
                            Break,
                        }

                        let action = {
                            let Ok(mut s) = synth.lock() else { break };
                            if stop.load(Ordering::Acquire) {
                                Action::Break
                            } else if s.is_muted() {
                                if sink.is_some() {
                                    Action::DropSink
                                } else {
                                    drop(wake.wait(s));
                                    Action::Continue
                                }
                            } else if s.has_active_sound() {
                                idle_since = None;
                                if sink.is_none() {
                                    if let Some(when) = reopen_after {
                                        let now = Instant::now();
                                        if now < when {
                                            drop(wake.wait_timeout(s, when.saturating_duration_since(now)));
                                            Action::Continue
                                        } else {
                                            Action::OpenSink
                                        }
                                    } else {
                                        Action::OpenSink
                                    }
                                } else {
                                    s.render_pcm(&mut buf);
                                    Action::WriteChunk
                                }
                            } else if sink.is_some() {
                                let since = *idle_since.get_or_insert_with(Instant::now);
                                if since.elapsed() >= IDLE_CLOSE_AFTER {
                                    Action::DropSink
                                } else {
                                    buf.fill(0);
                                    Action::WriteChunk
                                }
                            } else {
                                drop(wake.wait(s));
                                Action::Continue
                            }
                        };

                        match action {
                            Action::Break => break,
                            Action::Continue => continue,
                            Action::DropSink => {
                                sink = None;
                                idle_since = None;
                            }
                            Action::OpenSink => match AudioSink::open() {
                                Some(opened) => {
                                    sink = Some(opened);
                                    reopen_after = None;
                                    idle_since = None;
                                }
                                None => {
                                    reopen_after = Some(Instant::now() + REOPEN_BACKOFF);
                                }
                            },
                            Action::WriteChunk => {
                                if let Some(ref mut sk) = sink
                                    && !sk.write(&buf)
                                {
                                    sink = None;
                                    idle_since = None;
                                    reopen_after = Some(Instant::now() + REOPEN_BACKOFF);
                                }
                            }
                        }
                    }
                })
                .ok();
        }

        pub fn stop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Ok(_guard) = self.synth.lock() {
                self.wake.notify_all();
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }

        pub fn set_muted(&self, muted: bool) {
            if let Ok(mut s) = self.synth.lock()
                && s.is_muted() != muted
            {
                s.set_muted(muted);
                self.wake.notify_one();
            }
        }

        pub fn set_rain(&self, active: bool) {
            if let Ok(mut s) = self.synth.lock() {
                let was_active = s.rain_target > 0.0;
                if was_active != active {
                    s.set_rain(active);
                    if active && !s.is_muted() {
                        self.wake.notify_one();
                    }
                }
            }
        }

        pub fn play(&self, cue: SoundCue) {
            if let Ok(mut s) = self.synth.lock() {
                s.trigger(cue);
                if s.has_active_sound() {
                    self.wake.notify_one();
                }
            }
        }
    }

    impl Default for LinuxAudio {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for LinuxAudio {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// Non-blocking rate-limited Denial OS `hapticctl` dispatcher (zero cost when absent).
    pub struct LinuxHaptics {
        tx: Option<mpsc::SyncSender<HapticCue>>,
    }

    impl LinuxHaptics {
        pub fn new() -> Self {
            let bin = find_hapticctl();
            let Some(bin_path) = bin else {
                return LinuxHaptics { tx: None };
            };
            let (tx, rx) = mpsc::sync_channel::<HapticCue>(8);
            let _ = thread::Builder::new().name("upaaod-haptics".into()).spawn(move || {
                let mut last: Option<Instant> = None;
                let mut has_effects = true;
                while let Ok(cue) = rx.recv() {
                    if last.is_some_and(|t| t.elapsed() < Duration::from_millis(45)) {
                        continue;
                    }
                    last = Some(Instant::now());
                    let ok = if has_effects {
                        let args: &[&str] = match cue {
                            HapticCue::LightTick => &["effect", "tick", "0.35"],
                            HapticCue::SoftPurr => &["effect", "texture-tick", "0.45"],
                            HapticCue::Bounce => &["effect", "click", "0.55"],
                            HapticCue::Sparkle => &["effect", "tick", "0.55"],
                            HapticCue::Bonk => &["effect", "heavy-click", "0.65"],
                            HapticCue::Chime => &["effect", "click", "0.45"],
                        };
                        let res = Command::new(&bin_path)
                            .args(args)
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status()
                            .is_ok_and(|s| s.success());
                        if !res {
                            has_effects = false;
                        }
                        res
                    } else {
                        false
                    };
                    if !ok {
                        // Fallback for evdev actuators without stored wavetable effects
                        let (ms, amp) = match cue {
                            HapticCue::LightTick => ("12", "0.35"),
                            HapticCue::SoftPurr => ("18", "0.40"),
                            HapticCue::Bounce => ("20", "0.55"),
                            HapticCue::Sparkle => ("16", "0.50"),
                            HapticCue::Bonk => ("34", "0.70"),
                            HapticCue::Chime => ("14", "0.45"),
                        };
                        let _ = Command::new(&bin_path)
                            .args(["vibrate", ms, amp])
                            .stdin(Stdio::null())
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .status();
                    }
                }
            });
            LinuxHaptics { tx: Some(tx) }
        }

        pub fn trigger(&self, cue: HapticCue) {
            if let Some(tx) = &self.tx {
                let _ = tx.try_send(cue);
            }
        }
    }

    impl Default for LinuxHaptics {
        fn default() -> Self {
            Self::new()
        }
    }

    fn find_hapticctl() -> Option<String> {
        for cand in ["/usr/bin/hapticctl", "/usr/local/bin/hapticctl"] {
            if Path::new(cand).is_file() {
                return Some(cand.to_owned());
            }
        }
        if let Ok(path) = std::env::var("PATH") {
            for dir in path.split(':') {
                let p = Path::new(dir).join("hapticctl");
                if p.is_file() {
                    return Some(p.to_string_lossy().into_owned());
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synth_produces_nonzero_pcm_and_respects_mute() {
        let mut s = Synth::new();
        let mut buf = [0i16; 1024];
        s.trigger(SoundCue::MelodyNote { orb: 2 });
        s.render_pcm(&mut buf);
        assert!(buf.iter().any(|&v| v.abs() > 100), "melody note should render audible PCM");

        s.set_muted(true);
        s.trigger(SoundCue::MusicBoxLullaby);
        s.render_pcm(&mut buf);
        assert!(buf.iter().all(|&v| v == 0), "muted synth must output silence");
    }

    #[test]
    fn synth_species_chirps_and_lullaby_render_cleanly() {
        let mut s = Synth::new();
        let mut buf = [0i16; 512];
        for sp in 0..29u8 {
            s.trigger(SoundCue::PetChirp { species: sp, variant: sp % 3 });
        }
        s.trigger(SoundCue::MusicBoxLullaby);
        s.set_rain(true);
        s.render_pcm(&mut buf);
        assert!(buf.iter().any(|&v| v != 0));
    }

    #[test]
    fn synth_idle_trigger_rain_and_mute_transitions() {
        let mut s = Synth::new();
        assert!(!s.has_active_sound(), "fresh synth must start idle");

        // Trigger a short UI tap (42ms = ~1008 samples at 24 kHz)
        s.trigger(SoundCue::UiTap);
        assert!(s.has_active_sound(), "triggered cue must mark synth active");
        let mut buf = [0i16; 512];
        let mut saw_nonzero = false;
        for _ in 0..8 {
            s.render_pcm(&mut buf);
            if buf.iter().any(|&v| v != 0) {
                saw_nonzero = true;
            }
        }
        assert!(saw_nonzero, "active cue should render nonzero PCM");
        assert!(!s.has_active_sound(), "synth must return to idle once short cue completes");

        // Rain activates synth and fades back to idle when turned off
        s.set_rain(true);
        assert!(s.has_active_sound());
        s.render_pcm(&mut buf);
        assert!(buf.iter().any(|&v| v != 0));
        s.set_rain(false);
        for _ in 0..32 {
            s.render_pcm(&mut buf);
        }
        assert!(!s.has_active_sound(), "rain should fade smoothly back to idle");

        // Muting immediately silences active voices and clears active flag
        s.trigger(SoundCue::MusicBoxLullaby);
        assert!(s.has_active_sound());
        s.set_muted(true);
        assert!(s.is_muted());
        assert!(!s.has_active_sound());
        s.render_pcm(&mut buf);
        assert!(buf.iter().all(|&v| v == 0));
    }
}
