use super::*;
use msg::desktop as m;
use std::path::PathBuf;

/// Work which only the window system can perform.
#[derive(Debug, PartialEq)]
pub enum DesktopAction {
    /// Reveal the start window.
    Start,
    /// System directory chooser.
    Folder,
    /// Recheck the pin on this recent folder.
    Recent(PathBuf, [u8; 32]),
    /// Leave this window.
    Close,
}
#[derive(Default)]
pub(super) struct Page {
    pub start: bool,
    recent: Vec<(PathBuf, [u8; 32])>,
    message: String,
    focus: usize,
    pub request: Option<DesktopAction>,
}
impl Shell {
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
        p.layers[10].place(Some(deve_render::Rect {
            x: 0.,
            y: 38.,
            width,
            height,
        }));
        let x = (width - 600.) / 2.;
        let mut line = |name: String, y: f32, i: Option<usize>| {
            let mut w = Widget::new(
                i.map_or(Action::Label, Action::Page),
                if i.is_some() {
                    Role::Button
                } else {
                    Role::Label
                },
                name,
                [x, y, 600., 29.],
            );
            w.overlay = Some(PanelId::Recovery);
            w.focus = i == Some(self.page.focus);
            w.bold = y < 117.;
            list.push(w);
        };
        line("Deve Notebook".into(), 56., None);
        line(m::folder(l).into(), 92., Some(0));
        line(self.page.message.clone(), 124., None);
        if !self.page.recent.is_empty() {
            line(m::recent(l).into(), 160., None)
        }
        let n = ((height - 153.) / 32.) as usize;
        for (i, (path, _)) in self
            .page
            .recent
            .iter()
            .enumerate()
            .skip(self.page.focus.saturating_sub(n))
            .take(n)
        {
            line(
                format!(
                    "{}    {}",
                    printable(&path.file_name().unwrap_or_default().to_string_lossy()),
                    printable(&path.to_string_lossy())
                ),
                190. + i.saturating_sub(self.page.focus.saturating_sub(n)) as f32 * 32.,
                Some(i + 1),
            )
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
        self.page.focus = i;
        self.page.request = if i == 0 {
            Some(DesktopAction::Folder)
        } else {
            self.page
                .recent
                .get(i - 1)
                .map(|(p, id)| DesktopAction::Recent(p.clone(), *id))
        };
        true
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
