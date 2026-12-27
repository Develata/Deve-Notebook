//! Scripted acts shared by recording and replay. Never part of ordinary input.
use super::*;
use deve_editor::{Access, Pos, Selection, Splice};

impl Shell {
    /// Exact source for the fixture guard and for comparing replay steps.
    pub fn source(&self) -> Option<String> {
        self.editor.as_ref().map(|e| e.view().to_string())
    }
    /// Return the independent field identity and its visible contents.
    pub fn probe_field(&self) -> Option<(TargetId, &str)> {
        self.input.control.as_ref().map(|c| (c.id(), c.text()))
    }
    /// Stop recording on the wrong document.
    pub fn wrong_fixture(&mut self) {
        self.panel.say(status::WRONG_FIXTURE.into());
    }
    /// Begin beside the emoji or over the following two grapheme clusters.
    pub fn prepare_probe(
        &mut self,
        fixture: &str,
        field: bool,
        selection: bool,
    ) -> Option<TargetId> {
        let e = self.editor.as_mut()?;
        let mut c = Control::new(fixture);
        let offset = fixture.find('😀')? + 4;
        c.field.anchor = offset;
        c.field.head = if selection {
            fixture.rfind('文')?
        } else {
            offset
        };
        let sel = Selection {
            anchor: e.view().pos_of(deve_editor::Byte(offset)).ok()?,
            head: e.view().pos_of(deve_editor::Byte(c.field.head)).ok()?,
        };
        e.select(self.now, sel);
        let id = c.id();
        self.input.control = Some(c);
        self.input.focus_field = field;
        self.refresh(Scroll::Keep, false);
        Some(id)
    }

    pub(super) fn leave_field(&mut self) {
        self.input.focus_field = false;
        if let Some(c) = &mut self.input.control
            && c.field.marked().is_some()
        {
            c.field.accept();
            c.blocked = true;
            self.input.discard = Some(c.id());
        }
    }
    pub(super) fn field_call(&mut self, now: u64, call: Call) -> Answer {
        if !self.input.focus_field
            || self.stopped
            || self.leave_by.is_some()
            || self.closing.is_some()
        {
            return Answer::None;
        }
        let c = self.input.control.as_mut().unwrap();
        if !c.blocked
            && let Some(answer) = self.panel.geometry(&c.field, &call)
        {
            return answer;
        }
        if matches!(call, Call::Mark(..))
            && c.field.marked().is_none()
            && (self.retry || self.input.blocked_field)
        {
            self.input.discard = Some(c.id());
            return Answer::None;
        }
        if matches!(call, Call::Insert(..))
            && self.input.blocked_field
            && c.field.marked().is_none()
        {
            return Answer::None;
        }
        let answer = c.input(call, self.input.limit);
        if answer == Answer::Done {
            self.now = now;
            self.active();
            self.refresh(Scroll::Keep, false);
        }
        answer
    }
    /// Interleave one external action with calls from the target's client.
    pub fn probe_act(&mut self, act: &str) -> bool {
        let Some(e) = &mut self.editor else {
            return false;
        };
        match act {
            "pause" => {
                e.take(
                    self.now,
                    HostEvent::Access(Access::Paused("Offline".into())),
                );
                self.input.blocked_field = true;
            }
            "click" => {
                self.handle(self.now, Event::Press(60., 320., 1, false));
                self.handle(self.now, Event::Release);
            }
            "switch" => {
                if self.input.focus_field {
                    self.leave_field()
                } else {
                    self.end_input();
                    self.input.focus_field = true;
                }
            }
            "quit" => self.handle(self.now, Event::Close),
            "before" | "after" | "inside" => {
                if self.input.focus_field {
                    let f = &mut self.input.control.as_mut().unwrap().field;
                    f.interleave(act);
                } else {
                    let sel = e.selection();
                    let at = match act {
                        "before" => Pos(0),
                        "after" => e.view().end(),
                        _ => Pos(sel.start().0 + 1),
                    };
                    let mut next = sel;
                    if at <= sel.start() {
                        next.anchor.0 += 1;
                    }
                    if at < sel.end() || at <= sel.start() {
                        next.head.0 += 1;
                    }
                    if e.edit(
                        self.now,
                        &[Splice {
                            at,
                            len: 0,
                            text: "!".into(),
                        }],
                        next,
                    )
                    .is_err()
                    {
                        return false;
                    }
                    self.flush();
                }
            }
            _ => return false,
        }
        self.refresh(Scroll::Keep, false);
        true
    }
}
