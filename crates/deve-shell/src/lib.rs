//! One window, a tree and document tabs. The application owns time and presentation.
#![forbid(unsafe_code)]
mod commands;
#[cfg(test)]
mod history_tests;
pub use commands::Command;
use commands::send;
mod catalogue;
pub use catalogue::{MENU, MenuAction, MenuItem, Scope};
pub use deve_editor::{Direction, Motion, Unit};
mod field;
mod ime;
mod links;
#[cfg(feature = "probe")]
mod probe;
pub use field::{Answer, Call, Control, TargetId};
mod actions;
#[cfg(test)]
mod fixture;
#[cfg(test)]
mod frames;
mod outline;
mod panel;
pub use panel::images::{BODY_LIMIT, ImageFailure, ImageRequest};
mod picker;
mod place;
#[cfg(test)]
mod routing;
pub use place::{Tab, Workspace};
mod kept;
mod offline;
pub use offline::{Inventory, Scan};
mod page;
mod pointer;
mod sidebar;
mod status;
mod tabs;
mod windows;
pub use page::DesktopAction;
pub use windows::Fonts;
mod theme;
mod ui;
type Shared = std::rc::Rc<std::cell::RefCell<Resources>>;
use deve_i18n::msg;
pub use deve_i18n::{Context as Lang, Locale, Platform};
use deve_model::{NodeId as Id, NodeKind};
pub use status::printable;
/// A connection code for the opening and the status bar.
pub fn explain_connection(lang: Lang, code: &str) -> String {
    status::connection(lang, code)
}
pub use ui::KeyPress;
use ui::{Action, Subject, Widget};
const EN: Lang = Lang {
    locale: Locale::En,
    platform: Platform::Macos,
};

pub use accesskit::{Role, TreeUpdate};
use deve_client::{Address, Client, ClientError, Document};
use deve_editor::{Editor, HostEvent, Request};
use deve_render::{Delta, Limits, Resources, Scroll, raster};
pub use deve_render::{Font, FontError};
use panel::Panel;
pub use panel::{LayerInfo, ModeChoice as Mode, PanelId};
use std::{
    pin::Pin,
    task::{Context, Poll},
};

/// A window event, in logical points.
pub enum Event {
    /// A new viewport and its backing scale.
    Resize(f32, f32, f32),
    /// Dark appearance and increased contrast.
    Appearance(bool, bool),
    /// Positive towards the end of the document.
    Scroll(f32, f32),
    /// Vertical wheel delta at a window point.
    Wheel(f32, f32, f32),
    /// Window shortcut.
    Key(KeyPress),
    /// Catalogue identity, revalidated on receipt.
    Invoke(MenuAction),
    /// Change the presentation of this opening.
    Mode(Mode),
    /// Press at a window point with click count and shift state.
    Press(f32, f32, u8, bool),
    /// Modified press in the document list.
    CommandPress(f32, f32),
    /// Pointer and command modifier.
    Hover(f32, f32, bool),
    /// Command down in a pane, with Shift.
    LinkDown(f32, f32, bool),
    /// Release point and whether Command is still down.
    LinkUp(f32, f32, bool),
    /// The system declined a URL.
    OpenFailed,
    /// Middle button closes a tab.
    Middle(f32, f32),
    /// Continue in the original pane, including outside the window.
    Drag(f32, f32),
    /// Release or cancel, including another button.
    Release,
    /// Plain text committed at the current selection.
    Insert(String),
    /// Keyboard or menu action.
    Command(Command),
    /// Result of publishing Markdown.
    Taken(Ticket, bool),
    /// Plain text, if any, from the clipboard.
    Pasted(Ticket, Option<String>),
    /// Window gained or lost key status.
    Front(bool),
    /// The next scheduled call.
    Wake,
    /// Cancel an opening, close, or retry a failed close.
    Close,
}

/// One clipboard request for one opening. Equality is by identity.
#[derive(Debug, Clone)]
pub struct Ticket(std::sync::Arc<()>);
impl PartialEq for Ticket {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Ticket {}

/// Platform work after input or client news.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    /// Publish text then return Taken.
    Write(Ticket, String),
    /// Read text then return Pasted.
    Read(Ticket),
    /// The disk has released this window.
    Quit,
    /// Cancel termination and let the user retry.
    Stay,
    /// Unclaimed text key.
    Beep,
    /// Explicit web or mail gesture.
    Open(String),
}

/// Construction failed before any document was opened.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid platform font.
    #[error(transparent)]
    Font(#[from] FontError),
    /// No free opening or local storage.
    #[error(transparent)]
    Open(#[from] ClientError),
}

type Closing = Pin<Box<dyn Future<Output = (Document, Result<(), ClientError>)>>>;

/// The application polls on each client wake. Draw only when marked.
pub struct Shell {
    image_address: Option<fn(&str) -> Option<String>>,
    offline: offline::Offline,
    kept: kept::Drawer,
    page: page::Page,
    client: Option<Client>,
    active: Opening,
    doc: Id,
    branch: deve_model::BranchId,
    tabs: tabs::Tabs,
    actions: actions::Actions,
    tree: Option<deve_client::Tree>,
    side: sidebar::Sidebar,
    focus: Option<Action>,
    previous_focus: Option<Action>,
    focus_lost_at: Option<u64>,
    links: links::Links,
    outline: outline::Outline,
    picker: Option<picker::Picker>,
    recent: Vec<Id>,
    held: Option<Action>,
}

struct Opening {
    inventory_changed: bool,
    restore: Option<place::Place>,
    trashed: bool,
    lang: Lang,
    input: ime::Input,
    document: Option<Document>,
    closing: Option<Closing>,
    hold_close: bool,
    leave_by: Option<u64>,
    waived: Option<deve_editor::EditId>,
    more_lost: std::collections::VecDeque<deve_editor::Reason>,
    warned: Option<deve_editor::EditId>,
    warning_shown: bool,
    lost_on_close: bool,
    lost: Option<deve_editor::Reason>,
    clipboard: Option<(Ticket, Command, u64, deve_editor::Selection)>,
    effect: Option<Effect>,
    editor: Option<Editor>,
    panel: Panel,
    stopped: bool,
    failed: bool,
    retry: bool,
    notice: Option<&'static str>,
    edge: Option<(u64, f32, f32)>,
    front: bool,
    blink_at: Option<u64>,
    lit: bool,
    now: u64,
    idle_at: Option<u64>,
}

// Polling is also the handoff point. Never look ahead past a request.
fn drain(
    editor: &mut Editor,
    now: u64,
    leaving: bool,
    mut exchange: impl FnMut(Vec<Request>, bool) -> Option<HostEvent>,
) -> (bool, bool) {
    let mut changed = false;
    let mut follow = false;
    for n in 0..=256 {
        // At the first pause finish its handoff, even if the next event
        // would immediately restore access.
        let done = n == 256 || (leaving && editor.may_change().is_err());
        let Some(event) = exchange(editor.requests(), done) else {
            return (changed, follow);
        };
        // Only an answer that explicitly places the caret overrides the
        // selection carried along by changes from the host.
        let before = editor.selection();
        let change = editor.take(now, event);
        follow |= before.carried(&change, editor.view()) != editor.selection();
        changed = true;
    }
    (changed, follow)
}

impl Shell {
    /// Open on the supplied connection, always with backups.
    pub fn new(client: Client, address: Address, fonts: Vec<Font>) -> Result<Self, Error> {
        Self::window(client, address, fonts, EN, str::cmp)
    }
    /// Window with platform language and collation.
    pub fn window(
        client: Client,
        address: Address,
        fonts: Vec<Font>,
        lang: Lang,
        compare: fn(&str, &str) -> std::cmp::Ordering,
    ) -> Result<Self, Error> {
        Self::repository(
            client,
            address.branch,
            Some(address.doc),
            fonts,
            lang,
            compare,
        )
    }
    /// Open the tree and optionally one document.
    pub fn repository(
        client: Client,
        branch: deve_model::BranchId,
        doc: Option<Id>,
        fonts: Vec<Font>,
        lang: Lang,
        compare: fn(&str, &str) -> std::cmp::Ordering,
    ) -> Result<Self, Error> {
        Fonts::new(fonts)?.repository(client, branch, doc, lang, compare)
    }
}
impl Fonts {
    /// Use the same font resources for another repository.
    pub fn repository(
        &self,
        client: Client,
        branch: deve_model::BranchId,
        doc: Option<Id>,
        lang: Lang,
        compare: fn(&str, &str) -> std::cmp::Ordering,
    ) -> Result<Shell, Error> {
        let tree = client.tree(branch)?;
        let document = doc
            .map(|doc| client.open(Address { branch, doc }, true))
            .transpose()?;
        let doc = doc.unwrap_or(Id::ROOT);
        let mut shell = self.start_page(lang, compare);
        shell.tree = Some(tree);
        shell.client = Some(client);
        shell.doc = doc;
        shell.branch = branch;
        shell.tabs = tabs::Tabs::new(doc);
        shell.active = Opening::new(document, self.0.clone(), lang);
        shell.recent = vec![doc];
        shell.sync_ui();
        Ok(shell)
    }
    /// A window without a host, tree or document.
    pub fn start_page(&self, lang: Lang, compare: fn(&str, &str) -> std::cmp::Ordering) -> Shell {
        let doc = Id::ROOT;
        let branch = deve_model::BranchId::MAIN;
        let document = None;
        Shell {
            image_address: None,
            offline: Default::default(),
            kept: Default::default(),
            page: Default::default(),
            client: None,
            tree: None,
            doc,
            branch,
            actions: Default::default(),
            tabs: tabs::Tabs::new(doc),
            side: sidebar::Sidebar::new(compare),
            focus: None,
            previous_focus: None,
            focus_lost_at: None,
            links: Default::default(),
            outline: Default::default(),
            picker: None,
            recent: vec![doc],
            held: None,
            active: Opening::new(document, self.0.clone(), lang),
        }
    }
}
impl Shell {
    /// Apply window input.
    pub fn handle(&mut self, now: u64, event: Event) {
        self.active.now = now;
        if self.kept_event(&event) {
            self.sync_ui();
            return;
        }
        if self.page_event(&event) {
            self.sync_ui();
            return;
        }
        if self.picker.is_some() && self.picker_event(&event) {
            self.sync_ui();
            return;
        }
        // The link and the outline can both move focus or hide the
        // sidebar before ordinary pointer dispatch reaches the tree.
        if let Event::LinkDown(x, y, _) = event
            && !self.leave_name(x, y)
        {
            self.sync_ui();
            return;
        }
        if self.image_event(&event) {
            return;
        }
        if self.outline_event(&event) {
            self.sync_ui();
            return;
        }
        if self.link_event(&event) {
            self.sync_ui();
            return;
        }
        if let Event::Appearance(dark, high) = event {
            if self.active.panel.recolor(theme::Theme::new(dark, high)) {
                self.active.refresh(Scroll::Keep, false);
                self.sync_ui()
            }
            return;
        }
        if let Event::Invoke(action) = event {
            self.invoke(action);
            self.sync_ui();
            return;
        }
        if matches!(
            event,
            Event::Key(_)
                | Event::Mode(_)
                | Event::Command(_)
                | Event::Insert(_)
                | Event::Press(..)
                | Event::Middle(..)
                | Event::CommandPress(..)
        ) {
            self.actions.interacted = true;
            self.actions.auto_open = None;
        }
        if matches!(event, Event::Insert(_)) && self.navigating() {
            self.missed(now)
        }
        if matches!(event, Event::Close) {
            self.quit(now);
            self.sync_ui();
            return;
        }
        if let Event::Taken(ticket, _) | Event::Pasted(ticket, _) = &event {
            if self
                .actions
                .edit
                .as_mut()
                .is_some_and(|e| e.entry.answer(ticket, &event))
            {
                self.sync_ui();
                return;
            }
            if let Some((_, o)) = self
                .tabs
                .background
                .iter_mut()
                .find(|(_, o)| o.clipboard.as_ref().is_some_and(|t| t.0 == *ticket))
            {
                o.handle(now, event);
                return;
            }
            if self
                .active
                .clipboard
                .as_ref()
                .is_none_or(|t| t.0 != *ticket)
            {
                return;
            }
            self.active.handle(now, event);
            self.sync_ui();
            return;
        }
        if matches!(event, Event::Command(_) | Event::Insert(_))
            && !self.naming()
            && !self.document_input(now)
        {
            return;
        }
        if !self.tree_input(&event) && !self.route(&event) {
            self.active.handle(now, event)
        } else {
            self.active.active()
        }
        self.sync_ui()
    }
    /// Drain client work before returning a platform effect.
    pub fn poll(&mut self, now: u64, cx: &mut Context<'_>) -> Option<Effect> {
        self.active.now = now;
        for i in 0..256 {
            let Some(Poll::Ready(Some(event))) = self.tree.as_mut().map(|t| t.poll_next(cx)) else {
                break;
            };
            use deve_client::TreeEvent::*;
            self.offline.dirty |=
                matches!(&event, Given(_) | Abandoned(_) | Ended(_) | Failed { .. });
            self.news(event);
            if i == 255 {
                cx.waker().wake_by_ref();
            }
        }
        self.poll_image(cx.waker());
        self.outline_tick(now);
        self.drag_tick(now);
        self.open_created();
        let effect = self
            .poll_tabs(now, cx)
            .or_else(|| self.actions.edit.as_mut()?.entry.effect())
            .or_else(|| self.picker.as_mut()?.entry.effect())
            .or_else(|| self.links.external.take().map(Effect::Open))
            .or_else(|| std::mem::take(&mut self.actions.beep).then_some(Effect::Beep));
        self.follow_fragment();
        for o in
            std::iter::once(&mut self.active).chain(self.tabs.background.iter_mut().map(|(_, o)| o))
        {
            self.offline.dirty |= std::mem::take(&mut o.inventory_changed);
        }
        self.offer_kept();
        self.sync_ui();
        if effect == Some(Effect::Quit) {
            self.tree.take();
            if let Some(client) = self.client.take() {
                client.shutdown();
            }
        }
        effect
    }
    /// The user has explicitly accepted an outstanding local write.
    pub fn waived_write(&self) -> bool {
        self.actions.waived()
    }
    /// Inspect outgoing requests for tests.
    #[cfg(feature = "testkit")]
    pub fn observe_handoff(&mut self, f: impl Fn(&Request) + 'static) {
        self.active.observe_handoff(f)
    }
    /// Whether the system should keep an existing input client.
    pub fn live_target(&self, id: TargetId) -> bool {
        self.target() == id
            || self.active.input.id == id
            || self.tabs.background.iter().any(|(_, o)| o.input.id == id)
    }
    /// Reserve title bar controls before the platform moves the window.
    pub fn control_at(&self, x: f32, y: f32) -> bool {
        self.active
            .panel
            .widgets
            .iter()
            .any(|w| w.hit(x, y) && w.action != Action::Label)
    }
    /// An IME owns keys during marked text.
    pub fn marked_text(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|p| p.entry.field.field.marked().is_some())
            || self.active.composing()
            || self
                .actions
                .edit
                .as_ref()
                .is_some_and(|e| e.entry.field.field.marked().is_some())
    }
    /// Whether navigation keys belong to a control.
    pub fn navigating(&self) -> bool {
        self.picker.is_none()
            && (self.kept.focus.is_some()
                || self.focus.is_some()
                || self.outline.focus
                || self.doc == Id::ROOT)
            && self.actions.edit.is_none()
    }
    /// A name field receives Return, Escape and ordinary text.
    pub fn naming(&self) -> bool {
        self.actions.edit.is_some()
    }
    /// Menu locale.
    pub fn language(&self) -> Lang {
        self.active.lang
    }
    /// Availability for both the menu and execution.
    pub fn enabled(&self, c: Command) -> bool {
        if let Some(e) = &self.actions.edit {
            return e.entry.enabled(c);
        }
        !self.outline.focus
            && self.focus.is_none()
            && self.kept.focus.is_none()
            && self.active.enabled(c)
    }
    /// Identity for this document opening.
    pub fn target(&self) -> TargetId {
        if let Some(p) = &self.picker {
            return p.entry.field.id();
        }
        self.actions
            .edit
            .as_ref()
            .map_or_else(|| self.active.target(), |e| e.entry.field.id())
    }
    /// Take the outstanding instruction to forget preedit.
    pub fn take_discard(&mut self) -> Option<TargetId> {
        self.actions
            .discard
            .take()
            .or_else(|| self.tabs.discard())
            .or_else(|| self.active.take_discard())
    }
    /// Texts outside the document, oldest first.
    pub fn refused(&self) -> impl ExactSizeIterator<Item = &str> {
        self.active.refused()
    }
    fn missed(&mut self, now: u64) {
        self.active.notice = Some(msg::desktop::edit_failed(self.language()));
        self.active.say();
        self.actions.beep |= self
            .actions
            .last_beep
            .is_none_or(|t| now.saturating_sub(t) > 400);
        self.actions.last_beep = Some(now);
    }
    // Direct commands and text services must agree even if a transient
    // control vanished earlier in this turn of the host clock.
    fn document_input(&self, now: u64) -> bool {
        self.focus.is_none()
            && !self.outline.focus
            && self.kept.focus.is_none()
            && self.focus_lost_at != Some(now)
    }
    /// Route an input method call to its original target.
    pub fn input(&mut self, now: u64, id: TargetId, call: Call) -> Answer {
        if id == self.target()
            && matches!(
                call,
                Call::Key | Call::Mark(..) | Call::Insert(..) | Call::Command(_) | Call::Unmark
            )
        {
            self.actions.interacted = true;
            self.actions.auto_open = None;
            if matches!(call, Call::Insert(..)) && self.navigating() {
                self.missed(now)
            }
        }
        if self.picker.is_some() {
            self.active.now = now;
            return self.picker_input(id, call);
        }
        if self.actions.edit.is_some() && id == self.target() {
            self.active.now = now;
            return self.name_input(call);
        }
        if !self.document_input(now) {
            return Answer::None;
        }
        let was_empty = self.active.input.refused.is_empty();
        let answer = self.active.input(now, id, call);
        if was_empty != self.active.input.refused.is_empty() {
            self.offer_kept();
            self.sync_ui();
        }
        answer
    }
    #[cfg(feature = "probe")]
    /// Exact source for the fixture guard and for comparing replay steps.
    pub fn source(&self) -> Option<String> {
        self.active.source()
    }
    #[cfg(feature = "probe")]
    /// Return the independent field identity and its visible contents.
    pub fn probe_field(&self) -> Option<(TargetId, &str)> {
        self.active.probe_field()
    }
    #[cfg(feature = "probe")]
    /// Stop recording on the wrong document.
    pub fn wrong_fixture(&mut self) {
        self.active.wrong_fixture()
    }
    #[cfg(feature = "probe")]
    /// Begin beside the emoji or over the following two grapheme clusters.
    pub fn prepare_probe(
        &mut self,
        fixture: &str,
        field: bool,
        selection: bool,
    ) -> Option<TargetId> {
        self.active.prepare_probe(fixture, field, selection)
    }
    #[cfg(feature = "probe")]
    /// Interleave one external action with calls from the target's client.
    pub fn probe_act(&mut self, act: &str) -> bool {
        self.active.probe_act(act)
    }
    /// A mark survives drawing until the platform hands the picture over.
    pub fn marked(&self) -> bool {
        self.active.marked()
    }
    /// Panel placements and changes in stacking order.
    pub fn panels(&self) -> &[LayerInfo] {
        self.active.panels()
    }
    /// Acknowledge exactly the placement drawn or removed by the platform.
    pub fn presented(&mut self, picture: LayerInfo) {
        if self.active.panel.accepted(picture) {
            if picture.id == PanelId::Recovery {
                self.kept.present()
            }
            if picture.id == PanelId::Outline {
                self.outline_presented()
            }
            self.acknowledge(picture.id)
        }
        self.active.presented(picture)
    }
    /// The vertical position and its upper bound, in points.
    pub fn offset(&self) -> Option<(f32, f32)> {
        self.active.offset()
    }
    // The same modal boundary governs publication and late delivery.
    fn reachable(&self, action: Action) -> bool {
        if self.picker.is_some() {
            return matches!(action, Action::Field | Action::Result(_));
        }
        if self.actions.edit.is_some() {
            return action == Action::Field;
        }
        if self.kept.asking() || self.active.retry {
            return matches!(action, Action::Line(_) | Action::Drawer);
        }
        if self.actions.asking() || self.active.confirming() {
            return matches!(action, Action::Dismiss | Action::Cancel);
        }
        if self.page.start {
            return matches!(action, Action::Line(_) | Action::Drawer | Action::Page(_));
        }
        true
    }
    fn accessible_document(&self) -> bool {
        self.reachable(Action::Label)
            && self.focus.is_none()
            && !self.outline.focus
            && !self.kept.open
            && !self.active.composing()
    }
    fn accessible_press(&mut self, action: Action) {
        match action {
            Action::Label | Action::Field | Action::Drawer => return,
            Action::Line(i) if self.inert_text(i) => return,
            Action::Line(i) => {
                self.kept.select(Some(i));
                self.kept_press(i);
            }
            Action::Page(i) => self.choose_page(i),
            Action::Result(i) => self.choose_result(i),
            Action::Pin => self.invoke(MenuAction::Pin),
            Action::Heading(i) => self.go_heading(i),
            Action::Mark(_) => self.show_outline(true),
            _ => {
                self.focus_control(Some(action));
                self.press_control(action);
            }
        }
        self.sync_ui();
    }
    /// A window, its visible lines and its status.
    pub fn accessibility(&mut self) -> TreeUpdate {
        let mut tree = self.active.accessibility();
        for (id, node) in &mut tree.nodes {
            if id.0 >= panel::WIDGET
                && let Some(w) = self.active.panel.widget(id.0)
            {
                if let Action::Line(index) = w.action
                    && let Some(subject) = self.subject(index)
                {
                    node.set_label(format!("{} · {subject}", node.label().unwrap_or_default()));
                }
                if let Action::Line(i) = w.action
                    && self.inert_text(i)
                {
                    node.clear_actions();
                }
                if let Action::Line(i) = w.action
                    && let Some(title) = self.page_title(i)
                {
                    node.set_label(title);
                }
                if matches!(w.action, Action::Line(_) | Action::Drawer) {
                    for (down, action) in [
                        (false, accesskit::Action::ScrollUp),
                        (true, accesskit::Action::ScrollDown),
                    ] {
                        if self.kept.can_page(down) {
                            node.add_action(action);
                        }
                    }
                }
                if w.disabled || !self.reachable(w.action) {
                    node.set_disabled();
                    node.clear_actions();
                }
            } else if node.role() == Role::MultilineTextInput && !self.accessible_document() {
                node.set_read_only();
                node.set_disabled();
                node.clear_actions();
            } else if node.role() == Role::Button
                && (!self.reachable(Action::Label) || self.kept.open)
            {
                node.set_disabled();
                node.clear_actions();
            }
        }
        tree
    }
    /// Only dispatch an action against the same presented controls and text.
    pub fn accessible_action(&mut self, now: u64, request: accesskit::ActionRequest) {
        use accesskit::{Action as A, ActionData as D};
        if request.target_tree != accesskit::TreeId::ROOT {
            return;
        }
        self.active.now = now;
        match (request.action, request.target_node.0, request.data) {
            (A::Click, id, _) if (panel::images::IMAGE..panel::WIDGET - 1).contains(&id) => {
                if self.reachable(Action::Label) && !self.kept.open {
                    self.image_click(id)
                }
            }
            (action @ (A::Click | A::ScrollUp | A::ScrollDown), id, _) if id >= panel::WIDGET => {
                let p = &self.active.panel;
                let Some(w) = p.widget(id) else {
                    return;
                };
                if w.disabled || !self.reachable(w.action) || p.layers[w.layer() as usize].dirty {
                    return;
                }
                if action == A::Click {
                    self.accessible_press(w.action);
                } else if matches!(w.action, Action::Line(_) | Action::Drawer) {
                    self.kept.page(action == A::ScrollDown);
                    self.sync_ui();
                }
            }
            (A::SetValue, id, Some(D::Value(text)))
                if id >= panel::WIDGET
                    && self.active.panel.widget(id).is_some_and(|w| {
                        w.action == Action::Field
                            && !w.disabled
                            && self.reachable(w.action)
                            && !self.active.panel.layers[w.layer() as usize].dirty
                    })
                    && !self.marked_text()
                    && (self.actions.edit.is_some() || self.picker.is_some()) =>
            {
                self.handle(now, Event::Command(Command::SelectAll));
                self.handle(now, Event::Insert(text.into()));
            }
            (A::SetValue, target, Some(D::Value(text)))
                if target == self.active.panel.area.0
                    && self.active.gate().is_ok()
                    && self.accessible_document()
                    && !text.is_empty()
                    && self
                        .active
                        .accessibility()
                        .nodes
                        .iter()
                        .any(|(id, n)| id.0 == target && n.supports_action(A::SetValue)) =>
            {
                self.handle(now, Event::Command(Command::SelectAll));
                self.handle(now, Event::Insert(text.into()));
            }
            _ => {}
        }
    }
    /// Text on screen for platform font fallback.
    pub fn lines(&mut self) -> impl Iterator<Item = &str> {
        self.active.lines()
    }
    /// Rebuild with additional font faces while holding the current line.
    pub fn set_fonts(&mut self, fonts: Vec<Font>) -> Result<(), FontError> {
        self.active.set_fonts(fonts)?;
        self.sync_ui();
        Ok(())
    }
    /// Number of displayed body glyphs.
    #[cfg(feature = "testkit")]
    pub fn glyphs(&mut self) -> usize {
        self.active.glyphs()
    }
    /// The full visible height, with width including any row padding.
    pub fn draw(
        &mut self,
        id: PanelId,
        pixels: &mut [u8],
        width: u32,
    ) -> Result<(), raster::Error> {
        self.active.panel.images.address = self.image_address;
        self.active.draw(id, pixels, width)
    }
    /// Use the transport parser to obtain the ASCII address before drawing.
    pub fn image_addresses(&mut self, parse: fn(&str) -> Option<String>) {
        self.image_address = Some(parse);
    }
    /// Earliest absolute deadline on the caller's millisecond clock.
    pub fn next_wake(&self) -> Option<u64> {
        self.active
            .next_wake()
            .into_iter()
            .chain(self.tabs.wake())
            .chain(self.outline.due)
            .chain(
                self.tabs
                    .quitting
                    .filter(|end| self.actions.writing() && self.active.now < *end),
            )
            .chain(self.actions.wake(self.active.now))
            .min()
    }
    /// Drop any spare surface when idle.
    pub fn idle(&self) -> bool {
        self.active.idle()
    }
    /// Insertion point in window coordinates, also during a blink.
    pub fn caret(&self) -> Option<deve_render::Rect> {
        self.active.caret()
    }
}
impl Opening {
    fn new(document: Option<Document>, resources: Shared, lang: Lang) -> Self {
        let mut panel = Panel::new(
            resources,
            if document.is_some() {
                status::opening(lang, deve_client::Waiting::Host("Connecting".into()))
            } else {
                String::new()
            },
        );
        panel.lang = lang;
        Self {
            lang,
            input: ime::Input::default(),
            inventory_changed: false,
            restore: None,
            trashed: false,
            document,
            panel,
            editor: None,
            closing: None,
            hold_close: false,
            leave_by: None,
            waived: None,
            more_lost: Default::default(),
            warned: None,
            warning_shown: false,
            lost_on_close: false,
            lost: None,
            clipboard: None,
            effect: None,
            stopped: false,
            failed: false,
            retry: false,
            notice: None,
            edge: None,
            front: false,
            blink_at: None,
            lit: true,
            now: 0,
            idle_at: None,
        }
    }
    /// A mark survives drawing until the platform hands the picture over.
    pub fn marked(&self) -> bool {
        self.panels().iter().any(|p| p.dirty)
    }
    /// Panel placements and changes in stacking order.
    pub fn panels(&self) -> &[LayerInfo] {
        &self.panel.layers
    }
    /// Acknowledge exactly the placement drawn or removed by the platform.
    pub fn presented(&mut self, picture: LayerInfo) {
        self.panel.presented(picture)
    }
    /// The vertical position and its upper bound, in points.
    pub fn offset(&self) -> Option<(f32, f32)> {
        self.panel.offset()
    }
    /// A window, its visible lines and its status.
    pub fn accessibility(&mut self) -> TreeUpdate {
        self.panel.tree(frame(&mut self.editor))
    }
    /// Text on screen for platform font fallback.
    pub fn lines(&mut self) -> impl Iterator<Item = &str> {
        self.panel.lines(frame(&mut self.editor))
    }
    /// Rebuild with additional font faces while holding the current line.
    pub fn set_fonts(&mut self, fonts: Vec<Font>) -> Result<(), FontError> {
        self.panel.set_fonts(fonts)?;
        self.refresh(Scroll::Keep, false);
        Ok(())
    }
    /// Number of displayed body glyphs.
    #[cfg(feature = "testkit")]
    pub fn glyphs(&mut self) -> usize {
        self.panel.glyphs()
    }
    /// The full visible height, with width including any row padding.
    pub fn draw(
        &mut self,
        id: PanelId,
        pixels: &mut [u8],
        width: u32,
    ) -> Result<(), raster::Error> {
        self.panel.draw(id, pixels, width)
    }
    /// Earliest absolute deadline on the caller's millisecond clock.
    pub fn next_wake(&self) -> Option<u64> {
        if self.closing.is_some() || self.stopped || self.hold_close && !self.waiting() {
            return self.idle_at;
        }
        [
            self.idle_at,
            self.panel.due(self.now),
            self.leave_by,
            self.blink_at,
            self.edge.map(|e| e.0),
            self.editor.as_ref().and_then(Editor::next_call),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    /// Drop any spare surface when idle.
    pub fn idle(&self) -> bool {
        self.idle_at.is_none()
    }

    fn refresh(&mut self, scroll: Scroll, advance: bool) {
        let f = self.editor.as_mut().and_then(|e| e.frame().ok());
        self.panel.pointer_down = f.as_ref().is_some_and(|f| f.pointer_down);
        if !self.panel.pointer_down {
            self.edge = None;
        }
        self.panel.selection = f.as_ref().map(|f| f.selection);
        self.panel
            .refresh(f.map(|f| f.document), self.now, scroll, advance);
        let origin = frame(&mut self.editor)
            .and_then(|doc| self.panel.start(doc))
            .or(self.panel.caret);
        let field = self
            .input
            .composing
            .as_ref()
            .filter(|f| f.marked().is_some());
        #[cfg(feature = "probe")]
        let (field, origin) = if let Some(control) = self
            .input
            .control
            .as_ref()
            .filter(|_| self.input.focus_field || field.is_none())
        {
            (
                Some(&control.field),
                Some(deve_render::Rect {
                    x: 40.,
                    y: 220.,
                    width: 1.,
                    height: 24.,
                }),
            )
        } else {
            (field, origin)
        };
        self.panel
            .blink(field.is_none() && self.front && self.lit && !self.panel.outside);
        self.panel.overlay(field, origin);
        self.say();
    }
    /// Insertion point in window coordinates, also during a blink.
    pub fn caret(&self) -> Option<deve_render::Rect> {
        self.panel.caret
    }
    /// Apply input. Poll afterwards to perform pending client work.
    pub fn handle(&mut self, now: u64, event: Event) {
        self.now = now;
        // Ending input can itself create the first refusal. It was never
        // offered for discard. Check again below in case the gate changed.
        if matches!(event, Event::Command(Command::DiscardRefused))
            && !self.enabled(Command::DiscardRefused)
        {
            return;
        }
        #[cfg(feature = "probe")]
        if self.input.focus_field
            && matches!(
                event,
                Event::Close | Event::Command(_) | Event::Mode(_) | Event::Press(..)
            )
        {
            if let Event::Press(x, y, ..) = event
                && self.panel.inside(x, y)
            {
                return;
            }
            self.leave_field();
        }
        if matches!(
            event,
            Event::Close
                | Event::Command(_)
                | Event::Mode(_)
                | Event::Insert(_)
                | Event::Taken(..)
                | Event::Pasted(..)
        ) && self.input.composing.is_some()
        {
            self.end_input();
            self.refresh(Scroll::Keep, false);
        }
        let scroll = match event {
            Event::Resize(w, h, s) => {
                self.panel.resize(w, h, s);
                Scroll::Keep
            }
            Event::Hover(..)
            | Event::LinkDown(..)
            | Event::LinkUp(..)
            | Event::OpenFailed
            | Event::Appearance(..)
            | Event::Invoke(_)
            | Event::Key(_)
            | Event::Middle(..)
            | Event::CommandPress(..) => {
                return;
            }
            Event::Wheel(_, _, y) => Scroll::By(Delta::new(0., y).unwrap_or_default()),
            Event::Scroll(x, y) => {
                let Some(delta) = Delta::new(x, y) else {
                    return;
                };
                Scroll::By(delta)
            }
            Event::Press(x, y, count, shift) => {
                self.release();
                if self.input.composing.is_some() {
                    self.click_away(x, y)
                } else {
                    self.press(x, y, count, shift);
                }
                Scroll::Keep
            }
            Event::Drag(x, y) => {
                self.drag(x, y);
                Scroll::Keep
            }
            Event::Release => {
                self.release();
                Scroll::Keep
            }
            Event::Mode(mode) => {
                self.release();
                self.panel.in_right = false;
                self.panel.mode = mode;
                Scroll::Keep
            }
            Event::Command(c) => {
                if !self.enabled(c) {
                    return;
                }
                self.release();
                let result = self.command(c);
                self.finish(result)
            }
            Event::Taken(id, ok) => {
                let result = self.answer(id, ok, None);
                self.finish(result)
            }
            Event::Pasted(id, text) => {
                let result = self.answer(id, false, text);
                self.finish(result)
            }
            Event::Insert(text) => {
                self.release();
                let result = self.insert(&text);
                self.finish(result)
            }
            Event::Front(front) => {
                if !front {
                    self.panel.images.hidden();
                }
                self.front = front;
                if !front {
                    self.release();
                }
                if !front && let Some(e) = &mut self.editor {
                    e.end_step(now);
                    self.flush();
                }
                Scroll::Keep
            }
            Event::Wake => return,
            Event::Close => {
                self.release();
                if self.leave_by.is_some() || self.document.is_none() {
                    return;
                }
                // A presentation during a later wait cannot authorize
                // a close requested before the warning reached the screen.
                if self.confirming() && !self.warning_shown {
                    self.effect = Some(Effect::Stay);
                    return;
                }
                self.leave_by = Some(now.saturating_add(1000));
                self.clipboard = None;
                self.effect = None;
                if let Some(e) = &mut self.editor {
                    e.end_step(now);
                }
                self.flush();
                // end_step can expire a gap and change the displayed text.
                self.refresh(Scroll::Keep, false);
                self.try_close();
                return;
            }
        };
        self.active();
        self.refresh(scroll, false);
    }
    fn active(&mut self) {
        let now = self.now;
        self.lit = true;
        self.blink_at = self.front.then(|| now.saturating_add(500));
        self.idle_at = Some(now.saturating_add(10_000));
    }

    fn waiting(&self) -> bool {
        self.leave_by.is_some_and(|end| self.now < end)
            && !self.failed
            && self
                .editor
                .as_ref()
                .is_some_and(|e| e.may_change().is_ok() && e.pending().next().is_some())
    }
    fn try_close(&mut self) {
        if self.leave_by.is_none() || self.waiting() {
            return;
        }
        // Each consent belongs to one command. Edit numbers increase
        // within this editor, including across retries.
        if self.warning_shown {
            if let Some(edit) = self.warned.take() {
                self.waived = Some(edit);
            } else if let Some(reason) = self.more_lost.pop_front() {
                self.lost = Some(reason);
                self.warn();
            }
        }
        let unseen = self.lost.is_some() && self.warned.is_none() && !self.warning_shown;
        if self.hold_close
            && !unseen
            && !self.lost_on_close
            && self
                .editor
                .as_ref()
                .and_then(|e| outstanding(e, self.waived))
                .is_none_or(|p| self.warned == Some(p) && self.warning_shown)
        {
            return;
        }
        self.leave_by = None;
        let Some(editor) = &self.editor else {
            // Even if start succeeded and the editor refused its text, never
            // replace an earlier backup with an empty one.
            self.document.take();
            self.stopped = true;

            self.effect = Some(Effect::Quit);
            return;
        };
        // Text backups cannot represent history commands. Require a second
        // close for the same outstanding command, never replay it blindly.
        let pending = outstanding(editor, self.waived);
        if std::mem::take(&mut self.lost_on_close)
            || unseen
            || pending.is_some() && (self.warned != pending || !self.warning_shown)
        {
            self.warned = pending.filter(|_| !unseen);
            self.warn();
            self.say();
            self.effect = Some(Effect::Stay);
            return;
        }
        let mut backup = editor.backup();
        self.input.include(&mut backup);
        let Some(mut document) = self.document.take() else {
            return;
        };
        self.closing = Some(Box::pin(async move {
            let result = document.close(backup).await;
            (document, result)
        }));
    }

    /// Drain notifications before advancing speculative layout.
    pub fn poll(&mut self, now: u64, cx: &mut Context<'_>) -> Option<Effect> {
        self.now = now;
        self.idle_at.take_if(|t| *t <= now);
        if self.blink_at.is_some_and(|t| self.idle() || t <= now) {
            self.lit = self.idle() || !self.lit;
            self.blink_at = self.idle_at.map(|_| now.saturating_add(500));
            self.panel
                .blink(self.lit && self.front && !self.composing() && !self.panel.outside);
        }
        if self.effect.is_some() {
            return self.effect.take();
        }
        self.scroll_edge();
        if let Some(closing) = &mut self.closing {
            let Poll::Ready((document, result)) = closing.as_mut().poll(cx) else {
                return None;
            };
            self.closing = None;
            if result.is_ok() {
                self.stopped = true;

                return Some(Effect::Quit);
            }
            self.document = Some(document);
            self.retry = true;
            self.say();
            return Some(Effect::Stay);
        }
        if self.stopped || self.document.is_none() {
            return None;
        }
        let document = self.document.as_mut().expect("live opening");
        let mut changed = false;
        if self.editor.is_none() {
            match document.poll_start(cx) {
                Poll::Pending => {
                    if let Some(reason) = document.waiting() {
                        self.panel.say(status::opening(self.lang, reason));
                    }
                    return None;
                }
                Poll::Ready(Err(error)) => {
                    self.stopped = true;
                    self.panel.say(status::failed(self.lang, &error));
                    return None;
                }
                Poll::Ready(Ok(start)) => {
                    self.input.limit = start.max_edit;
                    let Ok(editor) = Editor::open(start, now) else {
                        self.stopped = true;
                        self.panel.say(msg::status::invalid(self.lang).into());
                        return None;
                    };
                    self.editor = Some(editor);
                    self.inventory_changed = true;
                    changed = true;
                }
            }
        }
        let editor = self.editor.as_mut().unwrap();
        if editor.next_call().is_some_and(|t| t <= now) {
            editor.tick(now);
            changed = true;
        }
        let (news, follow) = drain(
            editor,
            now,
            self.leave_by.is_some(),
            |requests, yield_now| {
                send(document, requests, &self.input, &mut self.failed);
                if yield_now {
                    cx.waker().wake_by_ref();
                    return None;
                }
                match document.poll_next(cx) {
                    Poll::Ready(event) => {
                        self.inventory_changed |= matches!(
                            &event,
                            Some(
                                HostEvent::Refused { .. }
                                    | HostEvent::Unknown { .. }
                                    | HostEvent::Closed { .. }
                            )
                        );
                        event
                    }
                    Poll::Pending => None,
                }
            },
        );
        if changed || news {
            let scroll = if let Some(place) = self.restore.take() {
                place.restore(editor, now)
            } else if follow {
                commands::bring(editor).unwrap_or(Scroll::Keep)
            } else {
                Scroll::Keep
            };
            if editor.closed().is_some() {
                self.release();
            }
            self.refresh(scroll, false);
        } else if self.panel.due(now).is_some_and(|t| t <= now) {
            self.refresh(Scroll::Keep, true);
        }
        self.try_close();
        if self.closing.is_some() {
            cx.waker().wake_by_ref();
        }
        self.effect.take()
    }
}

fn outstanding(
    editor: &Editor,
    waived: Option<deve_editor::EditId>,
) -> Option<deve_editor::EditId> {
    editor
        .pending()
        .filter(|p| p.changes.is_none())
        .map(|p| p.edit)
        .find(|id| Some(*id) > waived)
}

fn frame(editor: &mut Option<Editor>) -> Option<&deve_render::Document> {
    Some(editor.as_mut()?.frame().ok()?.document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_editor::{Access, Changes, Names, Revision, Start, Text};
    #[test]
    fn send_resync_before_taking_the_next_event() {
        let mut editor = Editor::open(
            Start::new(Revision(0), Text::default(), Names::default()),
            0,
        )
        .unwrap();
        let mut turn = 0;
        drain(&mut editor, 0, false, |requests, _| {
            turn += 1;
            match turn {
                1 => Some(HostEvent::Changed {
                    from: Revision(1),
                    to: Revision(2),
                    changes: Changes::identity(0),
                    answer: None,
                }),
                2 => {
                    assert!(matches!(requests.as_slice(), [Request::Resync { .. }]));
                    Some(HostEvent::Access(Access::ReadWrite))
                }
                _ => None,
            }
        });
        assert_eq!(turn, 3);
    }
}
