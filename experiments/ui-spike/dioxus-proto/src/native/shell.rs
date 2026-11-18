//! An `ApplicationHandler` around blitz-shell's own `BlitzApplication`. Everything Blitz does is
//! unchanged; this layer only observes (frame timing, IME log) and adds three app-level
//! behaviours a real editor app would own anyway:
//!
//! - focus the `<textarea id="editor">` and place the caret after the first frame
//!   (`SPIKE_CARET=end` (default) | `start` | `down:<N>`: Cmd+Home then N × ArrowDown);
//! - map Cmd+ArrowDown / Cmd+ArrowUp to Cmd+End / Cmd+Home (blitz-dom 0.2.4 maps Cmd+Down to a
//!   plain one-line move; the latency harness sends Cmd+Down to reach the end of the note);
//! - SIGTERM writes the editor's text to the note (when one was loaded) and exits 0.

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;

use anyrender::WindowRenderer;
use blitz_shell::{BlitzApplication, BlitzShellEvent, View, WindowConfig};
use blitz_traits::events::{BlitzKeyEvent, KeyState, UiEvent};
use dioxus_native_dom::DioxusDocument;
use keyboard_types::{Code, Key, Location, Modifiers};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{self, ModifiersState, NamedKey};
use winit::window::WindowId;

use super::{ime_log, latency};

/// Embedder event: SIGTERM arrived.
struct Terminate;
/// Embedder event: redraw (a diagnostic wants the next frame).
struct Wake;

thread_local! {
    static PROXY: RefCell<Option<EventLoopProxy<BlitzShellEvent>>> = const { RefCell::new(None) };
}

extern "C" fn on_sigterm(_context: *mut c_void) {
    PROXY.with(|proxy| {
        if let Some(proxy) = proxy.borrow().as_ref() {
            let _ = proxy.send_event(BlitzShellEvent::embedder_event(Terminate));
        }
    });
}

/// Asks the event loop for a redraw from a main-queue signal handler.
#[cfg_attr(not(feature = "snapshot"), allow(dead_code))]
pub fn wake() {
    PROXY.with(|proxy| {
        if let Some(proxy) = proxy.borrow().as_ref() {
            let _ = proxy.send_event(BlitzShellEvent::embedder_event(Wake));
        }
    });
}

fn selftest_target(window: &winit::window::Window) -> Option<super::selftest::Target> {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    let scale = window.scale_factor();
    let size = window.inner_size().to_logical::<f64>(scale);
    let origin = window.inner_position().ok()?.to_logical::<f64>(scale);
    Some(super::selftest::Target {
        ns_view: handle.ns_view.as_ptr(),
        size: (size.width, size.height),
        origin: (origin.x, origin.y),
    })
}

enum Caret {
    End,
    Start,
    Down(usize),
}

fn caret_mode() -> Caret {
    match std::env::var("SPIKE_CARET").as_deref() {
        Ok("start") => Caret::Start,
        Ok(value) if value.starts_with("down:") => Caret::Down(value[5..].parse().unwrap_or(0)),
        _ => Caret::End,
    }
}

pub struct SpikeApp<R: WindowRenderer> {
    inner: BlitzApplication<R>,
    pending: Option<WindowConfig<R>>,
    proxy: EventLoopProxy<BlitzShellEvent>,
    note: Option<PathBuf>,
    window: Option<WindowId>,
    modifiers: ModifiersState,
    caret_pending: bool,
}

impl<R: WindowRenderer> SpikeApp<R> {
    pub fn new(
        proxy: EventLoopProxy<BlitzShellEvent>,
        config: WindowConfig<R>,
        note: Option<PathBuf>,
    ) -> Self {
        Self {
            inner: BlitzApplication::new(proxy.clone()),
            pending: Some(config),
            proxy,
            note,
            window: None,
            modifiers: ModifiersState::empty(),
            caret_pending: true,
        }
    }

    fn view(&mut self) -> Option<&mut View<R>> {
        let id = self.window?;
        self.inner.windows.get_mut(&id)
    }

    /// A synthetic key-down through Blitz's own event path (focus target, editor driver).
    fn key(view: &mut View<R>, key: Key, modifiers: Modifiers) {
        view.doc.handle_ui_event(UiEvent::KeyDown(BlitzKeyEvent {
            key,
            code: Code::Unidentified,
            modifiers,
            location: Location::Standard,
            is_auto_repeating: false,
            is_composing: false,
            state: KeyState::Pressed,
            text: None,
        }));
        view.request_redraw();
    }

    fn place_caret(&mut self) {
        let Some(view) = self.view() else { return };
        let Some(editor) = view.doc.get_element_by_id("editor") else {
            eprintln!("spike: no #editor element; caret not placed");
            return;
        };
        view.doc.set_focus_to(editor);
        let started = std::time::Instant::now();
        match caret_mode() {
            Caret::End => Self::key(view, Key::End, Modifiers::SUPER),
            Caret::Start => Self::key(view, Key::Home, Modifiers::SUPER),
            Caret::Down(lines) => {
                Self::key(view, Key::Home, Modifiers::SUPER);
                for _ in 0..lines {
                    Self::key(view, Key::ArrowDown, Modifiers::empty());
                }
            }
        }
        eprintln!(
            "spike: editor focused, caret placed in {:.2} ms",
            started.elapsed().as_secs_f64() * 1e3
        );
    }

    fn terminate(&mut self) -> ! {
        let mut status = 0;
        if let Some(path) = self.note.clone() {
            let text = self.view().and_then(|view| {
                let id = view.doc.get_element_by_id("editor")?;
                let node = view.doc.get_node(id)?;
                let input = node.element_data()?.text_input_data()?;
                Some(input.editor.raw_text().to_owned())
            });
            match text {
                Some(text) => {
                    if let Err(error) = crate::note::save(&path, &text) {
                        eprintln!("spike: note not saved: {error}");
                        status = 1;
                    }
                }
                None => {
                    eprintln!("spike: no editor text to save");
                    status = 1;
                }
            }
        }
        std::process::exit(status);
    }
}

impl<R: WindowRenderer> ApplicationHandler<BlitzShellEvent> for SpikeApp<R> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(config) = self.pending.take() {
            let mut view = View::init(config, event_loop, &self.proxy);
            let id = view.window_id();
            view.downcast_doc_mut::<DioxusDocument>().initial_build();
            view.request_redraw();
            self.inner.windows.insert(id, view);
            self.window = Some(id);

            latency::install_from_environment();
            ime_log::install_from_environment();
            #[cfg(feature = "snapshot")]
            super::snapshot::install();
            if let Some(target) = self.inner.windows.get(&id).and_then(|v| selftest_target(&v.window)) {
                super::selftest::start(target);
            }
            PROXY.with(|proxy| *proxy.borrow_mut() = Some(self.proxy.clone()));
            if let Err(error) = super::signals::on_main_queue(libc::SIGTERM, on_sigterm) {
                eprintln!("spike: SIGTERM stays fatal: {error}");
            }
        }
        // Resumes the renderer (surface creation) and draws the first frame.
        self.inner.resumed(event_loop);
        latency::surface_created();
    }

    fn suspended(&mut self, event_loop: &ActiveEventLoop) {
        self.inner.suspended(event_loop);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        self.inner.new_events(event_loop, cause);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::Ime(ime) => ime_log::event(ime),
            WindowEvent::ModifiersChanged(modifiers) => self.modifiers = modifiers.state(),
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state.is_pressed() && self.modifiers.super_key() =>
            {
                let mapped = match key.logical_key {
                    keyboard::Key::Named(NamedKey::ArrowDown) => Some(Key::End),
                    keyboard::Key::Named(NamedKey::ArrowUp) => Some(Key::Home),
                    _ => None,
                };
                if let (Some(mapped), Some(view)) = (mapped, self.inner.windows.get_mut(&id)) {
                    Self::key(view, mapped, Modifiers::SUPER);
                    return;
                }
            }
            WindowEvent::RedrawRequested => {
                let active = self
                    .inner
                    .windows
                    .get(&id)
                    .is_some_and(|view| view.renderer.is_active());
                let started = std::time::Instant::now();
                self.inner.window_event(event_loop, id, event);
                if active {
                    latency::frame_presented(started.elapsed());
                } else {
                    latency::frame_deferred();
                }
                #[cfg(feature = "snapshot")]
                if super::snapshot::take_request()
                    && let Some(view) = self.inner.windows.get(&id)
                {
                    super::snapshot::write(&view.doc);
                }
                if self.caret_pending {
                    self.caret_pending = false;
                    self.place_caret();
                }
                return;
            }
            _ => {}
        }
        self.inner.window_event(event_loop, id, event);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: BlitzShellEvent) {
        if let BlitzShellEvent::Embedder(payload) = &event
            && payload.downcast_ref::<Wake>().is_some()
        {
            if let Some(view) = self.view() {
                view.request_redraw();
            }
            return;
        }
        if let BlitzShellEvent::Embedder(payload) = &event
            && payload.downcast_ref::<Terminate>().is_some()
        {
            self.terminate();
        }
        self.inner.user_event(event_loop, event);
    }
}
