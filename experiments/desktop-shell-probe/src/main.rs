//! Throw-away probe for docs/work/6b.md. It shows no window, sends no event to
//! the system and measures no time. See README.md.

mod access;
mod fonts;
mod input;
mod surface;
mod wake;

use objc2::MainThreadMarker;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

fn main() {
    let mtm = MainThreadMarker::new().expect("the main thread");
    let app = NSApplication::sharedApplication(mtm);
    // No Dock icon, no menu bar, and no window can become active.
    app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
    let which = std::env::args().nth(1).unwrap_or_else(|| "all".into());
    for (name, probe) in [
        ("input", input::run as fn(MainThreadMarker)),
        ("access", access::run),
        ("surface", surface::run),
        ("fonts", fonts::run),
        ("wake", wake::run),
    ] {
        if which == name || which == "all" {
            println!("== {name}");
            probe(mtm);
        }
    }
}
