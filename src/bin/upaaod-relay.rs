//! Zero-dependency UDP room-code relay server for UpaAOD Internet playdates.
//!
//! Usage:
//!   upaaod-relay [--listen 0.0.0.0:41826]
//!
//! Clients connect by setting `UPAAOD_RELAY=host:port` (or using the default
//! `relay.denialwm.org:41826`) and sharing a 6-character room code.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use upaaod::net::{RELAY_PORT, RelayServer};

static SHUTDOWN: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn handle_signal(_sig: i32) {
    SHUTDOWN.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
fn install_signal_handlers() {
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    unsafe {
        signal(SIGINT, handle_signal);
        signal(SIGTERM, handle_signal);
    }
}

#[cfg(not(unix))]
fn install_signal_handlers() {}

fn main() {
    let mut listen = format!("0.0.0.0:{RELAY_PORT}");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--listen" | "-l" => {
                if let Some(v) = args.next() {
                    listen = v;
                }
            }
            "-h" | "--help" => {
                eprintln!("usage: upaaod-relay [--listen ADDR:PORT]");
                return;
            }
            _ => {
                eprintln!("unknown argument: {arg}");
                std::process::exit(2);
            }
        }
    }

    install_signal_handlers();

    let mut server = match RelayServer::bind(&listen) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("upaaod-relay: bind {listen} failed: {e}");
            std::process::exit(1);
        }
    };
    let bound = server.local_addr().map_or(listen.clone(), |a| a.to_string());
    eprintln!("upaaod-relay: listening on {bound}");

    let start = Instant::now();
    let mut last_log = Instant::now();
    while !SHUTDOWN.load(Ordering::Relaxed) {
        let now_ms = start.elapsed().as_millis() as u64;
        let handled = server.poll(now_ms, 256);
        if handled == 0 && !SHUTDOWN.load(Ordering::Relaxed) {
            let _ = server.wait_readable(250);
        }
        if last_log.elapsed() >= Duration::from_secs(60) {
            last_log = Instant::now();
            eprintln!("upaaod-relay: {} active room(s)", server.active_rooms());
        }
    }
    eprintln!("upaaod-relay: shutting down cleanly ({} active room(s))", server.active_rooms());
}
