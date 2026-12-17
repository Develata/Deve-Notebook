//! Local timestamp monitor adapted from StickyMD 7264efc68b994d59d3f0671571b5f629ee2f21ec
//! apps/stickymd-mac/src/platform/macos/input_latency.rs (MIT, see math/LICENSE).
use super::{
    Display,
    measure::{self, Log},
    probe,
};
use block2::RcBlock;
use live_render_spike::{editor::*, host::Selection, pages::Arrangement};
use objc2::{class, msg_send, msg_send_id, rc::Retained, runtime::AnyObject};
use std::{cell::RefCell, collections::VecDeque};
use winit::{
    dpi::{LogicalPosition, LogicalSize},
    event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::ActiveEventLoop,
    keyboard::{Key, NamedKey},
};
thread_local! {static STAMPS:RefCell<VecDeque<u64>>=RefCell::new(VecDeque::with_capacity(1024));}
fn monitor() -> Retained<AnyObject> {
    let handler = RcBlock::new(|event: *mut AnyObject| {
        // SAFETY: AppKit lends this local NSEvent until the callback returns.
        let ts: f64 = unsafe { msg_send![event, timestamp] };
        STAMPS.with_borrow_mut(|s| s.push_back((ts * 1e9) as u64));
        event
    });
    // SAFETY: AppKit copies the block, keyDown and scrollWheel only. Main thread.
    let token: Option<Retained<AnyObject>> = unsafe {
        msg_send_id![class!(NSEvent),addLocalMonitorForEventsMatchingMask:(1u64<<10)|(1u64<<22),handler:&*handler]
    };
    token.expect("local NSEvent monitor")
}
pub struct Native {
    d: Display,
    e: Editor,
    name: String,
    log: Log,
    mouse: (f32, f32),
    manual: bool,
    typing: bool,
    _monitor: Retained<AnyObject>,
    bad_scroll: usize,
    ime: bool,
}
impl Native {
    pub fn start(el: &ActiveEventLoop, name: String) -> Self {
        let mut d = Display::new(el, true);
        let manual = name.starts_with("manual");
        let typing = name.ends_with("T1");
        let mut e = probe::setup(&mut d, name.contains("live"), name.contains("paged"));
        if name.contains("break") {
            let s = format!("{}a\n\nb\n\nlast", "row\n\n".repeat(16));
            let a = s.find("a\n").unwrap();
            e = Editor::new(&s, true, 0);
            e.arrange(Some(Arrangement::default()));
            e.handle(Input::Select(Selection {
                anchor: a + 4,
                active: a,
            }));
            d.draw(&mut e)
        }
        d.window.set_ime_allowed(manual);
        let app = Self {
            d,
            e,
            name,
            log: Log::default(),
            mouse: (0., 0.),
            manual,
            typing,
            _monitor: monitor(),
            bad_scroll: 0,
            ime: false,
        };
        app.cursor();
        println!("READY");
        app
    }
    fn cursor(&self) {
        if !self.manual {
            return;
        }
        if let Some(r) = self.e.caret() {
            self.d
                .window
                .set_ime_cursor_area(LogicalPosition::new(r.x, r.y), LogicalSize::new(2., r.h));
            println!(
                "IME rect {:?} revision {:?} dpi={} active={} marked={:?}",
                r,
                self.e.rev,
                self.d.window.scale_factor(),
                self.e.text.sel.active,
                self.e.text.mark.as_ref().map(|m| m.target)
            )
        } else {
            println!("IME rect offscreen")
        }
    }
    fn finish(&self, el: &ActiveEventLoop) {
        self.log.write(&self.name);
        let left = STAMPS.with_borrow(|s| s.len());
        println!(
            "END events={} native_unmatched={left} bad_scroll={} hash={}",
            self.log.len(),
            self.bad_scroll,
            measure::hash(&self.e.text.raw)
        );
        if !self.manual {
            assert_eq!((self.log.len(), left, self.bad_scroll), (120, 0, 0));
            measure::verify(&self.e, self.typing, 120)
        }
        el.exit()
    }
    pub fn event(&mut self, el: &ActiveEventLoop, ev: WindowEvent) {
        let mut os = 0;
        let input = match ev {
            WindowEvent::CloseRequested => return self.finish(el),
            WindowEvent::RedrawRequested => {
                self.d.draw(&mut self.e);
                self.cursor();
                return;
            }
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.cursor();
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse = position
                    .to_logical::<f32>(self.d.window.scale_factor())
                    .into();
                return;
            }
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } if self.manual => Input::Click(self.mouse.0, self.mouse.1),
            WindowEvent::MouseWheel { delta, .. } => {
                os = STAMPS
                    .with_borrow_mut(|s| s.pop_front())
                    .unwrap_or_default();
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y * 36.,
                    MouseScrollDelta::PixelDelta(p) => {
                        p.to_logical::<f32>(self.d.window.scale_factor()).y
                    }
                };
                Input::Scroll(-y)
            }
            WindowEvent::Ime(i) if self.manual => {
                println!("IME {i:?}");
                match i {
                    Ime::Enabled => {
                        self.ime = true;
                        return;
                    }
                    Ime::Disabled => {
                        self.ime = false;
                        Input::Cancel
                    }
                    Ime::Preedit(s, r) => Input::Preedit(s, r.map(|(a, b)| a..b)),
                    Ime::Commit(s) => {
                        if self.e.text.mark.is_some() {
                            Input::Commit(s)
                        } else {
                            Input::Type(s)
                        }
                    }
                }
            }
            WindowEvent::Focused(false) if self.manual => Input::Cancel,
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                os = STAMPS
                    .with_borrow_mut(|s| s.pop_front())
                    .unwrap_or_default();
                if !self.manual {
                    assert!(self.typing && event.text.as_deref() == Some("x"));
                    Input::Type("x".into())
                } else {
                    match event.logical_key {
                        Key::Named(NamedKey::Escape) => Input::Cancel,
                        Key::Named(NamedKey::F2) => Input::Undo,
                        Key::Named(NamedKey::F3) => {
                            self.e.arrange(if self.e.pages.is_none() {
                                Some(Arrangement::default())
                            } else {
                                None
                            });
                            self.d.draw(&mut self.e);
                            self.cursor();
                            return;
                        }
                        Key::Named(NamedKey::F4) => {
                            self.e.arrange(Some(Arrangement {
                                columns: 2,
                                zoom: 0.45,
                                pan: -24.,
                            }));
                            self.d.draw(&mut self.e);
                            self.cursor();
                            return;
                        }
                        Key::Named(NamedKey::ArrowLeft) => Input::Arrow(false),
                        Key::Named(NamedKey::ArrowRight) => Input::Arrow(true),
                        Key::Named(NamedKey::Backspace) => Input::Backspace,
                        Key::Named(NamedKey::Enter) => Input::Type("\n".into()),
                        Key::Character(s) if !self.ime || self.e.text.mark.is_none() => {
                            Input::Type(s.to_string())
                        }
                        _ => return,
                    }
                }
            }
            _ => return,
        };
        if !self.manual {
            assert!(os != 0);
            assert_eq!(self.typing, matches!(input, Input::Type(_)));
            if let Input::Scroll(step) = input
                && (step - 36.).abs() > 0.01
            {
                println!("Unexpected native scroll step {step} pt");
                self.bad_scroll += 1;
            }
        }
        let witness = (!self.manual && !self.typing).then(|| probe::ScrollWitness::new(&self.e));
        self.log.input(&mut self.d, &mut self.e, input, os);
        self.cursor();
        if let Some(w) = witness
            && (w.movement(&self.e) - 36.).abs() > 0.01
        {
            self.bad_scroll += 1
        }
        if !self.manual && self.log.len() >= 120 {
            self.finish(el)
        }
    }
}
