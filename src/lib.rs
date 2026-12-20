//! Pure-Rust UpaAOD simulation and pixel-art renderer library.
//! Shared between the Denial OS Wayland daemon/app (`src/main.rs`) and the
//! Android interactive app + live home widget (`src/android_jni.rs`).

pub mod assets;
pub mod audio;
pub mod battle;
pub mod color;
pub mod font;
pub mod fx;
pub mod game;
pub mod hud;
pub mod light;
pub mod minigame;
pub mod net;
pub mod pet;
pub mod save;
pub mod scene;
pub mod sprite;

#[cfg(target_os = "android")]
pub mod android_jni;
