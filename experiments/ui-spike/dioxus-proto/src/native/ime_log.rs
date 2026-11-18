//! `SPIKE_IME_LOG=<path>`: one appended line per winit `Ime` event and per
//! `set_ime_cursor_area` call. Lines: `<uptime_ns> <kind> <payload>`.
//!
//! `set_ime_cursor_area` lines: blitz-shell 0.2.3 (dioxus 0.7.10) never calls it, so none can
//! appear there. Blitz 0.3 (dioxus 0.8 line, `v08/`) calls it through its `ShellProvider`; the
//! v08 build wraps that provider and logs every call through [`cursor_area`].

use std::cell::RefCell;
use std::fs::File;
use std::io::Write as _;

pub const ENV: &str = "SPIKE_IME_LOG";

thread_local! {
    static LOG: RefCell<Option<File>> = const { RefCell::new(None) };
}

pub fn install_from_environment() {
    let Some(path) = std::env::var_os(ENV).filter(|v| !v.is_empty()) else {
        return;
    };
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        Ok(file) => {
            LOG.with(|log| *log.borrow_mut() = Some(file));
            line(&format!(
                "start pid={} build={}",
                std::process::id(),
                super::BUILD
            ));
        }
        Err(error) => eprintln!("spike: IME log {path:?}: {error}"),
    }
}

fn line(text: &str) {
    LOG.with(|log| {
        if let Some(file) = log.borrow_mut().as_mut() {
            let _ = writeln!(file, "{} {text}", super::latency::now_ns());
        }
    });
}

/// One winit `Ime` event, as its `Debug` form (`Enabled`, `Preedit("…", Some((a, b)))`,
/// `Commit("…")`, `Disabled`, …) so the same code serves winit 0.30 and 0.31.
pub fn event(ime: &dyn std::fmt::Debug) {
    line(&format!("{ime:?}"));
}

/// One `ShellProvider::set_ime_cursor_area` call (logical px, window coordinates).
#[allow(dead_code)]
pub fn cursor_area(x: f64, y: f64, width: f64, height: f64) {
    line(&format!(
        "set_ime_cursor_area x={x} y={y} w={width} h={height}"
    ));
}
