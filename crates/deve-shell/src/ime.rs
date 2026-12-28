//! Composition is local until the single call to Editor::insert.
use super::*;
use deve_editor::{Changes, Kept, Selection, Swap};
use field::{Field, selector};

#[cfg(any(test, feature = "testkit"))]
type Observer = Box<dyn Fn(&Request)>;
pub(super) struct Input {
    #[cfg(any(test, feature = "testkit"))]
    pub observer: Option<Observer>,
    #[cfg(feature = "probe")]
    pub control: Option<Control>,
    #[cfg(feature = "probe")]
    pub focus_field: bool,
    #[cfg(feature = "probe")]
    pub blocked_field: bool,
    pub id: TargetId,
    pub limit: usize,
    pub composing: Option<Field>,
    exact: Option<String>,
    pub blocked: bool,
    pub discard: Option<TargetId>,
    pub refused: std::collections::VecDeque<String>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            #[cfg(any(test, feature = "testkit"))]
            observer: None,
            #[cfg(feature = "probe")]
            control: None,
            #[cfg(feature = "probe")]
            focus_field: false,
            #[cfg(feature = "probe")]
            blocked_field: false,
            id: TargetId::new(),
            limit: 0,
            composing: None,
            exact: None,
            blocked: false,
            discard: None,
            refused: Default::default(),
        }
    }
}

impl Input {
    pub fn include(&self, backup: &mut Vec<Kept>) {
        backup.extend(self.refused.iter().map(|s| Kept {
            edit: None,
            perhaps: false,
            words: vec![Swap {
                gone: String::new(),
                come: s.clone(),
            }],
        }));
    }
    fn forget(&mut self) {
        self.blocked = true;
        self.discard = Some(self.id);
    }
}

impl Opening {
    /// Inspect the final request immediately before it crosses into the client.
    #[cfg(any(test, feature = "testkit"))]
    pub fn observe_handoff(&mut self, f: impl Fn(&Request) + 'static) {
        self.input.observer = Some(Box::new(f));
    }
    pub(super) fn composing(&self) -> bool {
        #[cfg(feature = "probe")]
        if self
            .input
            .control
            .as_ref()
            .is_some_and(|c| c.field.marked().is_some())
        {
            return true;
        }
        self.input
            .composing
            .as_ref()
            .is_some_and(|f| f.marked().is_some())
    }
    /// Identity for this document opening.
    pub fn target(&self) -> TargetId {
        #[cfg(feature = "probe")]
        if self.input.focus_field {
            return self.input.control.as_ref().unwrap().id();
        }
        self.input.id
    }
    /// Take the outstanding instruction to forget preedit.
    pub fn take_discard(&mut self) -> Option<TargetId> {
        self.input.discard.take()
    }
    /// Texts outside the document, oldest first.
    pub fn refused(&self) -> impl ExactSizeIterator<Item = &str> {
        self.input.refused.iter().map(String::as_str)
    }
    pub(super) fn save_list(&mut self) {
        self.inventory_changed = true;
        if let (Some(e), Some(d)) = (&mut self.editor, &mut self.document) {
            // Advancing the clock in end_step may already have queued
            // a snapshot from before insert. Never publish that one later.
            let mut requests = e.requests();
            requests.retain(|r| !matches!(r, Request::Backup(_)));
            requests.insert(0, Request::Backup(e.backup()));
            send(d, requests, &self.input, &mut self.failed);
        }
    }
    pub(super) fn put(&mut self) -> Result<Scroll, deve_editor::VisualError> {
        let e = self.editor.as_mut().unwrap();
        e.end_step(self.now);
        e.insert(self.now, self.input.refused.front().unwrap())?;
        self.retire_front_input();
        self.input.refused.pop_front();
        self.save_list();
        let e = self.editor.as_mut().unwrap();
        e.end_step(self.now);
        commands::bring(e)
    }
    pub(super) fn discard(&mut self) {
        self.retire_front_input();
        self.input.refused.pop_front();
        self.save_list();
    }

    fn commit(&mut self, word: String, valid: bool) -> Option<Changes> {
        if word.is_empty() {
            return None;
        }
        if valid
            && self.gate().is_ok()
            && let Some(e) = &mut self.editor
            && let Ok(change) = e.insert(self.now, &word)
        {
            self.notice = None;
            self.flush();
            return Some(change);
        }
        self.input.refused.push_back(word);
        self.save_list();
        self.flush();
        None
    }
    fn finish_mark(&mut self, f: Field) -> Option<Changes> {
        let exact = self.input.exact.take().unwrap_or(f.text);
        self.commit(exact, true)
    }
    pub(super) fn end_input(&mut self) -> Option<Changes> {
        let f = self.input.composing.take()?;
        self.input.forget();
        self.finish_mark(f)
    }
    pub(super) fn click_away(&mut self, x: f32, y: f32) {
        if self.panel.inside(x, y) {
            return;
        }
        let hit = frame(&mut self.editor)
            .and_then(|d| self.panel.hit(d, x, y))
            .and_then(|(b, right)| {
                let t = self.editor.as_ref()?.view();
                Some((
                    Selection::caret(t.floor_grapheme(t.pos_of(deve_editor::Byte(b)).ok()?)),
                    right,
                ))
            });
        let change = self.end_input();
        if let Some((mut place, right)) = hit
            && let Some(e) = &mut self.editor
        {
            if let Some(step) = change {
                place = place.carried(&step, e.view());
            }
            self.panel.in_right = right;
            e.select(self.now, place);
            self.flush();
        }
    }
    /// Route an input method call to its original target.
    pub fn input(&mut self, now: u64, id: TargetId, call: Call) -> Answer {
        #[cfg(feature = "probe")]
        if self.input.control.as_ref().is_some_and(|c| c.id() == id) {
            return self.field_call(now, call);
        }
        if id != self.input.id
            || self.editor.is_none()
            || self.document.is_none()
            || self.stopped
            || self.leave_by.is_some()
        {
            return Answer::None;
        }
        self.now = now;
        if matches!(call, Call::Key) {
            self.input.blocked = false;
            if self
                .input
                .composing
                .as_ref()
                .is_some_and(|f| f.marked().is_none())
            {
                self.input.composing = None;
                self.refresh(Scroll::Keep, false);
            }
            return Answer::Done;
        }
        if self.input.blocked {
            return Answer::None;
        }
        let mut scroll = Scroll::Keep;
        match call {
            Call::Mark(word, selected, r) => {
                if word.len() > self.input.limit {
                    return Answer::None;
                }
                if self.input.composing.is_none() {
                    if self.gate().is_err() || r.is_some() {
                        self.input.forget();
                        self.say();
                        return Answer::None;
                    }
                    self.release();
                    self.input.composing = Some(Field::default());
                }
                if !self.input.composing.as_mut().unwrap().change(
                    &word,
                    Some(selected),
                    r,
                    self.input.limit,
                ) {
                    return Answer::None;
                }
                if !word.is_empty() {
                    scroll = commands::bring(self.editor.as_mut().unwrap()).unwrap_or(Scroll::Keep);
                }
                self.input.exact =
                    (self.input.composing.as_ref().unwrap().text != word).then_some(word);
            }
            Call::Insert(word, r) => {
                // A cleared mark can precede the real commit in the same key.
                // No empty callback should turn that commit into plain typing.
                if word.is_empty()
                    && self
                        .input
                        .composing
                        .as_ref()
                        .is_some_and(|f| f.marked().is_none())
                {
                    return Answer::Done;
                }
                if let Some(f) = self.input.composing.take() {
                    self.input.exact = None;
                    let valid = r.is_none_or(|r| f.query(&Call::Marked) == Answer::Range(r));
                    if self.commit(word, valid).is_some() {
                        scroll =
                            commands::bring(self.editor.as_mut().unwrap()).unwrap_or(Scroll::Keep);
                    }
                } else if r.is_none() {
                    self.handle(now, Event::Insert(word));
                    return Answer::Done;
                } else {
                    return Answer::None;
                }
            }
            Call::Unmark => {
                if let Some(f) = self.input.composing.take_if(|f| f.marked().is_some()) {
                    self.finish_mark(f);
                }
            }
            Call::Command(name) => {
                if self
                    .input
                    .composing
                    .as_ref()
                    .is_some_and(|f| f.marked().is_some())
                {
                    return Answer::None;
                }
                if let Some(c) = selector(&name) {
                    let cleared = self.input.composing.take();
                    self.handle(now, Event::Command(c));
                    self.input.composing = cleared;
                }
                self.say();
                return Answer::Done;
            }
            _ => {
                if let Some(f) = &self.input.composing {
                    return self
                        .panel
                        .geometry(f, &call)
                        .unwrap_or_else(|| f.query(&call));
                }
                return match call {
                    Call::HasMark => Answer::Flag(false),
                    Call::Rect(None) => {
                        self.caret().map_or(Answer::None, |r| Answer::Rect(r, None))
                    }
                    _ => Answer::None,
                };
            }
        }
        self.active();
        self.refresh(scroll, false);
        Answer::Done
    }
}
