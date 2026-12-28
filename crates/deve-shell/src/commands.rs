use super::*;
use deve_editor::{CaretTo, InputError, VisualError};
use deve_render::{Align, ListAction};

/// System text actions. Movement's flag extends the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Move in the displayed layout.
    Move(Motion, bool),
    /// Move to a document edge.
    Edge(Direction, bool),
    /// Scroll by one viewport.
    Page(Direction),
    /// Copy the selected Markdown.
    Copy,
    /// Delete once copied.
    Cut,
    /// Request plain text.
    Paste,
    /// Select the source.
    SelectAll,
    /// Erase a source unit, entering displayed math first on Backspace.
    Delete(Unit, Direction),
    /// Structural or ordinary line break.
    Enter,
    /// Undo the last step.
    Undo,
    /// Redo the last undo.
    Redo,
    /// Retry the oldest refusal at the caret.
    PutRefused,
    /// Copy without removing.
    CopyRefused,
    /// Remove the oldest refusal.
    DiscardRefused,
}

fn editing(l: Lang, e: &Editor, displayed: bool, preview: bool) -> Result<(), String> {
    if e.may_change().is_err() {
        Err(status::reading(l, e, false))
    } else if !displayed {
        Err(msg::status::long(l).into())
    } else if preview {
        Err(msg::status::preview(l).into())
    } else {
        Ok(())
    }
}

#[test]
fn session_explains_a_lock_even_without_a_picture() {
    use deve_editor::{Access, Names, Revision, Start, Text};
    let mut e = Editor::open(
        Start::new(Revision(0), Text::default(), Names::default()),
        0,
    )
    .unwrap();
    e.take(0, HostEvent::Access(Access::ReadWrite));
    assert_eq!(
        editing(EN, &e, false, false).unwrap_err(),
        msg::status::long(EN)
    );
    for (event, code) in [
        (
            HostEvent::Access(Access::Paused("Offline".into())),
            "Offline",
        ),
        (
            HostEvent::Access(Access::ReadOnly("AuthorNotBound".into())),
            "AuthorNotBound",
        ),
        (
            HostEvent::Closed {
                code: "StoreCorrupt".into(),
            },
            "StoreCorrupt",
        ),
    ] {
        e.take(0, event);
        assert!(editing(EN, &e, false, false).unwrap_err().contains(code));
    }
    assert!(status::retry(EN, &e).contains("Updates stopped (StoreCorrupt)"));
}

impl Opening {
    /// Availability for both the menu and execution.
    pub fn enabled(&self, c: Command) -> bool {
        let Some(e) = &self.editor else { return false };
        // Until the delegate gets its answer, no clipboard request may
        // take the pending effect slot.
        if matches!(self.effect, Some(Effect::Stay | Effect::Quit))
            && matches!(
                c,
                Command::CopyRefused | Command::Copy | Command::Cut | Command::Paste
            )
        {
            return false;
        }
        match c {
            Command::CopyRefused => !self.input.refused.is_empty(),
            Command::DiscardRefused => {
                !self.input.refused.is_empty()
                    && !self.retry
                    && !matches!(e.access(), deve_editor::Access::Paused(code) if code.as_str() == "ClientIo")
                    && self.document.is_some()
                    && self.leave_by.is_none()
            }
            Command::PutRefused => !self.input.refused.is_empty() && self.gate().is_ok(),
            Command::Copy => !e.selection().is_empty(),
            Command::Move(..) | Command::Edge(..) | Command::Page(_) | Command::SelectAll => true,
            _ => {
                self.gate().is_ok()
                    && match c {
                        Command::Cut => !e.selection().is_empty(),
                        Command::Undo => e.can_undo(),
                        Command::Redo => e.can_redo(),
                        _ => true,
                    }
            }
        }
    }

    pub(super) fn gate(&self) -> Result<(), String> {
        let Some(e) = &self.editor else {
            return Err(msg::status::closing(self.lang).into());
        };
        if self.closing.is_some() || self.leave_by.is_some() || self.stopped {
            Err(msg::status::closing(self.lang).into())
        } else if self.retry {
            Err(status::retry(self.lang, e))
        } else if self.failed {
            Err(msg::status::send(self.lang).into())
        } else if let Some(why) = self
            .lost
            .iter()
            .chain(&self.more_lost)
            .find(|r| status::trashed(r))
            && e.may_change().is_ok()
        {
            Err(status::lost(self.lang, why))
        } else if e.drafts().iter().any(|d| status::trashed(d.reason())) {
            Err(status::reading(self.lang, e, false))
        } else if self.trashed {
            Err(if e.pending().next().is_some() {
                msg::status::saving(self.lang)
            } else {
                msg::problem::trashed(self.lang)
            }
            .into())
        } else {
            editing(
                self.lang,
                e,
                self.panel.selection.is_some(),
                self.panel.in_right || self.panel.mode == Mode::Preview,
            )
        }
    }

    pub(super) fn warn(&mut self) {
        self.warning_shown = false;
        self.panel.damage(PanelId::Status);
    }
    pub(super) fn confirming(&self) -> bool {
        self.leave_by.is_none()
            && self.closing.is_none()
            && self.editor.as_ref().is_some_and(|e| {
                (self.warned.is_some() && self.warned == outstanding(e, self.waived))
                    || (self.lost.is_some()
                        && !self.lost_on_close
                        && (!self.warning_shown || e.closed().is_some()))
            })
    }

    pub(super) fn say(&mut self) {
        let Some(e) = &mut self.editor else { return };
        let lost = e.lost_undos();
        if !lost.is_empty() {
            self.more_lost.extend(lost);
            if self.lost.is_none() || self.warned.is_some() {
                self.lost = self.more_lost.pop_front();
            }
            self.warned = None;
            let leaving = self.leave_by.take().is_some();
            self.lost_on_close = e.closed().is_some() && !leaving;
            self.warn();
            if leaving {
                self.effect = Some(Effect::Stay);
            }
        }
        let gate = self.gate();
        self.panel.writable = gate.is_ok();
        let e = self.editor.as_ref().unwrap();
        let message = if let Some(reason) = &self.lost
            && self.warned.is_none()
            && !self.warning_shown
            && e.closed().is_none()
        {
            status::lost(self.lang, reason)
        } else if self.confirming() || self.lost_on_close {
            match gate {
                Err(reason) => status::ended(self.lang, &reason),
                Ok(()) => msg::status::unconfirmed(self.lang).into(),
            }
        } else if let Err(reason) = gate {
            reason
        } else if !self.input.refused.is_empty() {
            msg::composition::kept(self.lang).into()
        } else if self.composing() {
            msg::composition::composing(self.lang).into()
        } else if let Some(reason) = &self.lost {
            status::lost(self.lang, reason)
        } else if let Some(reason) = self.notice {
            reason.into()
        } else {
            let unreadable = self
                .document
                .as_ref()
                .is_some_and(|d| !d.unreadable_backups().is_empty());
            status::reading(self.lang, e, unreadable)
        };
        self.panel.position(e);
        let message = match self.warned {
            Some(id) if self.confirming() => format!("#{} {message}", id.0),
            _ if !self.more_lost.is_empty() => format!("(+{}) {message}", self.more_lost.len()),
            _ => message,
        };
        self.panel.say(message);
    }

    pub(super) fn flush(&mut self) {
        if let (Some(e), Some(d)) = (&mut self.editor, &mut self.document) {
            send(d, e.requests(), &self.input, &mut self.failed);
        }
    }

    pub(super) fn command(&mut self, c: Command) -> Result<Scroll, VisualError> {
        use Command::*;
        let now = self.now;
        let Some(e) = &mut self.editor else {
            return Ok(Scroll::Keep);
        };
        match c {
            PutRefused => return self.put(),
            DiscardRefused => {
                self.discard();
                return Ok(Scroll::Keep);
            }
            CopyRefused => {
                self.effect = Some(Effect::Write(
                    Ticket(Default::default()),
                    self.input.refused[0].clone(),
                ));
                return Ok(Scroll::Keep);
            }
            Copy | Cut | Paste => {
                let id = Ticket(Default::default());
                let sel = e.selection();
                self.clipboard = Some((id.clone(), c, e.version(), sel));
                self.effect = Some(if c == Paste {
                    Effect::Read(id)
                } else {
                    let source = e
                        .view()
                        .chunks(sel.start()..sel.end())
                        .map_err(InputError::from)?
                        .collect();
                    Effect::Write(id, source)
                });
                return Ok(Scroll::Keep);
            }
            Page(dir) => {
                let h = self.panel.layers[0].frame.unwrap().height;
                return Ok(Scroll::By(
                    Delta::new(0., if dir == Direction::Back { -h } else { h }).unwrap(),
                ));
            }
            Move(m, extend) => self
                .panel
                .visual(e, now, |e, v, s| e.move_visual(now, v, s, m, extend))?,
            Edge(d, true) => e.extend(now, Unit::Document, d),
            Edge(d, false) => e.go(now, Unit::Document, d),
            SelectAll => e.select_all(now),
            Delete(Unit::Cluster, Direction::Back) => self
                .panel
                .visual(e, now, |e, v, s| e.backspace_visual(now, v, s).map(drop))?,
            Delete(unit, dir) => {
                e.erase(now, unit, dir)?;
            }
            Enter => {
                let plan = e.frame().ok().and_then(|f| {
                    let at = f.selection.head.offset;
                    if f.selection.anchor.offset != at {
                        return None;
                    }
                    [ListAction::Exit, ListAction::Continue]
                        .into_iter()
                        .find_map(|action| {
                            let plan = f.document.list_enter(at, action).ok()?;
                            (!plan.edits(f.document).ok()?.is_empty()).then_some(plan)
                        })
                });
                if let Some(plan) = plan {
                    e.apply_plan(now, &plan, CaretTo::Behind)?;
                } else {
                    e.break_line(now)?;
                }
            }
            Undo => {
                e.undo(now)?;
            }
            Redo => {
                e.redo(now)?;
            }
        }
        bring(e)
    }
    pub(super) fn answer(
        &mut self,
        id: Ticket,
        taken: bool,
        text: Option<String>,
    ) -> Result<Scroll, VisualError> {
        if let Some((_, command, version, sel)) = self.clipboard.take_if(|c| c.0 == id)
            && self.enabled(command)
            && let Some(e) = &mut self.editor
        {
            match command {
                Command::Cut if taken && e.version() == version && e.selection() == sel => {
                    e.paste(self.now, "")?;
                }
                Command::Paste
                    if let Some(text) = text
                        && !text.is_empty() =>
                {
                    e.paste(self.now, &text)?;
                }
                _ => return Ok(Scroll::Keep),
            }
            return bring(e);
        }
        Ok(Scroll::Keep)
    }
    pub(super) fn insert(&mut self, text: &str) -> Result<Scroll, VisualError> {
        if self.gate().is_err() || text.is_empty() {
            return Ok(Scroll::Keep);
        }
        let e = self.editor.as_mut().unwrap();
        e.insert(self.now, text)?;
        bring(e)
    }
    pub(super) fn finish(&mut self, result: Result<Scroll, VisualError>) -> Scroll {
        self.flush();
        self.notice = None;
        if self.more_lost.is_empty() && !self.lost_on_close && !self.confirming() {
            self.lost.take_if(|why| !status::trashed(why));
        }
        result.unwrap_or_else(|err| {
            self.notice = Some(refusal(self.lang, err));
            Scroll::Keep
        })
    }
}

fn refusal(l: Lang, err: VisualError) -> &'static str {
    match err {
        VisualError::Input(InputError::Full) => msg::status::full(l),
        VisualError::Input(InputError::TooLarge) => msg::status::large(l),
        _ => msg::status::refused(l),
    }
}

#[test]
fn full_queue_asks_the_writer_to_wait() {
    assert!(refusal(EN, InputError::Full.into()).contains("Wait"));
}

pub(super) fn bring(e: &mut Editor) -> Result<Scroll, VisualError> {
    let f = e
        .frame()
        .map_err(|_| deve_render::QueryError::NoSuchPlace)?;
    Ok(Scroll::To {
        at: f.selection.head,
        align: Align::Nearest,
    })
}

// The editor retains pending edits and drafts independently of the
// drained request list. Continue to hand off backups even on failure.
pub(super) fn send(
    d: &mut Document,
    requests: Vec<Request>,
    input: &ime::Input,
    failed: &mut bool,
) {
    for mut r in requests {
        if let Request::Backup(b) = &mut r {
            input.include(b);
        } else if *failed {
            continue;
        }
        #[cfg(any(test, feature = "testkit"))]
        if let Some(f) = &input.observer {
            f(&r);
        }
        *failed |= d.send(r).is_err();
    }
}
