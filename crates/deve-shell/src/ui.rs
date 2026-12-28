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
    /// Change tab, backwards if true.
    Cycle(bool),
    /// Close the front tab.
    Close,
    /// Open the chosen document, in a new tab if true.
    Open(bool),
    /// Move selected item to trash.
    Delete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Label,
    Drawer,
    Page(usize),
    Retry,
    Kept,
    Line(usize),
    Result(usize),
    Heading(usize),
    Pin,
    Mark(u8),
    Sidebar,
    Row(Id),
    Tab(Id),
    Close(Id),
    Cancel,
    New(NodeKind),
    Dismiss,
    Clear,
    Created(Id),
    EndOffer,
    Restore,
    Root,
    Abandon([u8; 16]),
    Field,
}
// Only actions whose dispatch argument is transient need an explicit
// subject. A tree row or tab already carries its immutable node ID.
#[derive(Clone, PartialEq)]
pub(super) enum Subject {
    Target(TargetId),
    Notice(TargetId, bool, Option<Id>),
    Restore(Id, Id),
    Destination(Id),
    Created(Id),
    Message(String),
    Result(TargetId, picker::Choice),
    Recent(std::path::PathBuf, [u8; 32]),
    Recovery(kept::Part),
    Heading(deve_render::TextRevision, std::ops::Range<usize>),
}
#[derive(Clone, PartialEq)]
pub(super) struct Widget {
    pub owner: Option<Box<Subject>>,
    pub action: Action,
    pub role: Role,
    pub name: String,
    pub rect: Rect,
    pub indent: f32,
    pub hint: String,
    pub selected: bool,
    pub expanded: Option<bool>,
    pub focus: bool,
    pub status: bool,
    pub overlay: Option<PanelId>,
    pub disabled: bool,
    pub bold: bool,
    pub secondary: bool,
    pub field_bg: bool,
}
impl Widget {
    pub fn new(
        action: Action,
        role: Role,
        name: impl Into<String>,
        [x, y, width, height]: [f32; 4],
    ) -> Self {
        Self {
            owner: None,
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
            status: false,
            overlay: None,
            disabled: false,
            bold: false,
            secondary: false,
            field_bg: false,
        }
    }
    pub fn identify(&mut self, owner: Subject) {
        self.owner = Some(Box::new(owner));
    }
    pub fn same_control(&self, other: &Self) -> bool {
        use Action::*;
        if self.layer() != other.layer() {
            return false;
        }
        match (self.action, other.action) {
            (Line(_), Line(_)) => matches!((self.owner.as_deref(),other.owner.as_deref()),
                (Some(Subject::Recovery(a)),Some(Subject::Recovery(b))) if self.name == other.name && a.same_subject(b)),
            (Result(_), Result(_))
            | (Page(_), Page(_))
            | (Heading(_), Heading(_))
            | (Mark(_), Mark(_)) => self.owner == other.owner,
            (Label, Label) | (Clear, Clear) => {
                self.name == other.name && self.hint == other.hint && self.owner == other.owner
            }
            _ => self.action == other.action && self.owner == other.owner,
        }
    }
    pub fn hit(&self, x: f32, y: f32) -> bool {
        let r = self.rect;
        x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
    }
    pub fn layer(&self) -> PanelId {
        if let Some(id) = self.overlay {
            return id;
        }
        if self.status {
            PanelId::Status
        } else if self.rect.y < 38. {
            PanelId::Tabs
        } else {
            PanelId::Sidebar
        }
    }
}
impl Shell {
    pub(super) fn rows(&self) -> usize {
        ((self.active.panel.height() - 112.) / 26.) as usize
    }
    pub(super) fn check_trash(&mut self) {
        let trashed = self
            .tree
            .as_ref()
            .and_then(|tree| tree.node(self.doc))
            .is_some()
            && !self.side.live(self.doc);
        if self.active.trashed != trashed {
            self.active.trashed = trashed;
            self.active.say();
        }
    }
    pub(super) fn sync_ui(&mut self) {
        let had_control = self.focus.is_some() || self.outline.focus;
        let lang = self.language();
        let mut list = vec![Widget::new(
            Action::Sidebar,
            Role::Button,
            msg::tree::sidebar(lang),
            [78., 4., 32., 30.],
        )];
        self.tabs
            .widgets(&mut list, &self.side, &self.active.panel, self.doc);
        if self.side.visible {
            list.push(Widget::new(
                Action::Label,
                Role::Label,
                msg::tree::title(lang),
                [8., 43., 100., 31.],
            ));
            list.extend(self.side.widgets(self.rows()));
        }
        self.refresh_link();
        self.tree_widgets(&mut list);
        let survives = |action| {
            let old = self
                .active
                .panel
                .widgets
                .iter()
                .find(|w| w.status && w.action == action);
            list.iter()
                .any(|w| w.action == action && old.is_none_or(|old| w.same_control(old)))
        };
        // A release must not accept a replacement, even if the replacement
        // has already been presented and carries the very same caption.
        self.held = self.held.filter(|&action| survives(action));
        // A transient button (e.g. Dismiss) can disappear while focused.
        // Restore the origin only if it still exists in this window.
        if let Some(action) = self.focus
            && !survives(action)
        {
            let prior = self
                .previous_focus
                .take()
                .filter(|a| *a != action && survives(*a));
            self.focus_control(prior);
        }
        for w in &mut list {
            w.focus = self.focus == Some(w.action)
        }
        self.outline_widgets(&mut list);
        self.picker_widgets(&mut list);
        self.page_widgets(&mut list);
        self.kept_widgets(&mut list);
        if had_control && self.focus.is_none() && !self.outline.focus {
            self.focus_lost_at = Some(self.active.now);
        }
        for w in &mut list {
            if matches!(w.action, Action::Field) {
                w.identify(Subject::Target(self.target()))
            }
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
        match &event {
            Access(deve_editor::Access::Paused(c)) => self.page.paused = Some(c.as_str().into()),
            Access(_) => self.page.paused = None,
            Closed(c) => {
                self.page.terminal = true;
                self.page.paused = Some(c.as_str().into())
            }
            Failed { id: None, .. } => self.page.inventory = true,
            Given(_) | Snapshot => self.page.inventory = false,
            _ => {}
        }
        let snapshot = matches!(event, Snapshot);
        #[cfg(feature = "testkit")]
        if snapshot {
            self.page.snapshot = true
        }
        match event {
            Snapshot => self.side.update(self.tree.as_ref().unwrap(), None),
            Changed(ids) => self.side.update(self.tree.as_ref().unwrap(), Some(&ids)),
            other => return self.command_news(other),
        }
        if snapshot && std::mem::take(&mut self.tabs.restoring) {
            self.tabs
                .asleep
                .retain(|id, _| self.side.live(*id) && !self.side.folder(*id));
            self.tabs.order.retain(|id| {
                *id == self.doc
                    || self.tabs.asleep.contains_key(id)
                    || self.tabs.background.iter().any(|(d, _)| d == id)
            });
            if self.doc != Id::ROOT
                && !self.side.live(self.doc)
                && self.active.editor.is_none()
                && self.active.restore.is_some()
            {
                self.close_tab(self.doc)
            }
        }
        self.check_trash();
        self.reconcile(snapshot);
    }
    pub(super) fn focus_control(&mut self, action: Option<Action>) {
        // A deliberate move supersedes a lost control. The host clock need
        // not have advanced. `sync_ui` marks a loss after its own call.
        self.focus_lost_at = None;
        if action.is_some() {
            self.active.release();
            self.active.end_input();
        }
        if action != self.focus {
            self.previous_focus = self.focus;
        }
        self.focus = action;
        self.active.panel.outside = action.is_some();
        self.active.refresh(Scroll::Keep, false);
    }
    pub(super) fn activate(&mut self, a: Action) {
        if !matches!(a, Action::Root | Action::Dismiss)
            && !matches!(a,Action::Row(id) if self.side.folder(id)&&self.restoring())
        {
            self.actions.cancel_destination();
        }
        match a {
            Action::Tab(id) => self.open_tab(id, true),
            Action::Close(id) => self.close_tab(id),
            Action::Cancel => self.cancel(),
            Action::Kept => self.drawer(true),
            Action::Retry => self.try_now(true),
            Action::Sidebar => {
                self.side.visible = !self.side.visible;
                self.active.panel.sidebar = self.side.visible;
                self.focus_control(None);
            }
            Action::Row(id) if self.tree.as_ref().and_then(|t| t.node(id)).is_some() => {
                if self.restoring() && self.side.folder(id) {
                    self.restore_at(id);
                    return;
                }
                self.side.choose(id);
                if self.tree.as_ref().unwrap().node(id).unwrap().kind == NodeKind::Doc {
                    self.open_tab(id, self.tabs.command_click);
                    return;
                }
                self.focus_control(Some(a));
            }
            other => self.action(other),
        }
    }
    pub(super) fn key(&mut self, k: KeyPress) {
        match k {
            KeyPress::Sidebar => self.activate(Action::Sidebar),
            KeyPress::Cycle(back) => self.cycle(back),
            KeyPress::Close => self.close_tab(self.doc),
            KeyPress::Open(new) => {
                if let Some(Action::Row(id)) = self.focus {
                    self.tabs.command_click = new;
                    self.activate(Action::Row(id));
                    self.tabs.command_click = false;
                }
            }
            KeyPress::Escape => {
                self.cancel();
                self.held = None;
                self.focus_control(None)
            }
            KeyPress::Tab(back) => {
                let actions: Vec<_> = self
                    .active
                    .panel
                    .widgets
                    .iter()
                    .filter_map(|w| {
                        (w.overlay.is_none() && w.action != Action::Label).then_some(w.action)
                    })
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
                    self.press_control(a)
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
            Event::Middle(x, y) => {
                if let Some(w) = self.active.panel.widgets.iter().find(|w| w.hit(x, y)) {
                    match w.action {
                        Action::Tab(id) => self.close_tab(id),
                        Action::Close(id) => self.close_tab(id),
                        _ => {}
                    }
                }
            }
            Event::Wheel(_, y, dy) if y < 38. => self.scroll_tabs(dy < 0.),
            Event::Press(x, y, ..) | Event::CommandPress(x, y) => {
                self.tabs.command_click = matches!(event, Event::CommandPress(..));
                if let Some(w) = self
                    .active
                    .panel
                    .widgets
                    .iter()
                    .find(|w| w.hit(x, y) && w.action != Action::Label)
                {
                    self.held = Some(w.action);
                    self.focus_control(Some(w.action));
                } else if y >= 38. && (!self.side.visible || x >= 264.) {
                    // An explicit return to the document supersedes a lost
                    // control even if the host clock has not advanced.
                    self.focus_lost_at = None;
                    if self.focus.is_some() {
                        self.focus_control(None)
                    }
                    return false;
                }
            }
            Event::Release if self.held.is_some() => {
                let a = self.held.take().unwrap();
                if !matches!(a,Action::Row(id) if !self.side.live(id)) {
                    self.press_control(a);
                }
                self.tabs.command_click = false;
            }
            _ => return false,
        }
        true
    }
}
