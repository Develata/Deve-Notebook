//! Native-UI spike, Dioxus side. One component tree (`app.rs`, `formulas.rs`), four builds:
//! `native` (Blitz + Vello/wgpu), `native-cpu` (Blitz + Vello CPU/softbuffer), `desktop`
//! (system WebView) and `web` (wasm/DOM). Exactly one of them must be enabled.

mod app;
mod formulas;
#[cfg(not(target_arch = "wasm32"))]
mod note;

#[cfg(feature = "native-base")]
mod native;

#[cfg(not(any(feature = "native-base", feature = "desktop", feature = "web")))]
compile_error!("enable one of the features: native, native-cpu, desktop, web");

fn main() {
    #[cfg(feature = "native-base")]
    native::launch();

    #[cfg(all(feature = "desktop", not(feature = "native-base")))]
    {
        // Same note contract as the native builds, so the WebView variant can load the
        // harness note too (it does not save on SIGTERM).
        let _ = note::load_into_app();
        dioxus::launch(app::App);
    }

    #[cfg(all(
        feature = "web",
        not(feature = "native-base"),
        not(feature = "desktop")
    ))]
    dioxus::launch(app::App);
}
