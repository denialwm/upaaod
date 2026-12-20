//! Pure-Rust zero-dependency Wayland client supporting BOTH:
//! - Denial's always-on display (`zwlr_layer_shell_v1` + `denial_ambient_v1`)
//! - Interactive fullscreen/portrait application window (`xdg_wm_base` + `xdg_toplevel`
//!   + `wl_seat` touch/pointer/keyboard + `wl_surface::frame` pacing)
//!
//! Shares a single Wayland connection and `poll()` loop with an optional Unix
//! IPC listener (`$XDG_RUNTIME_DIR/upaaod.sock`) so the daemon sleeps at 0% CPU
//! when closed and opens the interactive window instantaneously on launch.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DISPLAY: u32 = 1;
const XRGB8888: u32 = 1;
const LAYER_BOTTOM: u32 = 1;
const BTN_LEFT: u32 = 0x110;
const MAX_SURFACE_DIM: usize = 8192;

pub enum Event {
    AmbientReady,
    AmbientInterval(Duration),
    AmbientFrame { show: Duration },
    WindowConfigure,
    WindowFrame,
    WindowClose,
    PointerDown { x: f64, y: f64 },
    PointerMove { x: f64, y: f64 },
    PointerUp { x: f64, y: f64 },
    KeyPress(u32),
    IpcOpen,
    IpcClose,
}

enum Arg<'a> {
    U(u32),
    I(i32),
    S(&'a str),
}

#[repr(C)]
struct IoVec {
    base: *const u8,
    len: usize,
}

#[repr(C)]
struct MsgHdr {
    name: *mut u8,
    namelen: u32,
    iov: *const IoVec,
    iovlen: usize,
    control: *mut u8,
    controllen: usize,
    flags: i32,
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const POLLNVAL: i16 = 0x0020;

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;

unsafe extern "C" {
    fn sendmsg(fd: i32, msg: *const MsgHdr, flags: i32) -> isize;
    fn memfd_create(name: *const u8, flags: u32) -> i32;
    fn poll(fds: *mut PollFd, nfds: usize, timeout: i32) -> i32;
    fn flock(fd: i32, operation: i32) -> i32;
}

fn read_retry(stream: &mut UnixStream, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match stream.read(buf) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn u32_at(body: &[u8], at: usize) -> u32 {
    body.get(at..at + 4).map_or(0, |b| u32::from_ne_bytes(b.try_into().unwrap()))
}

fn i32_at(body: &[u8], at: usize) -> i32 {
    u32_at(body, at) as i32
}

fn fixed_at(body: &[u8], at: usize) -> f64 {
    i32_at(body, at) as f64 / 256.0
}

fn str_at(body: &[u8], at: usize) -> (&str, usize) {
    let len = u32_at(body, at) as usize;
    let text = body.get(at + 4..at + 4 + len.saturating_sub(1)).unwrap_or_default();
    (std::str::from_utf8(text).unwrap_or(""), at + 4 + len.div_ceil(4) * 4)
}

struct AmbientState {
    width: usize,
    height: usize,
    surface: u32,
    layer: u32,
    ambient: u32,
    memory: File,
    buffers: [(u32, bool); 2],
    configured: bool,
    last_hint_ms: u32,
}

struct WindowState {
    surface: u32,
    xdg_surface: u32,
    toplevel: u32,
    width: usize,
    height: usize,
    pending_w: usize,
    pending_h: usize,
    buf_w: usize,
    buf_h: usize,
    memory: Option<File>,
    buffers: [(u32, bool); 2],
    frame_cb: Option<u32>,
    configured: bool,
    pointer_x: f64,
    pointer_y: f64,
    pointer_inside: bool,
    active_touch: Option<(i32, f64, f64)>,
}

pub struct Client {
    stream: UnixStream,
    rx: Vec<u8>,
    queue: Vec<Event>,
    next_id: u32,
    free_ids: Vec<u32>,
    compositor: u32,
    shm: u32,
    xdg_wm_base: Option<u32>,
    layer_shell: Option<u32>,
    ambient_manager: Option<u32>,
    seat: Option<u32>,
    pointer: Option<u32>,
    keyboard: Option<u32>,
    touch: Option<u32>,
    ambient: Option<AmbientState>,
    window: Option<WindowState>,
    ipc: Option<UnixListener>,
    ipc_path: Option<PathBuf>,
    ipc_lock: Option<File>,
}

pub fn ipc_socket_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("upaaod.sock"))
}

fn ipc_lock_path() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("upaaod.lock"))
}

fn bind_ipc_socket(sock_path: &Path, lock_path: &Path) -> io::Result<(UnixListener, File)> {
    let lock_file = OpenOptions::new().create(true).write(true).truncate(false).open(lock_path)?;
    let rc = unsafe { flock(lock_file.as_raw_fd(), LOCK_EX | LOCK_NB) };
    if rc < 0 {
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another upaaod daemon is already running",
            ));
        }
        return Err(err);
    }
    if sock_path.symlink_metadata().is_ok() {
        if UnixStream::connect(sock_path).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AddrInUse,
                "another upaaod daemon is already running",
            ));
        }
        let _ = std::fs::remove_file(sock_path);
    }
    let listener = UnixListener::bind(sock_path)?;
    listener.set_nonblocking(true)?;
    Ok((listener, lock_file))
}

/// Try sending `"open"` to an already-running `upaaod --daemon`. Returns `true`
/// if a live daemon accepted the request.
pub fn try_signal_daemon(cmd: &str) -> bool {
    let Some(path) = ipc_socket_path() else { return false };
    let Ok(mut s) = UnixStream::connect(&path) else { return false };
    let _ = s.set_write_timeout(Some(Duration::from_millis(200)));
    s.write_all(cmd.as_bytes()).is_ok()
}

impl Client {
    pub fn connect(bind_ipc: bool) -> io::Result<Self> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| io::Error::other("no XDG_RUNTIME_DIR"))?;
        let display = std::env::var_os("WAYLAND_DISPLAY").unwrap_or_else(|| "wayland-0".into());
        let path = PathBuf::from(runtime).join(display);
        let stream = UnixStream::connect(&path).map_err(|e| io::Error::other(format!("{}: {e}", path.display())))?;

        let (ipc, ipc_path, ipc_lock) = if bind_ipc {
            if let (Some(sock_path), Some(lock_path)) = (ipc_socket_path(), ipc_lock_path()) {
                let (listener, lock_file) = bind_ipc_socket(&sock_path, &lock_path)?;
                (Some(listener), Some(sock_path), Some(lock_file))
            } else {
                (None, None, None)
            }
        } else {
            (None, None, None)
        };

        let mut me = Client {
            stream,
            rx: Vec::new(),
            queue: Vec::new(),
            next_id: 2,
            free_ids: Vec::new(),
            compositor: 0,
            shm: 0,
            xdg_wm_base: None,
            layer_shell: None,
            ambient_manager: None,
            seat: None,
            pointer: None,
            keyboard: None,
            touch: None,
            ambient: None,
            window: None,
            ipc,
            ipc_path,
            ipc_lock,
        };

        let registry = me.new_id();
        me.send(DISPLAY, 1, &[Arg::U(registry)])?;
        let sync = me.new_id();
        me.send(DISPLAY, 0, &[Arg::U(sync)])?;

        let mut globals: Vec<(u32, String, u32)> = Vec::new();
        loop {
            let (id, opcode, body) = me.receive_blocking()?;
            if id == registry && opcode == 0 {
                let name = u32_at(&body, 0);
                let (iface, at) = str_at(&body, 4);
                globals.push((name, iface.to_owned(), u32_at(&body, at)));
            } else if id == sync && opcode == 0 {
                break;
            } else {
                me.handle_common(id, opcode, &body)?;
            }
        }

        let bind_opt = |me: &mut Self, iface: &str, max: u32| -> io::Result<Option<u32>> {
            let Some(&(name, _, ver)) = globals.iter().find(|(_, i, _)| i == iface) else {
                return Ok(None);
            };
            let id = me.new_id();
            me.send(registry, 0, &[Arg::U(name), Arg::S(iface), Arg::U(ver.min(max)), Arg::U(id)])?;
            Ok(Some(id))
        };

        me.compositor = bind_opt(&mut me, "wl_compositor", 4)?
            .ok_or_else(|| io::Error::other("compositor has no wl_compositor"))?;
        me.shm = bind_opt(&mut me, "wl_shm", 1)?.ok_or_else(|| io::Error::other("compositor has no wl_shm"))?;
        me.xdg_wm_base = bind_opt(&mut me, "xdg_wm_base", 2)?;
        me.layer_shell = bind_opt(&mut me, "zwlr_layer_shell_v1", 1)?;
        me.ambient_manager = bind_opt(&mut me, "denial_ambient_manager_v1", 1)?;
        me.seat = bind_opt(&mut me, "wl_seat", 5)?;

        // Flush seat capabilities with one quick roundtrip so pointer/touch/keyboard bind immediately.
        let sync2 = me.new_id();
        me.send(DISPLAY, 0, &[Arg::U(sync2)])?;
        loop {
            let (id, opcode, body) = me.receive_blocking()?;
            if id == sync2 && opcode == 0 {
                break;
            }
            me.dispatch(id, opcode, &body)?;
        }

        Ok(me)
    }

    /// Remove the daemon IPC socket if owned by this client and release the lock.
    pub fn cleanup_ipc(&mut self) {
        self.ipc = None;
        if let Some(path) = self.ipc_path.take() {
            let _ = std::fs::remove_file(path);
        }
        self.ipc_lock = None;
    }

    pub fn has_ambient(&self) -> bool {
        self.ambient.is_some()
    }

    pub fn has_window(&self) -> bool {
        self.window.is_some()
    }

    pub fn window_size(&self) -> (i32, i32) {
        self.window.as_ref().map_or((480, 960), |w| (w.width as i32, w.height as i32))
    }

    pub fn window_frame_ready(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.configured && w.frame_cb.is_none())
    }

    /// Create the `denial_ambient_v1` AOD surface if the compositor supports it.
    pub fn start_ambient(&mut self, width: usize, height: usize, hint_ms: u32) -> io::Result<bool> {
        let (Some(layer_shell), Some(manager)) = (self.layer_shell, self.ambient_manager) else {
            return Ok(false);
        };
        let width = width.clamp(1, MAX_SURFACE_DIM);
        let height = height.clamp(1, MAX_SURFACE_DIM);
        let mem_size = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(|| io::Error::other("ambient buffer size overflow"))?;
        let memory = make_memfd(c"upaaod-aod", mem_size)?;
        let surface = self.new_id();
        self.send(self.compositor, 0, &[Arg::U(surface)])?;

        // Empty input region for AOD surface.
        let region = self.new_id();
        self.send(self.compositor, 1, &[Arg::U(region)])?;
        self.send(surface, 5, &[Arg::U(region)])?;
        self.send(region, 0, &[])?;

        let layer = self.new_id();
        self.send(layer_shell, 0, &[Arg::U(layer), Arg::U(surface), Arg::U(0), Arg::U(LAYER_BOTTOM), Arg::S("upaaod")])?;
        let ambient = self.new_id();
        self.send(manager, 0, &[Arg::U(ambient), Arg::U(surface)])?;
        self.send(ambient, 1, &[Arg::U(hint_ms)])?;
        self.send(layer, 0, &[Arg::U(width as u32), Arg::U(height as u32)])?;

        let buffers = self.create_shm_pair(&memory, width, height)?;
        self.send(surface, 6, &[])?;

        self.ambient = Some(AmbientState {
            width,
            height,
            surface,
            layer,
            ambient,
            memory,
            buffers,
            configured: false,
            last_hint_ms: hint_ms,
        });
        Ok(true)
    }

    pub fn set_ambient_hint(&mut self, hint_ms: u32) -> io::Result<()> {
        let Some(a) = self.ambient.as_mut() else { return Ok(()) };
        if a.last_hint_ms == hint_ms {
            return Ok(());
        }
        a.last_hint_ms = hint_ms;
        let id = a.ambient;
        self.send(id, 1, &[Arg::U(hint_ms)])
    }

    pub fn present_ambient(&mut self, pixels: &[u32]) -> io::Result<()> {
        let Some(a) = self.ambient.as_mut() else { return Ok(()) };
        let Some(i) = a.buffers.iter().position(|(_, held)| !held) else {
            return Ok(());
        };
        let Some(size) = a.width.checked_mul(a.height).and_then(|n| n.checked_mul(4)) else {
            return Ok(());
        };
        if pixels.len().saturating_mul(4) < size {
            return Ok(());
        }
        let bytes = unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, size) };
        a.memory.write_all_at(bytes, (i * size) as u64)?;
        let buffer = a.buffers[i].0;
        let surface = a.surface;
        let (w, h) = (a.width as i32, a.height as i32);
        a.buffers[i].1 = true;
        self.send(surface, 1, &[Arg::U(buffer), Arg::I(0), Arg::I(0)])?;
        self.send(surface, 9, &[Arg::I(0), Arg::I(0), Arg::I(w), Arg::I(h)])?;
        self.send(surface, 6, &[])
    }

    /// Open the interactive `xdg_toplevel` window.
    pub fn open_window(&mut self, default_w: usize, default_h: usize, fullscreen: bool) -> io::Result<()> {
        if self.window.is_some() {
            return Ok(());
        }
        let wm_base = self.xdg_wm_base.ok_or_else(|| io::Error::other("compositor has no xdg_wm_base"))?;
        let default_w = default_w.clamp(1, MAX_SURFACE_DIM);
        let default_h = default_h.clamp(1, MAX_SURFACE_DIM);
        let surface = self.new_id();
        self.send(self.compositor, 0, &[Arg::U(surface)])?;
        let xdg_surface = self.new_id();
        self.send(wm_base, 2, &[Arg::U(xdg_surface), Arg::U(surface)])?;
        let toplevel = self.new_id();
        self.send(xdg_surface, 1, &[Arg::U(toplevel)])?;
        self.send(toplevel, 2, &[Arg::S("UpaAOD")])?;
        self.send(toplevel, 3, &[Arg::S("org.denialwm.UpaAOD")])?;
        if fullscreen {
            self.send(toplevel, 11, &[Arg::U(0)])?;
        }
        self.send(surface, 6, &[])?;

        self.window = Some(WindowState {
            surface,
            xdg_surface,
            toplevel,
            width: default_w,
            height: default_h,
            pending_w: default_w,
            pending_h: default_h,
            buf_w: 0,
            buf_h: 0,
            memory: None,
            buffers: [(0, false); 2],
            frame_cb: None,
            configured: false,
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_inside: false,
            active_touch: None,
        });
        Ok(())
    }

    /// Destroy the interactive window cleanly (leaving the AOD surface alive!).
    pub fn close_window(&mut self) -> io::Result<()> {
        let Some(w) = self.window.take() else { return Ok(()) };
        // Note: `wl_callback` has no client destructor request; any pending `w.frame_cb`
        // is automatically deleted by the compositor on surface destroy / callback done
        // and reclaimed via `wl_display::delete_id`.
        for (buf, _) in w.buffers {
            if buf != 0 {
                let _ = self.send(buf, 0, &[]);
            }
        }
        let _ = self.send(w.toplevel, 0, &[]);
        let _ = self.send(w.xdg_surface, 0, &[]);
        let _ = self.send(w.surface, 0, &[]);
        Ok(())
    }

    pub fn present_window(&mut self, pixels: &[u32]) -> io::Result<()> {
        let Some(w) = self.window.as_ref() else { return Ok(()) };
        if !w.configured {
            return Ok(());
        }
        let width = w.width.clamp(1, MAX_SURFACE_DIM);
        let height = w.height.clamp(1, MAX_SURFACE_DIM);
        let size = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| io::Error::other("window buffer size overflow"))?;
        let mem_size = size
            .checked_mul(2)
            .ok_or_else(|| io::Error::other("window memfd size overflow"))?;
        if w.buf_w != width || w.buf_h != height {
            // Destroy old buffers & allocate matching shm buffers for the new size.
            let old_bufs = w.buffers;
            for (b, _) in old_bufs {
                if b != 0 {
                    let _ = self.send(b, 0, &[]);
                }
            }
            let memory = make_memfd(c"upaaod-win", mem_size)?;
            let buffers = self.create_shm_pair(&memory, width, height)?;
            let wm = self.window.as_mut().unwrap();
            wm.memory = Some(memory);
            wm.buffers = buffers;
            wm.buf_w = width;
            wm.buf_h = height;
        }

        let wm = self.window.as_mut().unwrap();
        let Some(i) = wm.buffers.iter().position(|(_, held)| !held) else {
            return Ok(());
        };
        if pixels.len().saturating_mul(4) < size {
            return Ok(());
        }
        let bytes = unsafe { std::slice::from_raw_parts(pixels.as_ptr() as *const u8, size) };
        wm.memory.as_ref().unwrap().write_all_at(bytes, (i * size) as u64)?;
        let buffer = wm.buffers[i].0;
        let surface = wm.surface;
        wm.buffers[i].1 = true;

        if self.window.as_ref().unwrap().frame_cb.is_none() {
            let cb = self.new_id();
            self.window.as_mut().unwrap().frame_cb = Some(cb);
            self.send(surface, 3, &[Arg::U(cb)])?;
        }
        self.send(surface, 1, &[Arg::U(buffer), Arg::I(0), Arg::I(0)])?;
        self.send(surface, 9, &[Arg::I(0), Arg::I(0), Arg::I(width as i32), Arg::I(height as i32)])?;
        self.send(surface, 6, &[])
    }

    /// Wait up to `timeout_ms` (`-1` = block indefinitely at 0% CPU!) and drain
    /// any ready Wayland & IPC events into `out`.
    pub fn poll_events(&mut self, timeout_ms: i32, out: &mut Vec<Event>) -> io::Result<()> {
        if !self.queue.is_empty() {
            out.append(&mut self.queue);
            return Ok(());
        }

        let mut fds = [PollFd { fd: self.stream.as_raw_fd(), events: POLLIN, revents: 0 }, PollFd {
            fd: self.ipc.as_ref().map_or(-1, |l| l.as_raw_fd()),
            events: POLLIN,
            revents: 0,
        }];
        let nfds = if self.ipc.is_some() { 2 } else { 1 };
        let rc = unsafe { poll(fds.as_mut_ptr(), nfds, timeout_ms) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                return Ok(());
            }
            return Err(err);
        }
        if rc == 0 {
            return Ok(());
        }

        if nfds == 2 && (fds[1].revents & POLLIN) != 0 {
            self.accept_ipc();
        }
        if (fds[0].revents & POLLIN) != 0 {
            let mut chunk = [0u8; 8192];
            let n = read_retry(&mut self.stream, &mut chunk)?;
            if n == 0 {
                return Err(io::Error::other("the compositor went away"));
            }
            self.rx.extend_from_slice(&chunk[..n]);
            while let Some((id, opcode, body)) = self.pop_message()? {
                self.dispatch(id, opcode, &body)?;
            }
            if (fds[0].revents & (POLLERR | POLLNVAL)) != 0 {
                return Err(io::Error::other("wayland connection error"));
            }
        } else if (fds[0].revents & (POLLHUP | POLLERR | POLLNVAL)) != 0 {
            return Err(io::Error::other("wayland connection closed or errored"));
        }
        out.append(&mut self.queue);
        Ok(())
    }

    fn accept_ipc(&mut self) {
        let Some(listener) = self.ipc.as_ref() else { return };
        let mut accepted = 0usize;
        while accepted < 16 {
            let Ok((mut conn, _)) = listener.accept() else { break };
            accepted += 1;
            let _ = conn.set_read_timeout(Some(Duration::from_millis(50)));
            let deadline = Instant::now() + Duration::from_millis(50);
            let mut buf = [0u8; 64];
            let mut total = 0usize;
            while total < buf.len() && Instant::now() < deadline {
                match conn.read(&mut buf[total..]) {
                    Ok(0) => break,
                    Ok(n) => {
                        total += n;
                        if buf[..total].contains(&b'\n') {
                            break;
                        }
                        if matches!(
                            std::str::from_utf8(&buf[..total]).unwrap_or("").trim(),
                            "open" | "close"
                        ) {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            if total > 0 {
                let cmd = std::str::from_utf8(&buf[..total]).unwrap_or("").trim();
                match cmd {
                    "open" => self.queue.push(Event::IpcOpen),
                    "close" => self.queue.push(Event::IpcClose),
                    _ => {}
                }
            }
        }
    }

    fn create_shm_pair(&mut self, memory: &File, width: usize, height: usize) -> io::Result<[(u32, bool); 2]> {
        let size = width
            .checked_mul(height)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| io::Error::other("shm buffer size overflow"))?;
        let pool_size = i32::try_from(size.checked_mul(2).ok_or_else(|| io::Error::other("shm pool size overflow"))?)
            .map_err(|_| io::Error::other("shm pool size exceeds i32::MAX"))?;
        let stride = i32::try_from(width.checked_mul(4).ok_or_else(|| io::Error::other("shm stride overflow"))?)
            .map_err(|_| io::Error::other("shm stride exceeds i32::MAX"))?;
        let pool = self.new_id();
        self.send_fd(self.shm, 0, &[Arg::U(pool), Arg::I(pool_size)], memory.as_raw_fd())?;
        let mut buffers = [(0u32, false); 2];
        for (i, slot) in buffers.iter_mut().enumerate() {
            let buf = self.new_id();
            self.send(
                pool,
                0,
                &[
                    Arg::U(buf),
                    Arg::I((i * size) as i32),
                    Arg::I(width as i32),
                    Arg::I(height as i32),
                    Arg::I(stride),
                    Arg::U(XRGB8888),
                ],
            )?;
            *slot = (buf, false);
        }
        self.send(pool, 1, &[])?;
        Ok(buffers)
    }

    fn dispatch(&mut self, id: u32, opcode: u16, body: &[u8]) -> io::Result<()> {
        // xdg_wm_base ping
        if self.xdg_wm_base == Some(id) && opcode == 0 {
            let serial = u32_at(body, 0);
            self.send(id, 3, &[Arg::U(serial)])?;
            return Ok(());
        }

        // wl_seat capabilities
        if self.seat == Some(id) && opcode == 0 {
            let caps = u32_at(body, 0);
            if (caps & 1) != 0 && self.pointer.is_none() {
                let p = self.new_id();
                self.send(id, 0, &[Arg::U(p)])?;
                self.pointer = Some(p);
            }
            if (caps & 2) != 0 && self.keyboard.is_none() {
                let k = self.new_id();
                self.send(id, 1, &[Arg::U(k)])?;
                self.keyboard = Some(k);
            }
            if (caps & 4) != 0 && self.touch.is_none() {
                let t = self.new_id();
                self.send(id, 2, &[Arg::U(t)])?;
                self.touch = Some(t);
            }
            return Ok(());
        }

        // Ambient layer/surface events
        if let Some(a) = self.ambient.as_mut() {
            if id == a.layer {
                match opcode {
                    0 => {
                        let serial = u32_at(body, 0);
                        let layer_id = a.layer;
                        let first = !a.configured;
                        a.configured = true;
                        self.send(layer_id, 6, &[Arg::U(serial)])?;
                        if first {
                            self.queue.push(Event::AmbientReady);
                        }
                    }
                    _ => {
                        self.ambient = None;
                    }
                }
                return Ok(());
            }
            if id == a.ambient {
                match opcode {
                    0 => self.queue.push(Event::AmbientInterval(Duration::from_millis(u32_at(body, 0).into()))),
                    _ => {
                        let seconds = u64::from(u32_at(body, 4)) << 32 | u64::from(u32_at(body, 8));
                        self.queue.push(Event::AmbientFrame { show: Duration::new(seconds, u32_at(body, 12)) });
                    }
                }
                return Ok(());
            }
            if let Some(buf) = a.buffers.iter_mut().find(|(b, _)| *b == id) {
                buf.1 = false;
                return Ok(());
            }
        }

        // Window events
        if let Some(w) = self.window.as_mut() {
            if id == w.toplevel {
                match opcode {
                    0 => {
                        let cw = i32_at(body, 0);
                        let ch = i32_at(body, 4);
                        if cw > 0 && ch > 0 {
                            w.pending_w = (cw as usize).clamp(1, MAX_SURFACE_DIM);
                            w.pending_h = (ch as usize).clamp(1, MAX_SURFACE_DIM);
                        }
                    }
                    1 => self.queue.push(Event::WindowClose),
                    _ => {}
                }
                return Ok(());
            }
            if id == w.xdg_surface && opcode == 0 {
                let serial = u32_at(body, 0);
                let xdg_id = w.xdg_surface;
                w.width = w.pending_w;
                w.height = w.pending_h;
                w.configured = true;
                self.send(xdg_id, 4, &[Arg::U(serial)])?;
                self.queue.push(Event::WindowConfigure);
                return Ok(());
            }
            if w.frame_cb == Some(id) && opcode == 0 {
                w.frame_cb = None;
                self.queue.push(Event::WindowFrame);
                return Ok(());
            }
            if let Some(buf) = w.buffers.iter_mut().find(|(b, _)| *b == id) {
                buf.1 = false;
                return Ok(());
            }
        }

        // Pointer input
        if self.pointer == Some(id) {
            if let Some(w) = self.window.as_mut() {
                match opcode {
                    0 => {
                        let surf = u32_at(body, 4);
                        w.pointer_inside = surf == w.surface;
                        if w.pointer_inside {
                            w.pointer_x = fixed_at(body, 8);
                            w.pointer_y = fixed_at(body, 12);
                        }
                    }
                    1 => {
                        w.pointer_inside = false;
                    }
                    2 if w.pointer_inside => {
                        w.pointer_x = fixed_at(body, 4);
                        w.pointer_y = fixed_at(body, 8);
                        self.queue.push(Event::PointerMove { x: w.pointer_x, y: w.pointer_y });
                    }
                    3 if w.pointer_inside => {
                        let button = u32_at(body, 8);
                        let state = u32_at(body, 12);
                        if button == BTN_LEFT {
                            if state == 1 {
                                self.queue.push(Event::PointerDown { x: w.pointer_x, y: w.pointer_y });
                            } else {
                                self.queue.push(Event::PointerUp { x: w.pointer_x, y: w.pointer_y });
                            }
                        }
                    }
                    _ => {}
                }
            }
            return Ok(());
        }

        // Touch input (phones!)
        if self.touch == Some(id) {
            if let Some(w) = self.window.as_mut() {
                match opcode {
                    0 => {
                        let surf = u32_at(body, 8);
                        let tid = i32_at(body, 12);
                        let x = fixed_at(body, 16);
                        let y = fixed_at(body, 20);
                        if surf == w.surface && w.active_touch.is_none() {
                            w.active_touch = Some((tid, x, y));
                            self.queue.push(Event::PointerDown { x, y });
                        }
                    }
                    1 => {
                        let tid = i32_at(body, 8);
                        if let Some((cur, x, y)) = w.active_touch
                            && cur == tid
                        {
                            w.active_touch = None;
                            self.queue.push(Event::PointerUp { x, y });
                        }
                    }
                    2 => {
                        let tid = i32_at(body, 4);
                        let x = fixed_at(body, 8);
                        let y = fixed_at(body, 12);
                        if let Some((cur, lx, ly)) = &mut w.active_touch
                            && *cur == tid
                        {
                            *lx = x;
                            *ly = y;
                            self.queue.push(Event::PointerMove { x, y });
                        }
                    }
                    4 => {
                        if let Some((_, x, y)) = w.active_touch.take() {
                            self.queue.push(Event::PointerUp { x, y });
                        }
                    }
                    _ => {}
                }
            }
            return Ok(());
        }

        // Keyboard input
        if self.keyboard == Some(id) && opcode == 3 {
            let key = u32_at(body, 8);
            let state = u32_at(body, 12);
            if state == 1 {
                self.queue.push(Event::KeyPress(key));
            }
            return Ok(());
        }

        self.handle_common(id, opcode, body)
    }

    fn handle_common(&mut self, id: u32, opcode: u16, body: &[u8]) -> io::Result<()> {
        if id == DISPLAY {
            if opcode == 0 {
                let (message, _) = str_at(body, 8);
                return Err(io::Error::other(format!(
                    "wayland protocol error {} on object {}: {message}",
                    u32_at(body, 4),
                    u32_at(body, 0)
                )));
            }
            if opcode == 1 {
                let deleted = u32_at(body, 0);
                if deleted >= 2 && deleted < self.next_id {
                    if let Some(w) = self.window.as_mut()
                        && w.frame_cb == Some(deleted)
                    {
                        w.frame_cb = None;
                    }
                    if !self.free_ids.contains(&deleted) {
                        self.free_ids.push(deleted);
                    }
                }
                return Ok(());
            }
        }
        Ok(())
    }

    fn new_id(&mut self) -> u32 {
        if let Some(id) = self.free_ids.pop() {
            return id;
        }
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn encode(id: u32, opcode: u16, args: &[Arg]) -> Vec<u8> {
        let mut out = vec![0u8; 8];
        for arg in args {
            match *arg {
                Arg::U(v) => out.extend_from_slice(&v.to_ne_bytes()),
                Arg::I(v) => out.extend_from_slice(&v.to_ne_bytes()),
                Arg::S(s) => {
                    out.extend_from_slice(&(s.len() as u32 + 1).to_ne_bytes());
                    out.extend_from_slice(s.as_bytes());
                    out.push(0);
                    while !out.len().is_multiple_of(4) {
                        out.push(0);
                    }
                }
            }
        }
        let size = out.len() as u32;
        out[0..4].copy_from_slice(&id.to_ne_bytes());
        out[4..8].copy_from_slice(&(size << 16 | u32::from(opcode)).to_ne_bytes());
        out
    }

    fn send(&mut self, id: u32, opcode: u16, args: &[Arg]) -> io::Result<()> {
        self.stream.write_all(&Self::encode(id, opcode, args))
    }

    fn send_fd(&mut self, id: u32, opcode: u16, args: &[Arg], fd: RawFd) -> io::Result<()> {
        let bytes = Self::encode(id, opcode, args);
        let mut control = [0u64; 3];
        control[0] = 20;
        control[1] = 1 | (1 << 32);
        control[2] = fd as u32 as u64;
        let iov = IoVec { base: bytes.as_ptr(), len: bytes.len() };
        let msg = MsgHdr {
            name: std::ptr::null_mut(),
            namelen: 0,
            iov: &iov,
            iovlen: 1,
            control: control.as_mut_ptr().cast(),
            controllen: 24,
            flags: 0,
        };
        let sent = loop {
            let r = unsafe { sendmsg(self.stream.as_raw_fd(), &msg, 0) };
            if r < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            break r;
        };
        if sent as usize != bytes.len() {
            self.stream.write_all(&bytes[sent as usize..])?;
        }
        Ok(())
    }

    fn pop_message(&mut self) -> io::Result<Option<(u32, u16, Vec<u8>)>> {
        if self.rx.len() < 8 {
            return Ok(None);
        }
        let word = u32_at(&self.rx, 4);
        let size = (word >> 16) as usize;
        if size < 8 {
            return Err(io::Error::other("malformed wayland event"));
        }
        if self.rx.len() < size {
            return Ok(None);
        }
        let id = u32_at(&self.rx, 0);
        let body = self.rx[8..size].to_vec();
        self.rx.drain(..size);
        Ok(Some((id, word as u16, body)))
    }

    fn receive_blocking(&mut self) -> io::Result<(u32, u16, Vec<u8>)> {
        loop {
            if let Some(msg) = self.pop_message()? {
                return Ok(msg);
            }
            let mut chunk = [0u8; 4096];
            let n = read_retry(&mut self.stream, &mut chunk)?;
            if n == 0 {
                return Err(io::Error::other("the compositor went away"));
            }
            self.rx.extend_from_slice(&chunk[..n]);
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.cleanup_ipc();
    }
}

fn make_memfd(name: &std::ffi::CStr, size: usize) -> io::Result<File> {
    let fd = unsafe { memfd_create(name.as_ptr().cast(), 1) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let file = unsafe { File::from_raw_fd(fd) };
    file.set_len(size as u64)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_client() -> (Client, UnixStream) {
        let (client_stream, peer_stream) = UnixStream::pair().expect("socketpair");
        let client = Client {
            stream: client_stream,
            rx: Vec::new(),
            queue: Vec::new(),
            next_id: 2,
            free_ids: Vec::new(),
            compositor: 0,
            shm: 0,
            xdg_wm_base: None,
            layer_shell: None,
            ambient_manager: None,
            seat: None,
            pointer: None,
            keyboard: None,
            touch: None,
            ambient: None,
            window: None,
            ipc: None,
            ipc_path: None,
            ipc_lock: None,
        };
        (client, peer_stream)
    }

    #[test]
    fn delete_id_recycles_object_ids_without_unbounded_growth() {
        let (mut client, _peer) = mock_client();
        let a = client.new_id();
        let b = client.new_id();
        assert_eq!(a, 2);
        assert_eq!(b, 3);

        // Simulate 1000 frame callbacks being allocated and freed via wl_display::delete_id (obj 1, opcode 1)
        for _ in 0..1000 {
            let cb = client.new_id();
            assert_eq!(cb, 4, "recycled callback ID should stay bounded");
            let body = cb.to_ne_bytes();
            client.dispatch(DISPLAY, 1, &body).expect("delete_id dispatch");
        }
        assert_eq!(client.next_id, 5, "next_id must not grow unboundedly across frame callbacks");

        // Duplicate delete_id or invalid IDs (0, 1, >= next_id) must be safely ignored
        client.dispatch(DISPLAY, 1, &4u32.to_ne_bytes()).unwrap();
        client.dispatch(DISPLAY, 1, &0u32.to_ne_bytes()).unwrap();
        client.dispatch(DISPLAY, 1, &1u32.to_ne_bytes()).unwrap();
        client.dispatch(DISPLAY, 1, &999u32.to_ne_bytes()).unwrap();
        assert_eq!(client.free_ids, vec![4]);
    }

    #[test]
    fn toplevel_configure_clamps_extreme_sizes() {
        let (mut client, _peer) = mock_client();
        client.window = Some(WindowState {
            surface: 10,
            xdg_surface: 11,
            toplevel: 12,
            width: 480,
            height: 960,
            pending_w: 480,
            pending_h: 960,
            buf_w: 0,
            buf_h: 0,
            memory: None,
            buffers: [(0, false); 2],
            frame_cb: None,
            configured: false,
            pointer_x: 0.0,
            pointer_y: 0.0,
            pointer_inside: false,
            active_touch: None,
        });
        let mut body = Vec::new();
        body.extend_from_slice(&1_000_000i32.to_ne_bytes());
        body.extend_from_slice(&500_000i32.to_ne_bytes());
        client.dispatch(12, 0, &body).expect("configure");
        let w = client.window.as_ref().unwrap();
        assert_eq!(w.pending_w, MAX_SURFACE_DIM);
        assert_eq!(w.pending_h, MAX_SURFACE_DIM);
    }

    #[test]
    fn poll_events_returns_err_on_peer_hangup() {
        let (mut client, peer) = mock_client();
        drop(peer);
        let mut events = Vec::new();
        let res = client.poll_events(100, &mut events);
        assert!(res.is_err(), "closed compositor socket must return Err instead of spinning");
    }

    #[test]
    fn bind_ipc_rejects_duplicate_daemon_and_reclaims_stale_socket() {
        let dir = std::env::temp_dir().join(format!("upaaod-ipc-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let sock = dir.join("test.sock");
        let lock = dir.join("test.lock");
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);

        // First daemon binds cleanly
        let (listener1, lock1) = bind_ipc_socket(&sock, &lock).expect("first bind");
        // Second daemon attempt must fail with AddrInUse without unlinking first daemon's socket
        let err = bind_ipc_socket(&sock, &lock).expect_err("duplicate daemon must be rejected");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
        assert!(sock.exists(), "existing daemon socket must not be clobbered");

        // After first daemon exits (dropping listener & lock, leaving a stale socket file),
        // a new daemon should reclaim the stale socket cleanly.
        drop(listener1);
        drop(lock1);
        let (listener2, lock2) = bind_ipc_socket(&sock, &lock).expect("reclaim stale socket");
        drop(listener2);
        drop(lock2);
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn accept_ipc_does_not_hang_on_stalled_client() {
        let dir = std::env::temp_dir().join(format!("upaaod-ipc-stall-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let sock = dir.join("stall.sock");
        let lock = dir.join("stall.lock");
        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);

        let (listener, lock_file) = bind_ipc_socket(&sock, &lock).expect("bind");
        let (mut client, _peer) = mock_client();
        client.ipc = Some(listener);
        client.ipc_path = Some(sock.clone());
        client.ipc_lock = Some(lock_file);

        // Connect a stalled peer that sends nothing and keeps the socket open
        let _stalled = UnixStream::connect(&sock).expect("connect stalled");
        let t0 = Instant::now();
        client.accept_ipc();
        let elapsed = t0.elapsed();
        assert!(elapsed < Duration::from_millis(250), "accept_ipc must time out quickly on stalled peer (took {elapsed:?})");

        // Now connect a well-behaved peer that sends "open"
        let mut good = UnixStream::connect(&sock).expect("connect good");
        good.write_all(b"open").unwrap();
        client.accept_ipc();
        assert!(matches!(client.queue.as_slice(), [Event::IpcOpen]));

        client.cleanup_ipc();
        assert!(!sock.exists(), "cleanup_ipc should remove owned socket");
        let _ = std::fs::remove_file(&lock);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn present_ambient_ignores_undersized_pixel_buffer() {
        let (mut client, _peer) = mock_client();
        let mem = make_memfd(c"upaaod-test", 4 * 4 * 4 * 2).expect("memfd");
        client.ambient = Some(AmbientState {
            width: 4,
            height: 4,
            surface: 10,
            layer: 11,
            ambient: 12,
            memory: mem,
            buffers: [(13, false), (14, false)],
            configured: true,
            last_hint_ms: 1000,
        });
        // Needs 16 pixels (64 bytes); passing 4 pixels must safely no-op without UB or marking buffer held.
        let small = [0u32; 4];
        client.present_ambient(&small).expect("undersized ambient buffer should no-op safely");
        assert!(!client.ambient.as_ref().unwrap().buffers[0].1);
    }
}
