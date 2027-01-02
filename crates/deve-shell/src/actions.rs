//! The client owns durability. Only presentation and user intent live here.
use super::*;
use deve_client::{TreeCommand as Cmd, TreeEvent, TreeState};
use deve_model::wire::RequestId;
use msg::tree as m;
use std::collections::{BTreeMap, VecDeque};

struct Pending {
    cmd: Cmd,
    since: u64,
    durable: bool,
    parent: Option<Id>,
    abandoning: bool,
    waived: bool,
    delay: Option<String>,
}
impl Pending {
    fn writing(&self) -> bool {
        !self.waived && (!self.durable || self.abandoning)
    }

    fn warning(&self, l: Lang, side: &sidebar::Sidebar, uncertain: bool) -> String {
        let (action, name) = description(&self.cmd, l, side);
        let action = if self.abandoning {
            m::abandon(l)
        } else {
            action
        };
        if uncertain {
            m::uncertain(l, action, &name)
        } else {
            m::not_saved(l, action, &name)
        }
    }
}
pub(super) fn description(cmd: &Cmd, l: Lang, side: &sidebar::Sidebar) -> (&'static str, String) {
    match cmd {
        Cmd::Create {
            kind: NodeKind::Doc,
            name,
            ..
        } => (m::menu::create_doc(l), printable(name)),
        Cmd::Create { name, .. } => (m::menu::create_folder(l), printable(name)),
        Cmd::Rename { name, .. } => (m::menu::rename(l), printable(name)),
        Cmd::Move { node, .. } => (m::menu::move_to(l), side.title(*node)),
        Cmd::Delete { node } => (m::menu::delete(l), side.title(*node)),
        Cmd::Restore { node, .. } => (m::menu::put_back(l), side.title(*node)),
    }
}
struct Notice {
    identity: TargetId,
    restore: Option<Id>,
    id: Option<RequestId>,
    loss: Option<RequestId>,
    asking: bool,
    text: String,
    presented: bool,
}
pub(super) struct Edit {
    pub entry: Entry,
    node: Id,
    create: Option<NodeKind>,
    original: String,
}
pub(super) struct Entry {
    pub field: Control,
    clipboard: Option<FieldRequest>,
}

struct FieldRequest {
    ticket: Ticket,
    effect: Option<Effect>,
    source: String,
    selection: std::ops::Range<usize>,
    command: Command,
}
impl Entry {
    pub fn new(field: Control) -> Self {
        Self {
            field,
            clipboard: None,
        }
    }
    pub fn enabled(&self, c: Command) -> bool {
        use Command::*;
        self.field.field.marked().is_none()
            && match c {
                Cut | Copy => !self.field.field.selection().is_empty(),
                Paste | SelectAll | Move(..) | Edge(..) | Delete(..) | Enter => true,
                _ => false,
            }
    }
    pub fn command(&mut self, c: Command) {
        if !self.enabled(c) {
            return;
        }
        let field = &mut self.field.field;
        if matches!(c, Command::Cut | Command::Copy | Command::Paste) {
            let ticket = Ticket(Default::default());
            let selection = field.selection();
            let effect = if c == Command::Paste {
                Effect::Read(ticket.clone())
            } else {
                Effect::Write(ticket.clone(), field.text[selection.clone()].to_owned())
            };
            self.clipboard = Some(FieldRequest {
                ticket,
                effect: Some(effect),
                source: field.text.clone(),
                selection,
                command: c,
            });
        } else {
            field.command(c)
        }
    }
    pub fn effect(&mut self) -> Option<Effect> {
        self.clipboard.as_mut()?.effect.take()
    }
    pub fn answer(&mut self, ticket: &Ticket, event: &Event) -> bool {
        let Some(request) = self.clipboard.take_if(|r| r.ticket == *ticket) else {
            return false;
        };
        let f = &mut self.field.field;
        if f.text == request.source && f.selection() == request.selection && f.marked().is_none() {
            match event {
                Event::Taken(_, true) if request.command == Command::Cut => {
                    f.replace(request.selection, "")
                }
                Event::Pasted(_, Some(text)) if request.command == Command::Paste => {
                    self.field.input(Call::Insert(text.clone(), None), 65536);
                }
                _ => {}
            }
        }
        true
    }
}
struct Drag {
    node: Id,
    x: f32,
    y: f32,
    over: Option<Id>,
    expand: Option<u64>,
    edge: Option<u64>,
}
#[derive(Default)]
pub(super) struct Actions {
    pub edit: Option<Edit>,
    drag: Option<Drag>,
    origin: (f32, f32),
    pub auto_open: Option<RequestId>,
    pub interacted: bool,
    offer_open: Option<Id>,
    pub beep: bool,
    pub last_beep: Option<u64>,
    pending: VecDeque<(RequestId, Pending)>,
    notices: VecDeque<Notice>,
    /// Answered, not yet in the tree: the node, the command and the parent before it.
    done: BTreeMap<RequestId, (Id, Cmd, Id)>,
    ready: Vec<RequestId>,
    pub discard: Option<TargetId>,
    trash: Option<(Id, Id)>,
    expires: Option<u64>,
    destination: Option<Id>,
    pub local: Option<String>,
    offline: bool,
    loaded: bool,
    created: VecDeque<(RequestId, Id)>,
}
fn valid(s: &str) -> bool {
    (1..=255).contains(&s.len()) && !s.contains(['/', '\0']) && !matches!(s, "." | "..")
}
impl Actions {
    fn end_offer(&mut self) {
        self.trash = None;
        self.expires = None;
    }
    pub(super) fn busy(&self, node: Id) -> bool {
        self.pending
            .iter()
            .any(|(_, p)| p.cmd.target() == Some(node))
    }
    pub fn wake(&self, now: u64) -> Option<u64> {
        let abandon = self
            .pending
            .iter()
            .filter(|(_, p)| p.durable && !self.offline && !p.abandoning)
            .map(|(_, p)| p.since.saturating_add(10000))
            .filter(|t| *t > now)
            .min();
        let drag = self.drag.as_ref();
        [
            abandon,
            self.expires,
            drag.and_then(|d| d.expand),
            drag.and_then(|d| d.edge),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn notice(&mut self, id: Option<RequestId>, text: String) {
        self.notices.push_back(Notice {
            identity: TargetId::new(),
            restore: None,
            id,
            loss: None,
            asking: false,
            text,
            presented: false,
        })
    }
    fn loss(&mut self, id: RequestId, text: String) {
        self.notices.push_back(Notice {
            identity: TargetId::new(),
            restore: None,
            id: None,
            loss: Some(id),
            asking: false,
            text,
            presented: false,
        });
    }
    pub(super) fn cancel_destination(&mut self) {
        self.destination = None;
        for n in &mut self.notices {
            n.restore = None;
        }
    }
    fn dismiss(&mut self) {
        self.destination = self.notices.front().and_then(|n| n.restore);
        if let Some(id) = self.notices.pop_front().and_then(|n| n.loss)
            && let Some((_, p)) = self.pending.iter_mut().find(|(key, _)| *key == id)
        {
            p.waived = true;
        }
    }
    pub(super) fn asking(&self) -> bool {
        self.notices.front().is_some_and(|n| n.asking)
    }
    pub(super) fn confirm_quit(&mut self) {
        if self
            .notices
            .front()
            .is_some_and(|n| n.asking && n.presented)
        {
            self.dismiss();
        }
    }
    pub(super) fn writing(&self) -> bool {
        self.pending.iter().any(|(_, p)| p.writing())
    }
    fn take(&mut self, id: RequestId) -> Option<Pending> {
        let index = self.pending.iter().position(|(key, _)| *key == id)?;
        Some(self.pending.remove(index)?.1)
    }
    fn bar(
        &self,
        opening: &Opening,
        tree: Option<&deve_client::Tree>,
    ) -> Option<(String, Action, &'static str)> {
        let l = opening.lang;
        // An explicit close request queues behind a document warning.
        // Once that frame was seen, show both or neither can be accepted.
        if self.notices.front().is_some_and(|n| n.asking)
            && (!opening.confirming() || opening.warning_shown)
            && !opening.lost_on_close
        {
            return self.message(l, opening.now);
        }
        if opening.retry
            || opening.lost_on_close
            || opening.confirming()
            || !opening.input.refused.is_empty()
        {
            return None;
        }
        if self.notices.is_empty()
            && let Some(id) = self.destination
        {
            let name = tree
                .and_then(|t| t.node(id))
                .map_or_else(|| sidebar::short(id), |n| printable(&n.name));
            return Some((m::destination(l, &name), Action::Root, m::root(l)));
        }
        self.message(l, opening.now)
            .or_else(|| {
                let id = self.offer_open?;
                let name = printable(&tree?.node(id)?.name);
                Some((m::created(l, &name), Action::Created(id), m::menu::open(l)))
            })
            .or_else(|| {
                let (node, _) = self.trash?;
                let name = tree
                    .and_then(|t| t.node(node))
                    .map(|n| printable(&n.name))
                    .unwrap_or_else(|| sidebar::short(node));
                Some((m::trashed(l, &name), Action::Restore, m::menu::put_back(l)))
            })
    }
    fn message(&self, l: Lang, now: u64) -> Option<(String, Action, &'static str)> {
        if let Some(n) = self.notices.front() {
            let text = if n.asking {
                m::leave(l, &n.text)
            } else {
                n.text.clone()
            };
            return Some((text, Action::Dismiss, m::dismiss(l)));
        }
        if let Some(text) = &self.local {
            return Some((text.clone(), Action::Clear, m::dismiss(l)));
        }
        for (id, p) in &self.pending {
            if p.durable && !p.abandoning && (self.offline || now.saturating_sub(p.since) >= 10000)
            {
                return Some((m::warning(l).into(), Action::Abandon(*id), m::abandon(l)));
            }
        }
        if let Some((_, p)) = self.pending.front() {
            let state = if let Some(why) = &p.delay {
                why.as_str()
            } else if !p.durable {
                m::saving(l)
            } else if self.offline {
                m::waiting(l)
            } else {
                m::sending(l)
            };
            let name = match &p.cmd {
                Cmd::Create { name, .. } | Cmd::Rename { name, .. } => printable(name),
                c => sidebar::short(c.target().unwrap()),
            };
            return Some((m::wait_name(l, &name, state), Action::Label, ""));
        }
        None
    }
}
fn refusal(l: Lang, code: &str) -> String {
    deve_i18n::error(code, l).map_or_else(|| m::refused(l, code), str::to_owned)
}
impl Actions {
    // Tree::close retires even on error and reports only an aggregate
    // result. Keep polling the per-request disk events while we can stay.
    pub(super) fn waived(&self) -> bool {
        self.pending.iter().any(|(_, p)| p.waived)
    }
    pub(super) fn leave(
        &mut self,
        l: Lang,
        side: &sidebar::Sidebar,
        expired: bool,
    ) -> Option<Effect> {
        if !self.notices.iter().any(|n| n.loss.is_some())
            && let Some((id, p)) = self.pending.iter().find(|(_, p)| p.writing())
        {
            if !expired {
                return None;
            }
            self.loss(*id, p.warning(l, side, true));
        }
        let Some(i) = self.notices.iter().position(|n| n.loss.is_some()) else {
            return Some(Effect::Quit);
        };
        let mut notice = self.notices.remove(i).unwrap();
        notice.asking = true;
        notice.presented = false;
        self.notices.push_front(notice);
        Some(Effect::Stay)
    }
}
impl Shell {
    pub(super) fn command_news(&mut self, event: TreeEvent) {
        let l = self.language();
        let now = self.active.now;
        let a = &mut self.actions;
        match event {
            TreeEvent::Access(access) => {
                a.offline = matches!(access, deve_editor::Access::Paused(_))
            }
            TreeEvent::Given(row) => {
                a.notices.retain(|n| n.loss != Some(row.id));
                let delay = if let TreeState::Held(code) = &row.state {
                    Some(m::issue(l, code.as_str()))
                } else {
                    None
                };
                if let Some((_, p)) = a.pending.iter_mut().find(|(id, _)| *id == row.id) {
                    p.delay = delay;
                    p.durable = true
                } else {
                    a.pending.push_back((
                        row.id,
                        Pending {
                            cmd: row.command,
                            since: now,
                            durable: true,
                            parent: None,
                            abandoning: false,
                            waived: false,
                            delay,
                        },
                    ))
                }
            }
            TreeEvent::Abandoned(row) => {
                a.notices.retain(|n| n.loss != Some(row.id));
                a.take(row.id);
                a.notice(None, m::stopped(l).into());
            }
            TreeEvent::Ended(row) => {
                a.notices.retain(|n| n.loss != Some(row.id));
                let pending = a.take(row.id);
                let id = Some(row.id);
                match row.state {
                    TreeState::Done(node) => {
                        if let Cmd::Restore { .. } = row.command {
                            a.trash.take_if(|(x, _)| *x == node);
                            a.destination = None;
                        }
                        let parent = pending.and_then(|p| p.parent).unwrap_or(Id::ROOT);
                        a.done.insert(row.id, (node, row.command, parent));
                        self.reconcile(false)
                    }
                    TreeState::Refused(code) => {
                        let (verb, name) = description(&row.command, l, &self.side);
                        a.notice(
                            id,
                            format!("{verb} — {name} — {}", refusal(l, code.as_str())),
                        );
                        // A replayed refusal is information, never a latent move.
                        if pending.is_some()
                            && let Cmd::Restore { node, .. } = row.command
                        {
                            a.notices.back_mut().unwrap().restore = Some(node);
                        }
                    }
                    TreeState::Unknown => a.notice(id, m::key_changed(l).into()),
                    TreeState::NotCarriedOut => a.notice(id, m::unknown(l).into()),
                    _ => {}
                }
            }
            TreeEvent::Failed { id, code } => {
                if let Some(id) = id
                    && let Some(p) = a.take(id)
                    && p.writing()
                {
                    a.notices.retain(|n| n.loss != Some(id));
                    a.loss(id, p.warning(l, &self.side, code.as_str() != "ClientIo"));
                } else {
                    a.notice(None, m::issue(l, code.as_str()))
                }
            }
            TreeEvent::Closed(c) => {
                a.offline = true;
                a.notice(None, refusal(l, c.as_str()))
            }
            TreeEvent::Unreadable(_) => a.notice(None, msg::problem::local_io(l).into()),
            TreeEvent::Waiting { id, code } => {
                if let Some((_, p)) = a.pending.iter_mut().find(|(key, _)| *key == id) {
                    p.delay = Some(refusal(l, code.as_str()));
                }
            }
            _ => {}
        }
    }
    // A receipt can beat the stream. Never draw its arguments as facts.
    pub(super) fn reconcile(&mut self, snapshot: bool) {
        let now = self.active.now;
        let a = &mut self.actions;
        a.loaded |= snapshot;
        let Some(t) = &self.tree else { return };

        a.done.retain(|&id, (node, cmd, parent)| {
            let n = t.node(*node);
            let seen = a.loaded
                && (snapshot
                    || n.is_some_and(|n| match cmd {
                        Cmd::Create { .. } => true,
                        Cmd::Rename { name, .. } => n.name.as_ref() == name,
                        Cmd::Delete { .. } => n.parent == Id::TRASH,
                        Cmd::Move { dst, .. } | Cmd::Restore { dst, .. } => n.parent == *dst,
                    }));
            if seen {
                if matches!(
                    cmd,
                    Cmd::Create {
                        kind: NodeKind::Doc,
                        ..
                    }
                ) && n.is_none_or(|n| n.parent != Id::TRASH)
                {
                    a.created.push_back((id, *node))
                }
                // Before this the host would refuse to put it back: a command rests on
                // the tree on the screen, and there the item is not in the trash.
                if matches!(cmd, Cmd::Delete { .. }) && n.is_some_and(|n| n.parent == Id::TRASH) {
                    a.trash = Some((*node, *parent));
                    a.expires = Some(now.saturating_add(10000));
                }
                a.ready.push(id);
                self.active.panel.damage(PanelId::Sidebar);
                self.active.panel.damage(PanelId::Status);
            }
            !seen
        });
    }
    pub(super) fn open_created(&mut self) {
        if self.actions.edit.is_none()
            && self.tabs.available()
            && !self.active.leaving()
            // A snapshot can be older than the receipt. Wait for the document.
            && let Some(k) = self.actions.created.iter().position(|c| self.side.knows(c.1))
            && let Some((request, id)) = self.actions.created.remove(k)
            && self.side.live(id)
        {
            if (!self.actions.interacted || self.actions.auto_open == Some(request))
                && !self.marked_text()
            {
                self.open_tab(id, true)
            } else {
                self.side.chosen = Some(id);
                self.actions.offer_open = Some(id);
            }
        }
    }
    pub(super) fn acknowledge(&mut self, layer: PanelId) {
        if layer == PanelId::Status {
            self.link_presented();
            if self.pointing() {
                return;
            }
        }
        let Some(tree) = &mut self.tree else { return };
        let a = &mut self.actions;
        if layer == PanelId::Status {
            let widgets = &self.active.panel.widgets;
            if widgets.iter().any(|w| w.action == Action::Dismiss)
                && let Some(n) = a.notices.front_mut()
            {
                n.presented = true
            } else if !widgets.iter().any(|w| w.status) && self.active.confirming() {
                self.active.warning_shown = true;
            }
        }
        if layer
            == if self.side.visible {
                PanelId::Sidebar
            } else {
                PanelId::Status
            }
        {
            a.ready.retain(|&id| tree.shown(id).is_err())
        }
    }
    pub(super) fn drain_tree(&mut self) -> bool {
        for _ in 0..256 {
            let Some(e) = self.tree.as_mut().and_then(|t| t.try_next()) else {
                return true;
            };
            self.news(e)
        }
        self.actions.local = Some(msg::problem::busy(self.language()).into());
        false
    }
    fn send_tree(&mut self, cmd: Cmd) -> bool {
        let l = self.language();
        if !self.drain_tree() {
            return false;
        }
        let Some(t) = &mut self.tree else {
            return false;
        };
        if let Cmd::Move { node, dst } = cmd
            && (!self.side.allows(node, dst) || !self.side.live(dst))
        {
            self.actions.local = Some(msg::problem::cycle(l).into());
            return false;
        }
        if let Cmd::Create { parent, .. } = cmd
            && !self.side.live(parent)
        {
            self.actions.local = Some(msg::problem::item_missing(l).into());
            return false;
        }
        let mut parent = None;
        if let Some(node) = cmd.target() {
            if self.actions.busy(node) {
                return false;
            }
            parent = t.node(node).map(|n| n.parent);
            if !matches!(cmd, Cmd::Restore { .. }) && !self.side.live(node) {
                self.actions.local = Some(msg::problem::item_missing(l).into());
                return false;
            }
        }
        self.actions.cancel_destination();
        match t.submit(cmd.clone()) {
            Ok(id) => {
                self.actions.local = None;
                self.actions.end_offer();
                self.actions.offer_open = None;
                if matches!(
                    cmd,
                    Cmd::Create {
                        kind: NodeKind::Doc,
                        ..
                    }
                ) {
                    self.actions.auto_open = Some(id);
                }
                self.actions.pending.push_back((
                    id,
                    Pending {
                        cmd,
                        since: self.active.now,
                        parent,
                        durable: false,
                        abandoning: false,
                        waived: false,
                        delay: None,
                    },
                ));
                true
            }
            Err(c) => {
                self.actions.local = Some(refusal(l, c.as_str()));
                false
            }
        }
    }
    pub(super) fn begin_name(&mut self, kind: Option<NodeKind>) {
        self.actions.end_offer();
        self.actions.cancel_destination();
        let chosen = self.side.chosen.unwrap_or(Id::ROOT);
        let Some(t) = &self.tree else { return };
        let n = t.node(chosen);
        let (node, original) = if kind.is_some() {
            let parent = n.map_or(Id::ROOT, |n| {
                if n.kind == NodeKind::Dir {
                    n.id
                } else {
                    n.parent
                }
            });
            if self
                .actions
                .pending
                .iter()
                .any(|(_, p)| matches!(p.cmd,Cmd::Create{parent:x,..} if x==parent))
            {
                return;
            }
            self.side.expand(parent);
            (parent, String::new())
        } else {
            let Some(n) = n else { return };
            if self.actions.busy(n.id) {
                return;
            }
            (chosen, n.name.to_string())
        };
        self.focus_control(Some(Action::Field));
        let mut field = Control::new(&original);
        field.field.anchor = 0;
        let original = field.text().to_owned();
        self.actions.edit = Some(Edit {
            entry: Entry::new(field),
            node,
            create: kind,
            original,
        });
    }
    pub(super) fn leave_name(&mut self, x: f32, y: f32) -> bool {
        self.actions.edit.is_none() || (!self.active.panel.inside(x, y) && self.finish_name(false))
    }
    pub(super) fn finish_name(&mut self, cancel: bool) -> bool {
        let Some(edit) = &self.actions.edit else {
            return true;
        };
        let name = edit.entry.field.text().to_owned();
        if !cancel && !self.side.live(edit.node) {
            self.actions.local = Some(msg::problem::item_missing(self.language()).into());
            return false;
        }
        if !cancel && (edit.create.is_some() || edit.original != name) {
            if !valid(&name) {
                self.actions.local = Some(msg::problem::name(self.language()).into());
                return false;
            }
            let cmd = match edit.create {
                Some(kind) => Cmd::Create {
                    parent: edit.node,
                    kind,
                    name,
                },
                None => Cmd::Rename {
                    node: edit.node,
                    name,
                },
            };
            if !self.send_tree(cmd) {
                return false;
            }
        }
        let edit = self.actions.edit.take().unwrap();
        if edit.entry.field.pending {
            self.actions.discard = Some(edit.entry.field.id())
        }
        self.actions.local = None;
        self.focus_control(self.side.chosen.map(Action::Row));
        true
    }
    pub(super) fn name_input(&mut self, call: Call) -> Answer {
        let Some(edit) = self.actions.edit.as_mut() else {
            return Answer::None;
        };
        if let Some(a) = self.active.panel.geometry(&edit.entry.field.field, &call) {
            return a;
        }
        let result = edit.entry.field.input(call, 65536);
        if result == Answer::Done {
            self.sync_ui()
        }
        result
    }
    pub(super) fn action(&mut self, action: Action) {
        match action {
            Action::New(kind) => self.begin_name(Some(kind)),
            Action::Dismiss => {
                if let Some(n) = self.actions.notices.front()
                    && n.presented
                    && n.id
                        .is_none_or(|id| self.tree.as_mut().is_some_and(|t| t.shown(id).is_ok()))
                {
                    self.actions.dismiss();
                    self.active.panel.damage(PanelId::Status)
                }
            }
            Action::Created(id) => {
                self.actions.offer_open = None;
                if self.side.live(id) {
                    self.open_tab(id, true)
                }
            }
            Action::EndOffer => {
                self.actions.end_offer();
                self.actions.offer_open = None;
                self.actions.cancel_destination();
            }
            Action::Clear => self.actions.local = None,
            Action::Abandon(id) => {
                if let Some(tree) = &mut self.tree
                    && tree.abandon(id).is_ok()
                    && let Some((_, p)) = self.actions.pending.iter_mut().find(|(x, _)| *x == id)
                {
                    p.abandoning = true;
                    p.waived = false;
                }
            }
            Action::Restore => {
                if let Some((node, dst)) = self.actions.trash {
                    self.send_tree(Cmd::Restore { node, dst });
                }
            }
            Action::Root => self.restore_at(Id::ROOT),
            _ => {}
        }
    }
    pub(super) fn restore_at(&mut self, dst: Id) {
        if let Some(node) = self.actions.destination
            && self.send_tree(Cmd::Restore { node, dst })
        {
            self.actions.destination = None
        }
    }
    pub(super) fn restoring(&self) -> bool {
        self.actions.destination.is_some()
            && self
                .active
                .panel
                .widgets
                .iter()
                .any(|w| w.action == Action::Root)
    }
    pub(super) fn tree_input(&mut self, event: &Event) -> bool {
        if matches!(
            event,
            Event::Mode(_)
                | Event::Command(_)
                | Event::Key(KeyPress::Cycle(_) | KeyPress::Sidebar | KeyPress::Close)
        ) {
            self.actions.cancel_destination();
        }
        match event {
            Event::Front(false) => {
                self.held = None;
                self.actions.drag = None;
                return false;
            }
            Event::Key(KeyPress::Escape) => {
                self.held = None;
                self.actions.drag = None;
                self.actions.local = None;
                self.actions.cancel_destination();
                self.finish_name(true);
                return false;
            }
            Event::Press(x, y, ..) | Event::CommandPress(x, y) => self.actions.origin = (*x, *y),
            Event::Drag(x, y) if let Some(Action::Row(node)) = self.held => {
                let (a, b) = self.actions.origin;
                if self.actions.drag.is_some() || (x - a).hypot(y - b) >= 4. {
                    self.drag_tree(node, *x, *y);
                }
                return true;
            }
            Event::Release if let Some(d) = self.actions.drag.take() => {
                self.held = None;
                if let Some(dst) = d.over
                    && self.side.allows(d.node, dst)
                {
                    self.send_tree(Cmd::Move { node: d.node, dst });
                }
                return true;
            }
            Event::Key(KeyPress::Delete) if self.actions.edit.is_none() => {
                if let Some(Action::Row(node)) = self.focus {
                    self.send_tree(Cmd::Delete { node });
                }
                return true;
            }
            Event::Key(KeyPress::Enter)
                if self.actions.edit.is_none() && matches!(self.focus, Some(Action::Row(_))) =>
            {
                self.begin_name(None);
                return true;
            }
            _ => {}
        }
        let Some(edit) = &mut self.actions.edit else {
            return false;
        };
        match event {
            Event::Key(KeyPress::Enter) | Event::Command(Command::Enter) => {
                self.finish_name(false);
            }
            Event::Press(x, y, ..) | Event::CommandPress(x, y) => {
                return !self.leave_name(*x, *y);
            }
            Event::Insert(s) => {
                self.name_input(Call::Insert(s.clone(), None));
            }
            Event::Command(c) => edit.entry.command(*c),
            Event::Resize(..) | Event::Wake | Event::Front(_) => return false,
            _ => {}
        }
        true
    }
    /// Identify the outstanding work when logout arrives during another close.
    pub fn logout_refused(&mut self) {
        let lang = self.language();
        let name = if let Some((_, p)) = self.actions.pending.iter().find(|(_, p)| p.writing()) {
            let (verb, name) = description(&p.cmd, lang, &self.side);
            format!("{verb} · {name}")
        } else {
            let id = self
                .tabs
                .background
                .iter()
                .find(|(_, o)| o.waiting())
                .map_or(self.doc, |(id, _)| *id);
            if id == Id::ROOT {
                msg::desktop::waiting(lang).into()
            } else {
                self.side.title(id)
            }
        };
        self.actions.local = Some(msg::desktop::logout(lang, &name));
        self.sync_ui();
    }
    pub(super) fn tree_widgets(&mut self, list: &mut Vec<Widget>) {
        if self.actions.expires.is_some_and(|t| t <= self.active.now) {
            self.actions.end_offer()
        }
        let l = self.language();
        let a = &self.actions;
        let panel = &mut self.active.panel;
        if self.side.visible {
            for (i, (kind, title)) in [
                (NodeKind::Doc, m::menu::create_doc(l)),
                (NodeKind::Dir, m::menu::create_folder(l)),
            ]
            .into_iter()
            .enumerate()
            {
                list.push(Widget::new(
                    Action::New(kind),
                    Role::Button,
                    title,
                    [174. + 40. * i as f32, 44., 36., 30.],
                ))
            }
            for w in list.iter_mut() {
                if let Action::Row(id) = w.action {
                    if a.busy(id)
                        || a.pending
                            .iter()
                            .any(|(_, p)| matches!(p.cmd,Cmd::Create{parent,..} if parent==id))
                    {
                        w.name = format!("… {}", w.name)
                    }
                    if let Some(d) = &a.drag {
                        w.selected = d.over == Some(id)
                    }
                }
            }
            // An unconfirmed create has no node ID. Give it a label in
            // the tree, never a hit target or a guessed document.
            for (_, p) in &a.pending {
                let Cmd::Create { parent, name, .. } = &p.cmd else {
                    continue;
                };
                let (y, indent) = if *parent == Id::ROOT {
                    (82., 24.)
                } else if let Some(w) = list
                    .iter()
                    .find(|w| w.action == Action::Row(*parent) && w.expanded == Some(true))
                {
                    (w.rect.y + 26., (w.indent + 30.).min(150.))
                } else {
                    continue;
                };
                if y + 26. > panel.height() - 30. {
                    continue;
                }
                for w in list.iter_mut().filter(|w| w.rect.y >= y) {
                    w.rect.y += 26.;
                }
                list.retain(|w| w.rect.y + w.rect.height <= panel.height() - 30.);
                let mut w = Widget::new(
                    Action::Label,
                    Role::Label,
                    format!("… {}", printable(name)),
                    [8., y, 248., 26.],
                );
                w.indent = indent;
                list.push(w);
            }
            if let Some(edit) = &a.edit {
                let mut y = 82.;
                if let Some(w) = list.iter().find(|w| w.action == Action::Row(edit.node)) {
                    y = w.rect.y + if edit.create.is_some() { 26. } else { 0. }
                }
                y = y.min(panel.height() - 30. - 32.);
                if edit.create.is_some() {
                    for w in list.iter_mut().filter(|w| w.rect.y >= y) {
                        w.rect.y += 26.;
                    }
                }
                list.retain(|w| w.rect.y + w.rect.height <= panel.height() - 30. && w.rect.y != y);
                let w = Widget::new(
                    Action::Field,
                    Role::TextInput,
                    m::field(l),
                    [10., y, 244., 26.],
                );
                panel.place_line(Some(&edit.entry.field.field), Some(w.rect), true);
                list.push(w);
            }
        }
        if let Some(url) = self.links.hint() {
            let mut hint = Widget::new(
                Action::Label,
                Role::Label,
                url,
                [0., panel.height() - 30., panel.width(), 30.],
            );
            hint.status = true;
            list.push(hint);
            return;
        }
        let message = a.bar(&self.active, self.tree.as_ref()).or_else(|| {
            (!self.side.visible
                && !a.ready.is_empty()
                && !self.active.confirming()
                && !self.active.retry
                && !self.active.lost_on_close
                && self.active.input.refused.is_empty())
            .then(|| (m::done(l).to_owned(), Action::Label, ""))
        });
        let message = if self.page.terminal || self.page.inventory {
            self.connection_message().or(message)
        } else {
            message.or_else(|| self.connection_message())
        };
        let message = message.or_else(|| self.kept_message());
        let subject = message.as_ref().and_then(|(text, action, _)| match action {
            Action::Restore => a.trash.map(|(node, dst)| Subject::Restore(node, dst)),
            Action::Root => a.destination.map(Subject::Destination),
            Action::Created(id) => Some(Subject::Created(*id)),
            Action::Dismiss => a
                .notices
                .front()
                .map(|n| Subject::Notice(n.identity, n.asking, n.restore)),
            Action::Clear => Some(Subject::Message(text.clone())),
            _ => None,
        });
        let start = list.len();
        status_widgets(list, &self.active.panel, self.side.visible, message);
        if let Some(subject) = subject {
            for w in &mut list[start..] {
                if w.action != Action::Label {
                    w.identify(subject.clone());
                }
            }
        }
    }
    fn drag_tree(&mut self, node: Id, x: f32, y: f32) {
        if self.actions.busy(node) {
            self.held = None;
            return;
        }
        let now = self.active.now;
        let old = self.actions.drag.take();
        let panel = &self.active.panel;
        let row = panel.widgets.iter().find(|w| w.hit(x, y));
        let target = if (0.0..264.).contains(&x) && y >= 82. && y < panel.height() - 30. {
            match row.map(|w| w.action) {
                Some(Action::Row(id)) if self.side.folder(id) => Some(id),
                None if y
                    >= panel
                        .widgets
                        .iter()
                        .filter(|w| w.role == Role::TreeItem)
                        .map(|w| w.rect.y + w.rect.height)
                        .fold(82., f32::max) =>
                {
                    Some(Id::ROOT)
                }
                _ => None,
            }
        } else {
            None
        };
        let over = target.filter(|&id| self.side.allows(node, id));
        self.actions.local = (target != over).then(|| msg::problem::cycle(self.language()).into());
        let expand = over.filter(|&id| self.side.collapsed(id)).map(|_| {
            old.as_ref()
                .filter(|d| d.over == over)
                .and_then(|d| d.expand)
                .unwrap_or(now.saturating_add(600))
        });
        let edge = ((0.0..264.).contains(&x) && (y < 104. || y > panel.height() - 26.))
            .then(|| now.saturating_add(40));
        self.actions.drag = Some(Drag {
            node,
            x,
            y,
            over,
            expand,
            edge,
        });
    }
    pub(super) fn drag_tick(&mut self, now: u64) {
        let Some(d) = &self.actions.drag else { return };
        let mut changed = false;
        if d.expand.is_some_and(|t| t <= now)
            && let Some(id) = d.over
        {
            self.side.expand(id);
            changed = true
        }
        if d.edge.is_some_and(|t| t <= now) {
            self.side.scroll(if d.y < 104. { -26. } else { 26. }, 1);
            changed = true
        }
        if changed {
            let (node, x, y) = (d.node, d.x, d.y);
            self.sync_ui();
            self.drag_tree(node, x, y)
        }
    }
}
#[test]
fn invalid_names() {
    for name in ["", "/", "a/b", "a\0", ".", "..", &"a".repeat(256)] {
        assert!(!valid(name))
    }
    for name in [" ", "...", "汉字", &"a".repeat(255)] {
        assert!(valid(name))
    }
}

fn status_widgets(
    list: &mut Vec<Widget>,
    panel: &Panel,
    visible: bool,
    message: Option<(String, Action, &str)>,
) {
    if let Some((text, action, title)) = message {
        let x = if visible && panel.width() >= 900. {
            264.
        } else {
            0.
        };
        let y = panel.height() - 30.;
        let suffix = m::leave(panel.lang, "");
        let asking = action == Action::Dismiss && text.ends_with(&suffix);
        let button = if title.is_empty() {
            0.
        } else if asking {
            80.
        } else {
            132.
        };
        let extra = matches!(action, Action::Restore | Action::Root | Action::Created(_));
        let button = if extra { 108. } else { button };
        let end = panel.width() - if extra { 30. } else { 0. };
        if extra {
            let mut w = Widget::new(
                Action::EndOffer,
                Role::Button,
                m::dismiss(panel.lang),
                [end, y, 30., 30.],
            );
            w.status = true;
            list.push(w);
        }
        let space = end - x - button;
        let state = panel.status_width(if asking { 128. } else { space });
        let mut w = Widget::new(
            Action::Label,
            Role::Label,
            panel.status.as_str(),
            [x, y, state, 30.],
        );
        w.status = true;
        let mut label = Widget::new(
            Action::Label,
            Role::Label,
            text,
            [x + state, y, space - state, 30.],
        );
        if asking {
            label.hint = suffix;
        }
        label.status = true;
        list.push(label);
        list.push(w);
        if button > 0. {
            let mut w = Widget::new(action, Role::Button, title, [end - button, y, button, 30.]);
            w.status = true;
            list.push(w)
        }
    }
}

#[cfg(test)]
mod checks;
#[cfg(test)]
mod pictures;
