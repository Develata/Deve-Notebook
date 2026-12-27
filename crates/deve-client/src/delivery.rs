//! Convert a whole, checked protocol event once. The editor owns the
//! ropes and the algebra of consecutive changes. There is no shadow text.
use crate::{identity::Point, shell::Message};
use deve_editor::{
    Answer, Builder, Changes, HostEvent, Name, NameRun, Names, Pos, RunId, Start, Text, TextBuilder,
};
use deve_model::{
    OpId,
    wire::{ChangeContent, SnapshotContent, TextChange},
};
use deve_protocol::client::{Content, Failure, Installable};
use std::sync::Arc;

pub(crate) fn name(op: OpId, offset: u32) -> Name {
    Name {
        run: RunId(op.0),
        offset,
    }
}

enum Body {
    Snapshot(Text, Names),
    Delta(Changes),
}

pub(crate) struct Delivery {
    pub point: Arc<Point>,
    body: Body,
    cost: usize,
}

impl Delivery {
    /// Leave only what installed() needs in the acknowledgement.
    pub fn take(
        done: &mut Installable,
        heads: Vec<OpId>,
        previous: Option<&Point>,
    ) -> Result<Self, Failure> {
        let mut cost = 0;
        let (body, len) = match &mut done.content {
            Content::Snapshot(parts) => {
                let mut text = TextBuilder::default();
                let mut runs = Vec::new();
                for part in std::mem::take(parts) {
                    let SnapshotContent::Text(t) = part else {
                        return Err(Failure::Protocol);
                    };
                    cost += t.text.len() + t.runs.len() * size_of::<NameRun>();
                    text.push(&t.text);
                    for r in t.runs {
                        runs.push(
                            NameRun::new(name(r.op, r.offset), r.len)
                                .map_err(|_| Failure::Protocol)?,
                        );
                    }
                }
                let text = text.finish().map_err(|_| Failure::Protocol)?;
                let names = Names::new(runs).map_err(|_| Failure::Protocol)?;
                let len = text.len();
                if len != names.len() {
                    return Err(Failure::Protocol);
                }
                (Body::Snapshot(text, names), len)
            }
            Content::Commit(parts) => {
                let mut edits = Builder::new(previous.ok_or(Failure::Protocol)?.len);
                for part in std::mem::take(parts) {
                    let ChangeContent::Text(steps) = part else {
                        return Err(Failure::Protocol);
                    };
                    // Charge every source operation, even those that
                    // cancel out before reaching the shell.
                    cost += steps.len() * size_of::<TextChange>();
                    for step in steps {
                        match step {
                            TextChange::Insert(i) => {
                                cost += i.text.len();
                                edits.insert(Pos(i.pos), &i.text, name(i.op, i.offset))
                            }
                            TextChange::Delete(d) => edits.delete(Pos(d.pos), d.len),
                        }
                        .map_err(|_| Failure::Protocol)?;
                    }
                }
                let changes = edits.finish().map_err(|_| Failure::Protocol)?;
                let len = changes.len_after();
                (Body::Delta(changes), len)
            }
        };
        let point = Point::after(
            previous,
            heads,
            done.version.fingerprint,
            done.cursor.clone(),
            len,
        )
        .ok_or(Failure::Protocol)?;
        Ok(Self { point, body, cost })
    }

    pub fn first(self) -> Result<Start, Failure> {
        let Body::Snapshot(text, names) = self.body else {
            return Err(Failure::Protocol);
        };
        Ok(Start::new(self.point.revision, text, names))
    }

    pub fn last_change(&self) -> Option<Pos> {
        let Body::Delta(d) = &self.body else {
            return None;
        };
        let h = d.hunks().next_back()?;
        let tail = d.len_before() - h.at.0 - h.deleted;
        Some(Pos(d.len_after() - tail))
    }

    pub fn deliver(self, previous: &Point, answer: Option<Answer>) -> Message {
        let revision = self.point.revision;
        let event = match self.body {
            Body::Snapshot(text, names) => HostEvent::Snapshot {
                revision,
                text,
                names,
                answer,
            },
            Body::Delta(changes) => HostEvent::Changed {
                from: previous.revision,
                to: revision,
                changes,
                answer,
            },
        };
        Message::new(event, Some(self.point), self.cost)
    }

    pub fn at_head(point: &Point, answer: Answer) -> Message {
        Message::new(
            HostEvent::Changed {
                from: point.revision,
                to: point.revision,
                changes: Changes::identity(point.len),
                answer: Some(answer),
            },
            None,
            0,
        )
    }
}

#[cfg(test)]
mod tests;
