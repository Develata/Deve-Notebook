//! Native (Blitz) launcher. Replaces `dioxus::launch` so that the renderer can be chosen by a
//! cargo feature (0.7.10's `dioxus-native` hard-codes Vello/wgpu except on the iOS simulator) and
//! so that the event loop can be instrumented from outside the framework (see `shell.rs`).
//!
//! Deviations from stock `dioxus-native` 0.7.10 `launch_cfg`: no tokio runtime / `blitz-net`
//! (a `data:`-only net provider instead), no hot-reload, no accessibility (accesskit), no
//! `blitz-html`, no file dialog, no `document`/history contexts (the app uses neither).

mod ime_log;
mod latency;
mod selftest;
mod shell;
mod signals;
#[cfg(feature = "snapshot")]
mod snapshot;

use blitz_shell::{BlitzShellEvent, BlitzShellNetCallback, DataUriNetProvider, WindowConfig};
use dioxus::dioxus_core::VirtualDom;
use dioxus_native_dom::{DioxusDocument, DocumentConfig};
use winit::dpi::LogicalSize;
use winit::window::Window;

#[cfg(feature = "native")]
type Renderer = anyrender_vello::VelloWindowRenderer;
#[cfg(all(feature = "native-cpu", not(feature = "native")))]
type Renderer = anyrender_vello_cpu::VelloCpuWindowRenderer;

#[cfg(feature = "native")]
pub const BUILD: &str = "dioxus-native-0.7.10/blitz-0.2/vello-wgpu";
#[cfg(all(feature = "native-cpu", not(feature = "native")))]
pub const BUILD: &str = "dioxus-native-0.7.10/blitz-0.2/vello_cpu-softbuffer";

/// `SPIKE_WINDOW=<w>x<h>` in logical points; default 1100x760.
fn window_size() -> LogicalSize<f64> {
    std::env::var("SPIKE_WINDOW")
        .ok()
        .and_then(|value| {
            let (w, h) = value.split_once('x')?;
            Some(LogicalSize::new(w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or(LogicalSize::new(1100.0, 760.0))
}

pub fn launch() {
    let note = crate::note::load_into_app();
    let event_loop = blitz_shell::create_default_event_loop::<BlitzShellEvent>();
    let proxy = event_loop.create_proxy();

    let vdom = VirtualDom::new(crate::app::App);
    let net = DataUriNetProvider::shared(BlitzShellNetCallback::shared(proxy.clone()));
    let doc = DioxusDocument::new(
        vdom,
        DocumentConfig {
            net_provider: Some(net),
            ..Default::default()
        },
    );
    let attributes = Window::default_attributes()
        .with_title(format!("deve-spike ({BUILD})"))
        .with_inner_size(window_size());
    let config = WindowConfig::with_attributes(Box::new(doc) as _, Renderer::new(), attributes);
    let mut app = shell::SpikeApp::new(proxy, config, note);
    event_loop.run_app(&mut app).expect("event loop");
}
