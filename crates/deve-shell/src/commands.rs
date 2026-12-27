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
}

impl Shell {
    /// Availability for both the menu and execution.
    pub fn enabled(&self, c: Command) -> bool {
        let Some(e) = &self.editor else { return false };
        match c {
            Command::Copy => !e.selection().is_empty(),
            Command::Move(..) | Command::Edge(..) | Command::Page(_) | Command::SelectAll => true,
            _ => {
                self.writable()
                    && match c {
                        Command::Cut => !e.selection().is_empty(),
                        Command::Undo => e.can_undo(),
                        Command::Redo => e.can_redo(),
                        _ => true,
                    }
            }
        }
    }

    fn writable(&self) -> bool {
        !self.stopped
            && !self.failed
            && !self.retry
            && self.leave_by.is_none()
            && self.closing.is_none()
            && !self.panel.in_right
            && self.panel.mode != Mode::Preview
            && self.editor.as_ref().is_some_and(|e| e.may_change().is_ok())
            && self.panel.selection.is_some()
    }

    pub(super) fn say(&mut self) {
        let Some(e) = &self.editor else { return };
        self.panel.writable = self.writable();
        let message = if self.closing.is_some() || self.leave_by.is_some() {
            status::CLOSING.into()
        } else if self.retry {
            status::RETRY.into()
        } else if self.failed {
            status::SEND.into()
        } else if self.panel.selection.is_none() {
            status::LONG.into()
        } else if e.may_change().is_err() {
            status::reading(e)
        } else if self.panel.in_right || self.panel.mode == Mode::Preview {
            status::PREVIEW.into()
        } else if self
            .document
            .as_ref()
            .is_some_and(|d| !d.unreadable_backups().is_empty())
        {
            status::BACKUP.into()
        } else if let Some(reason) = self.notice {
            reason.into()
        } else {
            status::reading(e)
        };
        self.panel.say(message);
    }

    pub(super) fn flush(&mut self) {
        if let (Some(e), Some(d)) = (&mut self.editor, &mut self.document) {
            self.failed |= !send(d, e.requests());
        }
    }

    pub(super) fn command(&mut self, c: Command) -> Result<Scroll, VisualError> {
        use Command::*;
        let now = self.now;
        let Some(e) = &mut self.editor else {
            return Ok(Scroll::Keep);
        };
        match c {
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
        if !self.writable() || text.is_empty() {
            return Ok(Scroll::Keep);
        }
        let e = self.editor.as_mut().unwrap();
        e.insert(self.now, text)?;
        bring(e)
    }
    pub(super) fn finish(&mut self, result: Result<Scroll, VisualError>) -> Scroll {
        self.flush();
        self.notice = None;
        result.unwrap_or_else(|err| {
            self.notice = Some(match err {
                VisualError::Input(InputError::TooLarge) => status::LARGE,
                _ => status::REFUSED,
            });
            Scroll::Keep
        })
    }
}

fn bring(e: &mut Editor) -> Result<Scroll, VisualError> {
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
pub(super) fn send(d: &mut Document, requests: Vec<Request>) -> bool {
    let mut ok = true;
    for r in requests {
        ok &= d.send(r).is_ok();
    }
    ok
}
