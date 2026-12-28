use super::*;
use place::Place;
use std::collections::BTreeMap;

#[cfg(test)]
mod checks;
const LIVE: usize = 3;
#[derive(Default)]
pub(super) struct Tabs {
    pub(super) order: Vec<Id>,
    // Least recently used first. Never more than two inactive openings.
    pub background: Vec<(Id, Opening)>,
    pub(super) asleep: BTreeMap<Id, Place>,
    pending: Option<Id>,
    replacing: bool,
    pub(super) quitting: Option<u64>,
    pub group: bool,
    pub restoring: bool,
    pub(super) preserve: Option<Workspace>,
    pub ready: bool,
    first: usize,
    discard: Option<TargetId>,
    pub command_click: bool,
}
impl Tabs {
    pub fn new(doc: Id) -> Self {
        let mut t = Self::default();
        if doc != Id::ROOT {
            t.order.push(doc)
        }
        t
    }
    pub fn waiting_for(&self, id: Id) -> bool {
        self.pending == Some(id)
    }
    pub fn available(&self) -> bool {
        self.quitting.is_none() && self.pending.is_none()
    }
    pub fn wake(&self) -> Option<u64> {
        self.background
            .iter()
            .filter_map(|(_, o)| o.next_wake())
            .min()
    }
    pub fn discard(&mut self) -> Option<TargetId> {
        self.discard.take()
    }
}
impl Opening {
    fn pinned(&self) -> bool {
        self.leaving()
            || self.retry
            || self.failed
            || self.lost_on_close
            || self.confirming()
            || self.composing()
            || !self.input.refused.is_empty()
            || self.clipboard.is_some()
            || self.editor.as_ref().is_none_or(|e| {
                e.pending().next().is_some()
                    || !e.earlier().is_empty()
                    || !e.drafts().is_empty()
                    || e.waits_for_snapshot()
            })
    }
    pub(super) fn leaving(&self) -> bool {
        self.closing.is_some()
            || self.leave_by.is_some()
            || matches!(self.effect, Some(Effect::Quit | Effect::Stay))
    }
}
impl Shell {
    /// Number of document and tree handles owned by this window.
    #[cfg(feature = "testkit")]
    pub fn subscriptions(&self) -> usize {
        usize::from(self.tree.is_some())
            + self.tabs.background.len()
            + usize::from(self.doc != Id::ROOT)
    }
}
impl Tabs {
    pub fn widgets(
        &mut self,
        list: &mut Vec<Widget>,
        side: &sidebar::Sidebar,
        panel: &Panel,
        doc: Id,
    ) {
        let l = panel.lang;
        let t = self;
        let start = if side.visible { 264. } else { 116. };
        let available = panel.width() - start;
        let width = (available / t.order.len().max(1) as f32).clamp(80., 188.);
        let count = ((available + 0.001) / width) as usize;
        t.first = t.first.min(t.order.len().saturating_sub(count));
        if t.pending.is_none() || t.replacing {
            for (i, &id) in t.order.iter().skip(t.first).take(count).enumerate() {
                let x = start + i as f32 * width;
                let active = id == doc;
                let title = side.title(id);
                let mut w = Widget::new(
                    Action::Tab(id),
                    Role::Tab,
                    title,
                    [x, 4., width - if active { 26. } else { 2. }, 30.],
                );
                w.selected = active;
                list.push(w);
                if active {
                    list.push(Widget::new(
                        Action::Close(id),
                        Role::Button,
                        msg::tab::close(l),
                        [x + width - 26., 4., 24., 30.],
                    ))
                }
            }
        }
        if t.pending.is_some() && !t.replacing {
            list.push(Widget::new(
                Action::Cancel,
                Role::Button,
                msg::tab::cancel(l),
                [start, 4., 158., 30.],
            ));
            list.push(Widget::new(
                Action::Label,
                Role::Label,
                msg::tab::waiting(l),
                [start + 158., 4., available - 158., 30.],
            ));
        }
    }
}
impl Shell {
    pub(super) fn scroll_tabs(&mut self, back: bool) {
        self.tabs.first = if back {
            self.tabs.first.saturating_sub(1)
        } else {
            self.tabs.first + 1
        }
    }
    pub(super) fn cycle(&mut self, back: bool) {
        let order = &self.tabs.order;
        if let Some(i) = order.iter().position(|&id| id == self.doc) {
            self.open_tab(
                order[(i + if back { order.len() - 1 } else { 1 }) % order.len()],
                true,
            )
        }
    }
    pub(super) fn cancel(&mut self) {
        if !self.tabs.replacing {
            self.tabs.pending = None
        }
    }
    pub(super) fn close_tab(&mut self, id: Id) {
        if self.tabs.quitting.is_some() {
            return;
        }
        if self
            .tabs
            .background
            .iter()
            .any(|(x, o)| *x == id && o.leaving())
        {
            return;
        }
        if self.tabs.asleep.remove(&id).is_some() {
            self.tabs.order.retain(|&x| x != id);
            if self.tabs.pending == Some(id) {
                self.cancel()
            }
        } else if id == self.doc {
            if id != Id::ROOT && !self.active.leaving() {
                self.active.handle(self.active.now, Event::Close)
            }
        } else if let Some((_, o)) = self.tabs.background.iter_mut().find(|(x, _)| *x == id)
            && !o.leaving()
        {
            o.handle(self.active.now, Event::Close)
        }
    }
    pub(super) fn open_tab(&mut self, id: Id, new: bool) {
        if self.tabs.quitting.is_some() || self.active.leaving() || self.tabs.replacing {
            return;
        }
        if !self.finish_name(false) {
            return;
        }
        if self.active.panel.width() < 900. {
            self.side.visible = false;
            self.active.panel.sidebar = false
        }
        self.focus_control(None);
        self.cancel();
        if self.doc == id {
            return;
        }
        self.active.end_input();
        self.active.release();
        self.active.refresh(Scroll::Keep, false);
        self.tabs.pending = Some(id);
        if !new && self.doc != Id::ROOT && !self.tabs.order.contains(&id) {
            self.tabs.replacing = true;
            self.close_tab(self.doc);
        } else {
            self.try_open()
        }
    }
    fn try_open(&mut self) {
        let Some(id) = self.tabs.pending else { return };
        if self.tabs.quitting.is_some() || self.tabs.replacing || self.active.leaving() {
            return;
        }
        let now = self.active.now;
        let next = if let Some(i) = self.tabs.background.iter().position(|(x, _)| *x == id) {
            if self.tabs.background[i].1.leaving() {
                return;
            }
            self.tabs.background.remove(i).1
        } else {
            if self.sub_count() >= LIVE {
                if !self.tabs.background.iter().any(|(_, o)| o.leaving())
                    && let Some((old, o)) =
                        self.tabs.background.iter_mut().find(|(_, o)| !o.pinned())
                {
                    self.tabs.asleep.insert(*old, Place::save(o));
                    o.handle(now, Event::Close);
                }
                return;
            }
            let address = Address {
                doc: id,
                branch: self.branch,
            };
            let doc = match self
                .client
                .as_ref()
                .expect("repository")
                .open(address, true)
            {
                Ok(d) => d,
                Err(err) => {
                    self.tabs.pending = None;
                    if !self.tabs.asleep.contains_key(&id) {
                        self.tabs.order.retain(|&x| x != id);
                    }
                    self.active
                        .panel
                        .say(status::failed(self.active.lang, &err));
                    return;
                }
            };
            let mut o = Opening::new(
                Some(doc),
                self.active.panel.resources.clone(),
                self.language(),
            );
            if let Some(place) = self.tabs.asleep.remove(&id) {
                o.panel.mode = place.mode;
                o.restore = Some(place)
            } else if !self.tabs.order.contains(&id) {
                self.tabs.order.push(id)
            }
            o
        };
        self.tabs.pending = None;
        self.switch(id, next);
    }
    fn sub_count(&self) -> usize {
        self.tabs.background.len() + usize::from(self.doc != Id::ROOT)
    }
    fn switch(&mut self, id: Id, mut next: Opening) {
        let now = self.active.now;
        let front = self.active.front;
        let (w, h, s) = self.active.panel.dimensions();
        next.panel.drawer = self.kept.open;
        self.active.end_input();
        self.tabs.discard = self.active.take_discard().or(self.tabs.discard);
        self.active.handle(now, Event::Front(false));
        next.panel.recolor(self.active.panel.theme);
        next.panel.sidebar = self.side.visible;
        next.panel.pinned = self.outline.pinned;
        next.panel.outside = false;
        next.handle(now, Event::Resize(w, h, s));
        next.handle(now, Event::Front(front));
        next.panel.invalidate();
        let old = std::mem::replace(&mut self.active, next);
        if self.doc != Id::ROOT {
            self.tabs.background.push((self.doc, old))
        }
        self.doc = id;
        if id != Id::ROOT {
            self.recent.retain(|i| *i != id);
            self.recent.insert(0, id);
            self.recent.truncate(50);
        }
        self.check_trash();
        self.focus = None;
        self.renew_picker();
        if let Some(i) = self.tabs.order.iter().position(|&x| x == id) {
            let count = ((w - if self.side.visible { 264. } else { 116. }) / 80.) as usize;
            self.tabs.first = self.tabs.first.clamp((i + 1).saturating_sub(count), i);
        }
    }
    fn openings(&mut self) -> impl Iterator<Item = &mut Opening> {
        std::iter::once(&mut self.active).chain(self.tabs.background.iter_mut().map(|(_, o)| o))
    }
    pub(super) fn quit(&mut self, now: u64) {
        if self.tabs.quitting.is_some() {
            return;
        }
        self.tabs.preserve = Some(self.workspace());
        self.actions.confirm_quit();
        self.tabs.quitting = Some(now.saturating_add(1000));
        self.tabs.pending = None;
        self.tabs.replacing = false;
        // Several waits can expire together. Only the front opening got
        // a frame. Ask about the next one before retiring any of them.
        if let Some(o) = self.openings().find(|o| o.confirming() && !o.warning_shown) {
            o.effect = Some(Effect::Stay);
            return;
        }
        for o in self.openings() {
            if !o.leaving() {
                o.hold_close = true;
                o.handle(now, Event::Close)
            }
        }
    }
    pub(super) fn poll_tabs(&mut self, now: u64, cx: &mut Context<'_>) -> Option<Effect> {
        let mut effect = None;
        self.tabs.ready = false;
        let mut refused = None;
        let mut closed = false;
        {
            match self.active.poll(now, cx) {
                Some(Effect::Quit) => closed = true,
                Some(Effect::Stay) => refused = Some(self.doc),
                other => effect = other,
            }
        }
        for i in (0..self.tabs.background.len()).rev() {
            let (id, o) = &mut self.tabs.background[i];
            match o.poll(now, cx) {
                Some(Effect::Stay) => {
                    self.tabs.asleep.remove(id);
                    refused.get_or_insert(*id);
                }
                Some(Effect::Quit) => {
                    if !self.tabs.asleep.contains_key(id) {
                        self.tabs.order.retain(|x| x != id)
                    }
                    self.offline.dirty = true;
                    self.tabs.background.remove(i);
                }
                Some(other) => effect = Some(other),
                None => {}
            }
        }
        if closed {
            self.offline.dirty = true;
            if self.tabs.replacing
                && let Some(new) = self.tabs.pending
                && let Some(old) = self.tabs.order.iter_mut().find(|x| **x == self.doc)
            {
                *old = new
            }
            self.tabs.order.retain(|&x| x != self.doc);
            self.tabs.replacing = false;
            self.doc = Id::ROOT;
            let empty = Opening::new(None, self.active.panel.resources.clone(), self.language());
            self.switch(Id::ROOT, empty);
        }
        // The same second pays for both waits. Keep every opening live until
        // neither a history command nor a tree write needs a decision.
        if let Some(deadline) = self.tabs.quitting
            && refused.is_none()
            && !self.openings().any(|o| o.waiting())
        {
            match self
                .actions
                .leave(self.language(), &self.side, now >= deadline)
            {
                Some(Effect::Stay) => {
                    refused = Some(self.doc);
                    self.active.panel.damage(PanelId::Status);
                }
                Some(Effect::Quit) if self.tabs.group => self.tabs.ready = true,
                Some(Effect::Quit) => {
                    for o in self.openings().filter(|o| o.hold_close) {
                        o.hold_close = false;
                        o.try_close();
                        cx.waker().wake_by_ref();
                    }
                    if self.sub_count() == 0 {
                        return Some(Effect::Quit);
                    }
                }
                _ => {}
            }
        }
        if let Some(id) = refused {
            for o in self.openings().filter(|o| o.hold_close) {
                o.hold_close = false;
                o.leave_by = None;
                o.say();
            }
            self.tabs.quitting = None;
            self.tabs.replacing = false;
            self.tabs.pending = None;
            if id != self.doc
                && let Some(i) = self.tabs.background.iter().position(|(x, _)| *x == id)
            {
                let (_, o) = self.tabs.background.remove(i);
                self.switch(id, o)
            }
            // A sibling document can have completed its final disk write
            // while this one failed. Restore its tab as a sleeping tab.
            if let Some(w) = self.tabs.preserve.take() {
                for (i, t) in w.tabs.iter().enumerate() {
                    let id = Id(t.id);
                    if !self.tabs.order.contains(&id) {
                        self.tabs.order.insert(i.min(self.tabs.order.len()), id);
                        self.tabs.asleep.insert(id, t.place());
                    }
                }
            }
            self.focus_control(None);
            effect = Some(Effect::Stay);
        }
        if self.tabs.quitting.is_none() {
            if self.doc == Id::ROOT && self.tabs.pending.is_none() {
                self.tabs.pending = self
                    .tabs
                    .background
                    .last()
                    .map(|x| x.0)
                    .or_else(|| self.tabs.order.last().copied())
            }
            let before = self.doc;
            let leaving = self.tabs.background.iter().any(|(_, o)| o.leaving());
            self.try_open();
            if before != self.doc
                || (!leaving && self.tabs.background.iter().any(|(_, o)| o.leaving()))
            {
                cx.waker().wake_by_ref();
            }
        }
        effect
    }
}
