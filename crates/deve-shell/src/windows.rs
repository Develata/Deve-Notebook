use super::*;

/// Font caches shared on the main thread.
#[derive(Clone)]
pub struct Fonts(pub(super) Shared);
impl Fonts {
    /// Load the system faces once for the application.
    pub fn new(fonts: Vec<Font>) -> Result<Self, FontError> {
        Ok(Self(std::rc::Rc::new(std::cell::RefCell::new(
            Resources::new(fonts, Limits::default())?,
        ))))
    }
}

impl Shell {
    /// Start the common second without permission to retire a document.
    pub fn prepare_quit(&mut self, now: u64) {
        self.tabs.group = true;
        self.tabs.ready = false;
        self.handle(now, Event::Close);
    }
    /// True after a poll in which all waits and warnings have settled.
    pub fn prepared(&self) -> bool {
        self.tabs.ready
    }
    /// Resolve the vote after polling every window.
    pub fn resolve_quit(&mut self, leave: bool) {
        self.tabs.group = false;
        self.tabs.ready = false;
        if !leave && self.tabs.quitting.take().is_some() {
            self.tabs.preserve = None;
            for o in std::iter::once(&mut self.active)
                .chain(self.tabs.background.iter_mut().map(|(_, o)| o))
            {
                if o.hold_close {
                    o.hold_close = false;
                    o.leave_by = None;
                    o.say()
                }
            }
            self.sync_ui();
        }
    }
}

#[test]
fn mixed_window_model() {
    fixture::window(|a| {
        fixture::window(|b| {
            fixture::window(|c| {
                for w in [&mut *a, &mut *b, &mut *c] {
                    w.handle(0, Event::Front(false));
                    fixture::poll(w, 11000);
                    assert_eq!(w.next_wake(), None);
                }
                for seed in 0..100u32 {
                    let now = 12000 + seed as u64 * 2000;
                    let mut windows = [&mut *a, &mut *b];
                    let mut words = [String::new(), String::new()];
                    kept::crash_walk(&mut windows, seed);
                    kept::history(windows[seed as usize % 2], seed);
                    let w = &mut windows[seed as usize % 2];
                    w.active.retry = true;
                    w.offer_kept();
                    w.sync_ui();
                    assert!(
                        w.active
                            .panel
                            .widgets
                            .iter()
                            .any(|x| x.name == msg::desktop::give(EN))
                    );
                    let before = w.active.editor.as_ref().unwrap().view().to_string();
                    w.handle(now, Event::Insert("blocked".into()));
                    assert_eq!(before, w.active.editor.as_ref().unwrap().view().to_string());
                    w.active.retry = false;
                    for (i, w) in windows.iter_mut().enumerate() {
                        // Either window can finish the crash walk in a question.
                        w.drawer(false);
                        w.active.editor = Some(Editor::open(fixture::start("abc"), now).unwrap());
                        w.active.refresh(Scroll::Keep, false);
                        words[i] = char::from_u32(0x4e00 + seed * 2 + i as u32)
                            .unwrap()
                            .to_string();
                    }
                    for i in [seed as usize % 2, 1 - seed as usize % 2] {
                        windows[i].handle(now, Event::Insert(words[i].clone()));
                        for (j, w) in windows.iter().enumerate() {
                            if i == j || i != seed as usize % 2 {
                                assert!(
                                    w.active
                                        .editor
                                        .as_ref()
                                        .unwrap()
                                        .view()
                                        .to_string()
                                        .contains(&words[j])
                                );
                            }
                        }
                    }
                    for w in &mut windows {
                        for access in [
                            deve_editor::Access::Paused("Disconnected".into()),
                            deve_editor::Access::ReadWrite,
                        ] {
                            w.news(deve_client::TreeEvent::Access(access.clone()));
                            let e = w.active.editor.as_mut().unwrap();
                            e.take(now, HostEvent::Access(access));
                            assert_eq!(w.connection_message().is_some(), w.page.paused.is_some());
                            assert!(words.iter().any(|x| {
                                w.active
                                    .editor
                                    .as_ref()
                                    .unwrap()
                                    .view()
                                    .to_string()
                                    .contains(x)
                            }));
                        }
                        w.prepare_quit(now)
                    }
                    windows[1].active.effect = Some(Effect::Stay);
                    assert_eq!(fixture::poll(windows[0], now + 1000), None);
                    assert!(windows[0].prepared());
                    assert_eq!(fixture::poll(windows[1], now + 1000), Some(Effect::Stay));
                    for (i, w) in windows.iter_mut().enumerate() {
                        w.resolve_quit(false);
                        let layout = w.workspace();
                        assert_eq!(layout.front, Some(w.doc.0));
                        assert_eq!(layout.tabs.len(), 1);
                        w.restore_workspace(&layout);
                        assert_eq!(layout, w.workspace());
                        assert!(
                            w.active
                                .editor
                                .as_ref()
                                .unwrap()
                                .view()
                                .to_string()
                                .contains(&words[i])
                        );
                        assert!(!w.active.leaving());
                    }
                }
            })
        })
    })
}
