use super::*;
use deve_render::Rect;

/// Window bindings outside the editor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyPress {
    /// Next or previous control.
    Tab(bool),
    /// Return to the editor.
    Escape,
    /// Toggle the sidebar.
    Sidebar,
    /// Previous row.
    Up,
    /// Next row.
    Down,
    /// Collapse or parent.
    Left,
    /// Expand or first child.
    Right,
    /// Press a control.
    Enter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Label,
    Sidebar,
    Row(Id),
}
#[derive(Clone, PartialEq)]
pub(super) struct Widget {
    pub action: Action,
    pub role: Role,
    pub name: String,
    pub rect: Rect,
    pub indent: f32,
    pub hint: String,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub focus: bool,
}
impl Widget {
    pub fn new(
        action: Action,
        role: Role,
        name: impl Into<String>,
        [x, y, width, height]: [f32; 4],
    ) -> Self {
        Self {
            action,
            role,
            name: name.into(),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            indent: 6.,
            hint: String::new(),
            selected: false,
            expanded: None,
            focus: false,
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> bool {
        let r = self.rect;
        x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
    }
    pub fn layer(&self) -> PanelId {
        if self.rect.y < 38. {
            PanelId::Tabs
        } else {
            PanelId::Sidebar
        }
    }
}
impl Shell {
    pub(super) fn rows(&self) -> usize {
        ((self.active.panel.height() - 82.) / 26.) as usize
    }
    pub(super) fn sync_ui(&mut self) {
        let lang = self.language();
        let mut list = vec![Widget::new(
            Action::Sidebar,
            Role::Button,
            msg::tree::sidebar(lang),
            [78., 4., 32., 30.],
        )];
        if self.side.visible {
            list.push(Widget::new(
                Action::Label,
                Role::Label,
                msg::tree::title(lang),
                [8., 43., 100., 31.],
            ));
            list.extend(self.side.widgets(self.rows()));
        }
        for w in &mut list {
            w.focus = self.focus == Some(w.action)
        }
        let id = if matches!(self.focus, Some(Action::Row(_))) {
            self.side.chosen
        } else {
            None
        }
        .unwrap_or(self.doc);
        self.active
            .panel
            .widgets(list, self.side.visible, self.side.path(id));
    }
    pub(super) fn news(&mut self, event: deve_client::TreeEvent) {
        use deve_client::TreeEvent::*;
        match event {
            Snapshot => self.side.update(self.tree.as_ref().unwrap(), None),
            Changed(ids) => self.side.update(self.tree.as_ref().unwrap(), Some(&ids)),
            _ => return,
        }
        if matches!(self.focus, Some(Action::Row(_))) {
            self.focus = self.side.chosen.map(Action::Row).or(Some(Action::Sidebar));
        }
    }
    fn focus_control(&mut self, action: Option<Action>) {
        if action.is_some() {
            self.active.release();
            self.active.end_input();
        }
        self.focus = action;
        self.active.panel.outside = action.is_some();
        self.active.refresh(Scroll::Keep, false);
    }
    fn activate(&mut self, a: Action) {
        match a {
            Action::Sidebar => {
                self.side.visible = !self.side.visible;
                self.active.panel.sidebar = self.side.visible;
                self.focus_control(None);
            }
            Action::Row(id) if self.tree.as_ref().and_then(|t| t.node(id)).is_some() => {
                self.side.choose(id);
                self.focus_control(Some(a));
            }
            _ => {}
        }
    }
    fn key(&mut self, k: KeyPress) {
        match k {
            KeyPress::Sidebar => self.activate(Action::Sidebar),
            KeyPress::Escape => self.focus_control(None),
            KeyPress::Tab(back) => {
                let actions: Vec<_> = self
                    .active
                    .panel
                    .widgets
                    .iter()
                    .filter_map(|w| (w.action != Action::Label).then_some(w.action))
                    .collect();
                let n = actions.len();
                let i = actions.iter().position(|&a| Some(a) == self.focus);
                let next = if back {
                    (i.unwrap_or(0) + n - 1) % n
                } else {
                    i.map_or(0, |i| (i + 1) % n)
                };
                let a = actions[next];
                if let Action::Row(id) = a {
                    self.side.chosen = Some(id);
                }
                self.focus_control(Some(a))
            }
            KeyPress::Enter => {
                if let Some(a) = self.focus {
                    self.activate(a)
                }
            }
            _ if self.side.visible => {
                self.side.navigate(k, self.rows());
                self.focus_control(self.side.chosen.map(Action::Row));
            }
            _ => {}
        }
    }
    pub(super) fn route(&mut self, event: &Event) -> bool {
        match *event {
            Event::Key(k) => self.key(k),
            Event::Wheel(x, y, dy) if self.side.visible && x < 264. && y >= 38. => {
                self.side.scroll(dy, self.rows())
            }
            Event::Press(x, y, ..) => {
                if let Some(w) = self.active.panel.widgets.iter().find(|w| w.hit(x, y)) {
                    self.held = Some(w.action);
                    self.focus_control(Some(w.action));
                } else if y >= 38. && (!self.side.visible || x >= 264.) {
                    if self.focus.is_some() {
                        self.focus_control(None)
                    }
                    return false;
                }
            }
            Event::Release if self.held.is_some() => {
                let a = self.held.take().unwrap();
                self.activate(a);
            }
            Event::Insert(_) | Event::Command(_) if self.focus.is_some() => {}
            _ => return false,
        }
        true
    }
}
