use super::*;
use msg::desktop as m;
use std::path::PathBuf;

/// Work which only the window system can perform.
#[derive(Debug, PartialEq)]
pub enum DesktopAction {
    /// Reveal the start window.
    Start,
    /// Replace a terminal connection after closing its documents.
    Restart,
    /// System directory chooser.
    Folder,
    /// Reveal a damaged file without opening it.
    Reveal(PathBuf),
    /// Recheck the pin on this recent folder.
    Recent(PathBuf, [u8; 32]),
    /// Leave this window.
    Close,
    /// Quit the entire application from the palette.
    Quit,
}
#[derive(Default)]
pub(super) struct Page {
    pub start: bool,
    #[cfg(feature = "testkit")]
    pub snapshot: bool,
    pub paused: Option<String>,
    pub terminal: bool,
    pub inventory: bool,
    recent: Vec<(PathBuf, [u8; 32])>,
    message: String,
    focus: usize,
    pub request: Option<DesktopAction>,
}
impl Page {
    pub(super) fn repository_name(&self, id: [u8; 32]) -> Option<String> {
        let (p, _) = self.recent.iter().find(|(_, r)| *r == id)?;
        Some(printable(&p.file_name()?.to_string_lossy()))
    }
}
impl Shell {
    /// A hidden-window idle check waits for each subscription to initialize.
    #[cfg(feature = "testkit")]
    pub fn tree_loaded(&self) -> bool {
        self.page.start || self.page.snapshot
    }
    /// Wake a live client. A terminal limit always needs a user gesture.
    pub fn try_now(&mut self, manual: bool) {
        if self.tabs.quitting.is_some() {
            return;
        }
        if self.page.terminal || self.active.stopped {
            if manual || self.page.paused.as_deref() != Some("ConnectionLimit") {
                self.page.request = Some(DesktopAction::Restart)
            }
        } else if let Some(c) = &self.client {
            c.try_now()
        }
    }
    pub(super) fn connection_message(&self) -> Option<(String, Action, &'static str)> {
        let l = self.language();
        if self.active.retry
            || self.active.confirming()
            || self.active.lost_on_close
            || self.tabs.quitting.is_some()
        {
            return None;
        }
        let text = if self.page.inventory {
            m::inventory(l).into()
        } else if let Some(code) = &self.page.paused {
            if let Some(editor) = &self.active.editor {
                match editor.pending().count() {
                    0 => String::new(),
                    n => m::pending(l, n as u64),
                }
            } else if self.doc == Id::ROOT {
                status::connection(l, code)
            } else {
                String::new()
            }
        } else if self.active.stopped {
            String::new()
        } else {
            return None;
        };
        Some((text, Action::Retry, m::try_now(l)))
    }
    /// No host is required for the start page.
    pub fn welcome(&mut self, recent: Vec<(PathBuf, [u8; 32])>, missing: bool) {
        self.side.visible = false;
        self.page.start = true;
        self.page.recent = recent;
        if missing {
            self.page.message = m::missing(self.language()).into()
        }
        self.sync_ui()
    }
    /// Report a failed selection or the path already in use.
    pub fn folder_error(&mut self, open: Option<&std::path::Path>) {
        let l = self.language();
        self.page.message = open.map_or_else(
            || m::unknown(l).into(),
            |p| m::already(l, &printable(&p.to_string_lossy())),
        );
        self.sync_ui()
    }
    /// Drain after a dispatch.
    pub fn desktop_action(&mut self) -> Option<DesktopAction> {
        self.page.request.take()
    }
    pub(super) fn page_widgets(&mut self, list: &mut Vec<Widget>) {
        if !self.page.start {
            return;
        }
        list.clear();
        let l = self.language();
        let p = &mut self.active.panel;
        let width = p.width();
        let height = p.height() - 38.;
        p.layers[PanelId::Recovery as usize].place(Some(deve_render::Rect {
            x: 0.,
            y: 38.,
            width,
            height,
        }));
        let x = (width - 600.) / 2.;
        let mut line = |name: String, y: f32, i: Option<usize>, secondary: bool| {
            let mut w = Widget::new(
                i.map_or(Action::Label, Action::Page),
                if i.is_some() {
                    Role::Button
                } else {
                    Role::Label
                },
                name,
                [x, y, if i == Some(0) { 132. } else { 600. }, 26.],
            );
            w.overlay = Some(PanelId::Recovery);
            w.focus = self.kept.focus.is_none() && i == Some(self.page.focus);
            if let Some(index) = i.and_then(|i| i.checked_sub(1)) {
                let (path, pin) = &self.page.recent[index];
                w.identify(Subject::Recent(path.clone(), *pin));
            }
            w.selected = i == Some(0);
            w.secondary = secondary;
            w.bold = y < 100.;
            list.push(w);
        };
        line("Deve Notebook".into(), 52., None, false);
        line(m::folder(l).into(), 84., Some(0), false);
        let mut y = 118.;
        if !self.page.message.is_empty() {
            line(self.page.message.clone(), y, None, false);
            y += 30.;
        }
        if !self.page.recent.is_empty() {
            line(m::recent(l).into(), y, None, true);
            y += 28.;
        }
        let reserve = if self.kept.open { 166. } else { 0. };
        let n = (((height + 38. - reserve - y) / 54.) as usize).max(1);
        for (i, (path, _)) in self
            .page
            .recent
            .iter()
            .enumerate()
            .skip(self.page.focus.saturating_sub(n))
            .take(n)
        {
            line(
                printable(&path.file_name().unwrap_or_default().to_string_lossy()),
                y,
                Some(i + 1),
                false,
            );
            line(printable(&path.to_string_lossy()), y + 24., None, true);
            y += 54.;
        }
    }
    pub(super) fn page_event(&mut self, e: &Event) -> bool {
        if !self.page.start {
            return false;
        }
        let n = self.page.recent.len() + 1;
        let i = match *e {
            Event::Key(KeyPress::Tab(false) | KeyPress::Down) => {
                self.page.focus = (self.page.focus + 1) % n;
                return true;
            }
            Event::Key(KeyPress::Tab(true) | KeyPress::Up) => {
                self.page.focus = (self.page.focus + n - 1) % n;
                return true;
            }
            Event::Key(KeyPress::Enter) => self.page.focus,
            Event::Press(_, _, n, _) if n > 1 => return true,
            Event::Press(x, y, ..) => match self
                .active
                .panel
                .widgets
                .iter()
                .find(|w| w.hit(x, y))
                .map(|w| w.action)
            {
                Some(Action::Page(i)) => i,
                _ => return true,
            },
            Event::Insert(_) | Event::Key(_) | Event::Command(_) => return true,
            _ => return false,
        };
        self.choose_page(i);
        true
    }
    pub(super) fn choose_page(&mut self, i: usize) {
        self.page.focus = i;
        self.page.request = if i == 0 {
            Some(DesktopAction::Folder)
        } else {
            self.page
                .recent
                .get(i - 1)
                .map(|(p, id)| DesktopAction::Recent(p.clone(), *id))
        };
    }
}

#[test]
fn start_by_keyboard() {
    let mut w = Fonts::new(vec![]).unwrap().start_page(EN, str::cmp);
    w.welcome(vec![("/safe\npath".into(), [1; 32])], false);
    assert!(
        w.active
            .panel
            .widgets
            .iter()
            .any(|w| w.name.contains(r"\u{a}"))
    );
    w.handle(0, Event::Key(KeyPress::Down));
    w.handle(0, Event::Key(KeyPress::Enter));
    assert_eq!(
        w.desktop_action(),
        Some(DesktopAction::Recent("/safe\npath".into(), [1; 32]))
    );
}
#[test]
fn limit_waits_for_manual_retry() {
    fixture::window(|s| {
        s.news(deve_client::TreeEvent::Closed("ConnectionLimit".into()));
        s.try_now(false);
        assert!(s.desktop_action().is_none());
        s.try_now(true);
        assert_eq!(s.desktop_action(), Some(DesktopAction::Restart));
    })
}
