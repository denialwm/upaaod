//! Zero-dependency raw JNI bridge for the Android UpaAOD app and live Home
//! Screen status widget.
//!
//! Exposes `org.denialwm.upaaod.UpaNative` native methods backed directly by
//! UpaAOD's pure-Rust simulation and renderer.

use std::ffi::{CStr, CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::assets::{ROOM_H, ROOM_W};
use crate::audio::Synth;
use crate::game::Game;
use crate::hud::{Overlay, Viewport};
use crate::save;

const FPS: u64 = 60;
const DAY_S: i64 = 86_400;
const MINUTE_US: u64 = 60_000_000;
const AWAY_GAP_US: u64 = 90_000_000;

/// Process-global lock serializing save-file reads and writes across
/// `MainActivity` and Home Screen widget broadcasts (`UpaWidgetProvider` /
/// `UpaWidgetActionReceiver`).
///
/// Lock hierarchy (always acquired in this strict order to prevent deadlocks):
/// 1. `SAVE_IO_LOCK`
/// 2. `AndroidSession::state`
/// 3. `AndroidSession::synth`
static SAVE_IO_LOCK: Mutex<()> = Mutex::new(());

fn lock_save_io() -> MutexGuard<'static, ()> {
    SAVE_IO_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

type JNIEnv = *const *const *const c_void;
type JClass = *mut c_void;
type JString = *mut c_void;
type JIntArray = *mut c_void;
type JShortArray = *mut c_void;
type JBoolean = u8;
type JSize = i32;
type JInt = i32;
type JShort = i16;
type JLong = i64;
type JFloat = f32;

const JNI_FALSE: JBoolean = 0;
const JNI_TRUE: JBoolean = 1;

// Exact JNINativeInterface vtable indices (verified against NDK jni.h, ABI-frozen since JNI 1.1).
const IDX_NEW_STRING_UTF: usize = 167;
const IDX_GET_STRING_UTF_CHARS: usize = 169;
const IDX_RELEASE_STRING_UTF_CHARS: usize = 170;
const IDX_GET_ARRAY_LENGTH: usize = 171;
const IDX_SET_SHORT_ARRAY_REGION: usize = 210;
const IDX_SET_INT_ARRAY_REGION: usize = 211;

unsafe fn jni_fn<T: Copy>(env: JNIEnv, idx: usize) -> T {
    unsafe {
        let table = *env;
        let slot = table.add(idx);
        core::mem::transmute_copy::<*const c_void, T>(&*slot)
    }
}

unsafe fn jstring_to_string(env: JNIEnv, s: JString) -> Option<String> {
    if env.is_null() || s.is_null() {
        return None;
    }
    unsafe {
        let get: unsafe extern "C" fn(JNIEnv, JString, *mut JBoolean) -> *const c_char =
            jni_fn(env, IDX_GET_STRING_UTF_CHARS);
        let release: unsafe extern "C" fn(JNIEnv, JString, *const c_char) =
            jni_fn(env, IDX_RELEASE_STRING_UTF_CHARS);
        let ptr = get(env, s, core::ptr::null_mut());
        if ptr.is_null() {
            return None;
        }
        let out = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        release(env, s, ptr);
        Some(out)
    }
}

unsafe fn str_to_jstring(env: JNIEnv, s: &str) -> JString {
    if env.is_null() {
        return core::ptr::null_mut();
    }
    let Ok(cs) = CString::new(s) else {
        return core::ptr::null_mut();
    };
    unsafe {
        let new_utf: unsafe extern "C" fn(JNIEnv, *const c_char) -> JString =
            jni_fn(env, IDX_NEW_STRING_UTF);
        new_utf(env, cs.as_ptr())
    }
}

unsafe fn write_int_array(env: JNIEnv, dst: JIntArray, src: &[u32]) -> bool {
    if env.is_null() || dst.is_null() {
        return false;
    }
    unsafe {
        let get_len: unsafe extern "C" fn(JNIEnv, JIntArray) -> JSize =
            jni_fn(env, IDX_GET_ARRAY_LENGTH);
        let set_region: unsafe extern "C" fn(JNIEnv, JIntArray, JSize, JSize, *const JInt) =
            jni_fn(env, IDX_SET_INT_ARRAY_REGION);
        let cap = get_len(env, dst);
        if cap < src.len() as JSize {
            return false;
        }
        set_region(env, dst, 0, src.len() as JSize, src.as_ptr() as *const JInt);
        true
    }
}

unsafe fn write_short_array(env: JNIEnv, dst: JShortArray, src: &[i16]) -> bool {
    if env.is_null() || dst.is_null() {
        return false;
    }
    unsafe {
        let get_len: unsafe extern "C" fn(JNIEnv, JShortArray) -> JSize =
            jni_fn(env, IDX_GET_ARRAY_LENGTH);
        let set_region: unsafe extern "C" fn(JNIEnv, JShortArray, JSize, JSize, *const JShort) =
            jni_fn(env, IDX_SET_SHORT_ARRAY_REGION);
        let cap = get_len(env, dst);
        if cap < src.len() as JSize {
            return false;
        }
        set_region(env, dst, 0, src.len() as JSize, src.as_ptr());
        true
    }
}

fn local_seconds_with_offset(tz_offset_secs: i32) -> u32 {
    let now = save::unix_now() as i64;
    (now + tz_offset_secs as i64).rem_euclid(DAY_S) as u32
}

fn make_seed() -> u32 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.subsec_nanos()) ^ std::process::id()
}

struct GameState {
    game: Game,
    frame: u64,
    time_offset_us: u64,
    buf: Vec<u32>,
}

impl GameState {
    fn catch_up(&mut self, elapsed_us: u64, tz_offset_secs: i32) {
        let local_secs = local_seconds_with_offset(tz_offset_secs);
        let frame_at = |f: u64| -> u64 {
            ((u128::from(f) * 1_000_000) / u128::from(FPS)).min(u64::MAX as u128) as u64
        };
        let frame_for = |us: u64| -> u64 {
            ((u128::from(us) * u128::from(FPS)) / 1_000_000).min(u64::MAX as u128) as u64
        };

        let mut now = elapsed_us.saturating_sub(self.time_offset_us);
        let mut target_frame = frame_for(now);
        if target_frame > self.frame.saturating_add(FPS * 90) {
            let prev_now = frame_at(self.frame);
            let gap_us = now.saturating_sub(prev_now);
            if gap_us >= AWAY_GAP_US {
                self.game.set_time_of_day(prev_now, local_secs);
                let away_mins_u64 = gap_us / MINUTE_US;
                let away_mins = away_mins_u64.min(u32::MAX as u64) as u32;
                self.game.away(away_mins, make_seed());
                // Shift `time_offset_us` forward by the exact whole minutes handled by `away()`
                // so subsequent `game.tick()` calls never double-count those minutes while
                // preserving sub-minute remainders.
                self.time_offset_us = self
                    .time_offset_us
                    .saturating_add(away_mins_u64.saturating_mul(MINUTE_US));
                now = elapsed_us.saturating_sub(self.time_offset_us);
                target_frame = frame_for(now);
            }
            self.frame = self.frame.max(target_frame.saturating_sub(4));
        }

        self.game.set_time_of_day(now, local_secs);
        while frame_at(self.frame + 1) <= now {
            self.frame += 1;
            self.game.tick(frame_at(self.frame));
        }
    }
}

struct AndroidSession {
    state: Mutex<GameState>,
    synth: Mutex<Synth>,
}

impl AndroidSession {
    fn new(save_path: PathBuf, tz_offset_secs: i32) -> Self {
        let local = local_seconds_with_offset(tz_offset_secs);
        let seed = make_seed();
        let game = Game::new_with_save(4, local, seed, Some(save_path));
        let mut synth = Synth::new();
        synth.set_muted(game.is_muted());
        synth.set_rain(game.is_raining());
        AndroidSession {
            state: Mutex::new(GameState {
                game,
                frame: 0,
                time_offset_us: 0,
                buf: vec![0u32; (ROOM_W * ROOM_H) as usize],
            }),
            synth: Mutex::new(synth),
        }
    }
}

/// Borrow the live `AndroidSession` by shared reference only, so concurrent
/// calls from the UI thread and audio thread never create aliasing `&mut` UB.
unsafe fn session_ref<'a>(handle: JLong) -> Option<&'a AndroidSession> {
    if handle == 0 {
        None
    } else {
        Some(unsafe { &*(handle as *const AndroidSession) })
    }
}

/// Create a new native `AndroidSession` backed by the given save path.
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv` pointer and a valid
/// `jstring` (or null) for `save_path`. The returned non-zero handle must be
/// freed exactly once with `nativeDestroy` after all other calls using it stop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeCreate(
    env: JNIEnv,
    _cls: JClass,
    save_path: JString,
    tz_offset_secs: JInt,
) -> JLong {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(path_str) = (unsafe { jstring_to_string(env, save_path) }) else {
            return 0;
        };
        let _io = lock_save_io();
        let session = Box::new(AndroidSession::new(PathBuf::from(path_str), tz_offset_secs));
        Box::into_raw(session) as JLong
    }))
    .unwrap_or(0)
}

/// Destroy an `AndroidSession`, pausing multiplayer and saving state.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that is no
/// longer concurrently accessed by any thread (including the audio thread), and
/// must not be used again after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeDestroy(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if handle == 0 {
            return;
        }
        let _io = lock_save_io();
        let session = unsafe { Box::from_raw(handle as *mut AndroidSession) };
        if let Ok(mut st) = session.state.into_inner() {
            st.game.pause_multiplayer();
            st.game.save_now();
        }
    }));
}

/// Pause multiplayer and flush the current save when the activity backgrounds.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativePause(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let _io = lock_save_io();
        if let Ok(mut st) = session.state.lock() {
            st.game.pause_multiplayer();
            st.game.save_now();
        }
    }));
}

/// Reload the save file on resume if a Home Screen widget updated it.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeResume(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) -> JBoolean {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return JNI_FALSE;
        };
        let _io = lock_save_io();
        let Ok(mut st) = session.state.lock() else {
            return JNI_FALSE;
        };
        let reloaded = st.game.reload_save_if_newer();
        if let Ok(mut synth) = session.synth.lock() {
            synth.set_muted(st.game.is_muted());
            synth.set_rain(st.game.is_raining());
        }
        if reloaded { JNI_TRUE } else { JNI_FALSE }
    }))
    .unwrap_or(JNI_FALSE)
}

/// Persist the current game state to disk immediately.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeSave(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let _io = lock_save_io();
        if let Ok(mut st) = session.state.lock() {
            st.game.save_now();
        }
    }));
}

/// Handle an Android Back gesture/button press; returns `true` if consumed.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeHandleBack(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) -> JBoolean {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return JNI_FALSE;
        };
        let _io = lock_save_io();
        let Ok(mut st) = session.state.lock() else {
            return JNI_FALSE;
        };
        let handled = st.game.handle_back();
        if let Ok(mut synth) = session.synth.lock() {
            for cue in st.game.drain_sounds() {
                synth.trigger(cue);
            }
        }
        if handled { JNI_TRUE } else { JNI_FALSE }
    }))
    .unwrap_or(JNI_FALSE)
}

/// Advance the simulation and render a frame into `out_pixels` and `out_meta`.
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv`, valid `jintArray`
/// references (or null) for `out_pixels` and `out_meta`, and `handle` equal to
/// `0` or a live handle returned by `nativeCreate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeRenderFrame(
    env: JNIEnv,
    _cls: JClass,
    handle: JLong,
    win_w: JInt,
    win_h: JInt,
    tz_offset_secs: JInt,
    elapsed_us: JLong,
    out_pixels: JIntArray,
    out_meta: JIntArray,
) -> JInt {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return 0;
        };
        let io = lock_save_io();
        let Ok(mut st) = session.state.lock() else {
            return 0;
        };
        st.catch_up(elapsed_us.max(0) as u64, tz_offset_secs);
        drop(io);

        let vp = Viewport::compute(win_w.max(240), win_h.max(240));
        let st_ref = &mut *st;
        let (vis_h, night) = st_ref.game.render_app_unscaled(vp, &mut st_ref.buf);
        if vis_h <= 0 {
            return 0;
        }
        let px_count = (ROOM_W * vis_h) as usize;
        if px_count > st_ref.buf.len() {
            return 0;
        }
        if !(unsafe { write_int_array(env, out_pixels, &st_ref.buf[..px_count]) }) {
            return 0;
        }
        if let Ok(mut synth) = session.synth.lock() {
            synth.set_muted(st_ref.game.is_muted());
            synth.set_rain(st_ref.game.is_raining());
            for cue in st_ref.game.drain_sounds() {
                synth.trigger(cue);
            }
        }
        let haptic = st_ref.game.take_haptic().map_or(0u32, |h| h as u32);
        let lan_active = if st_ref.game.is_lan_active() { 1u32 } else { 0u32 };
        let meta = [vis_h as u32, vp.dst_x as u32, vp.dst_w as u32, night as u32, haptic, lan_active];
        let _ = unsafe { write_int_array(env, out_meta, &meta) };
        vis_h
    }))
    .unwrap_or(0)
}

/// Render `count` mono 16-bit PCM samples at 24 kHz for Android `AudioTrack`.
/// Returns `0` immediately without copying when the synth is silent so the
/// Android audio thread can idle and conserve battery.
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv`, a valid
/// `jshortArray` (or null) for `out_pcm`, and `handle` equal to `0` or a live
/// handle returned by `nativeCreate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeRenderAudio(
    env: JNIEnv,
    _cls: JClass,
    handle: JLong,
    out_pcm: JShortArray,
    count: JInt,
) -> JInt {
    catch_unwind(AssertUnwindSafe(|| {
        if count <= 0 {
            return 0;
        }
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return 0;
        };
        let n = (count as usize).min(2048);
        let mut pcm = [0i16; 2048];
        {
            let Ok(mut synth) = session.synth.lock() else {
                return 0;
            };
            if !synth.has_active_sound() {
                return 0;
            }
            synth.render_pcm(&mut pcm[..n]);
        }
        if unsafe { write_short_array(env, out_pcm, &pcm[..n]) } {
            n as JInt
        } else {
            0
        }
    }))
    .unwrap_or(0)
}

/// Handle interactive quick actions from the Android Home Screen widget (`1` = Pet, `2` = Snack).
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv` and a valid
/// `jstring` (or null) for `save_path`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeWidgetAction(
    env: JNIEnv,
    _cls: JClass,
    save_path: JString,
    tz_offset_secs: JInt,
    action: JInt,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(path_str) = (unsafe { jstring_to_string(env, save_path) }) else {
            return;
        };
        let _io = lock_save_io();
        let local = local_seconds_with_offset(tz_offset_secs);
        let seed = make_seed();
        let mut game = Game::new_with_save(4, local, seed, Some(PathBuf::from(path_str)));
        game.overlay = Overlay::None;
        match action {
            1 => game.widget_quick_pet(),
            2 => game.widget_quick_snack(),
            _ => {}
        }
    }));
}

/// Forward a touch-down event to the active `AndroidSession`.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativePointerDown(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
    win_w: JInt,
    win_h: JInt,
    x: JFloat,
    y: JFloat,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let _io = lock_save_io();
        if let Ok(mut st) = session.state.lock() {
            let vp = Viewport::compute(win_w.max(240), win_h.max(240));
            st.game.pointer_down(vp, x as f64, y as f64);
        }
    }));
}

/// Forward a touch-move event to the active `AndroidSession`.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativePointerMove(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
    win_w: JInt,
    win_h: JInt,
    x: JFloat,
    y: JFloat,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let _io = lock_save_io();
        if let Ok(mut st) = session.state.lock() {
            let vp = Viewport::compute(win_w.max(240), win_h.max(240));
            st.game.pointer_move(vp, x as f64, y as f64);
        }
    }));
}

/// Forward a touch-up/cancel event to the active `AndroidSession`.
///
/// # Safety
/// `handle` must be `0` or a live handle returned by `nativeCreate` that has not
/// been destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativePointerUp(
    _env: JNIEnv,
    _cls: JClass,
    handle: JLong,
    win_w: JInt,
    win_h: JInt,
    x: JFloat,
    y: JFloat,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return;
        };
        let _io = lock_save_io();
        if let Ok(mut st) = session.state.lock() {
            let vp = Viewport::compute(win_w.max(240), win_h.max(240));
            st.game.pointer_up(vp, x as f64, y as f64);
        }
    }));
}

/// Take and return any pending external URL requested by the UI, or null.
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv` and `handle` equal
/// to `0` or a live handle returned by `nativeCreate`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeTakePendingUrl(
    env: JNIEnv,
    _cls: JClass,
    handle: JLong,
) -> JString {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(session) = (unsafe { session_ref(handle) }) else {
            return core::ptr::null_mut();
        };
        let Ok(mut st) = session.state.lock() else {
            return core::ptr::null_mut();
        };
        match st.game.take_pending_url() {
            Some(url) => unsafe { str_to_jstring(env, url) },
            None => core::ptr::null_mut(),
        }
    }))
    .unwrap_or(core::ptr::null_mut())
}

/// Stateless snapshot renderer for Android Home Screen status widgets.
/// Loads the live save, catches up elapsed away time, settles weather/lighting/
/// sleep/need bubbles, and writes a crisp `240 x crop_h` room frame into `out_pixels`.
///
/// # Safety
/// Must be called from the JVM via JNI with a valid `JNIEnv`, a valid `jstring`
/// (or null) for `save_path`, and a valid `jintArray` (or null) for `out_pixels`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_denialwm_upaaod_UpaNative_nativeRenderWidget(
    env: JNIEnv,
    _cls: JClass,
    save_path: JString,
    tz_offset_secs: JInt,
    widget_w: JInt,
    widget_h: JInt,
    out_pixels: JIntArray,
) -> JInt {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(path_str) = (unsafe { jstring_to_string(env, save_path) }) else {
            return 0;
        };
        let crop_h = if widget_w > 0 && widget_h > 0 {
            ((ROOM_W as i64 * widget_h as i64) / widget_w as i64).clamp(220, 380) as i32
        } else {
            240
        };
        let mut buf = vec![0u32; (ROOM_W * crop_h) as usize];
        let h = {
            let _io = lock_save_io();
            let local = local_seconds_with_offset(tz_offset_secs);
            let seed = make_seed();
            let mut game = Game::new_with_save(4, local, seed, Some(PathBuf::from(path_str)));
            // Always show the clean cozy room on the home widget, even before first adoption.
            game.overlay = Overlay::None;
            for f in 1..=10u64 {
                game.tick(f * 1_000_000 / FPS);
            }
            game.render_widget_crop(crop_h, &mut buf)
        };
        if h <= 0 {
            return 0;
        }
        let px_count = (ROOM_W * h) as usize;
        if px_count > buf.len() {
            return 0;
        }
        if !(unsafe { write_int_array(env, out_pixels, &buf[..px_count]) }) {
            return 0;
        }
        h
    }))
    .unwrap_or(0)
}
