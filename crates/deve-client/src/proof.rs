//! A committed receipt and inclusion at a particular head are different
//! facts. A partially duplicated command may have delivered only some ops.
use crate::{Address, delivery::name, identity::Point, submission::Material};
use deve_editor::{Answer, EditId, NameRun, Pos, StepId};
use deve_model::{
    ActorId, IntentId, OpId,
    request::{Command, EditInput},
    wire::*,
};
use deve_protocol::client::Failure;
use std::collections::BTreeMap;

/// S2 §2.2. The other two methods of this adapter build a single control.
const MAX_OPS: u64 = 10_000;
const PAGE: usize = 1024;

pub(crate) struct Pages {
    ids: Vec<OpId>,
    count: usize,
    next: RequestDetail,
}

impl Pages {
    pub fn new(r: Receipt) -> Result<Self, Failure> {
        if r.op_count > MAX_OPS {
            return Err(Failure::Protocol);
        }
        let mut pages = Self {
            ids: Vec::with_capacity(r.op_count as usize),
            count: r.op_count as usize,
            next: RequestDetail {
                request_id: r.request_id,
                digest: r.digest,
                fingerprint: r.fingerprint,
                section: 1,
                page: 0,
            },
        };
        if pages.count != 0 {
            pages.add(r.ops)?;
        }
        Ok(pages)
    }
    pub fn call(&self) -> Option<Call<'static>> {
        (self.ids.len() < self.count).then(|| Call::RequestDetail(self.next.clone()))
    }
    pub fn add(&mut self, ops: Vec<OpEntry>) -> Result<(), Failure> {
        if ops.is_empty() || ops.len() != (self.count - self.ids.len()).min(PAGE) {
            return Err(Failure::Protocol);
        }
        self.ids.extend(ops.into_iter().map(|e| e.op));
        self.next.page += 1;
        Ok(())
    }

    pub fn finish(self, work: &Material) -> Result<Proof, Failure> {
        if self.ids.len() != self.count {
            return Err(Failure::Protocol);
        }
        let Call::Command(call) = work.frozen.direct() else {
            unreachable!()
        };
        let author = call.command.author();
        let kind = match call.command.into_command() {
            Command::DocEdit {
                base,
                input: EditInput::Splices(cuts),
                ..
            } => {
                let gaps = cuts
                    .into_iter()
                    .filter(|s| s.len > 0 || !s.text.is_empty())
                    .map(|s| Gap {
                        delete: s.len != 0,
                        insert: s.text.chars().count() as u32,
                    })
                    .collect();
                Kind::Edit(Edit::new(author, base.intent, gaps, &self.ids)?)
            }
            Command::UndoIntent { .. } if self.count == 1 => Kind::Control(Some(work.step)),
            Command::RedoOps { .. } if self.count == 1 => Kind::Control(None),
            _ => return Err(Failure::Protocol),
        };
        Ok(Proof {
            edit: work.edit,
            ids: self.ids,
            kind,
            checked: None,
            delivered: false,
        })
    }
}

struct Gap {
    delete: bool,
    insert: u32,
}

enum Kind {
    Edit(Edit),
    Control(Option<StepId>),
}

enum Edit {
    Known(Vec<NameRun>),
    Split(Search),
}

struct Search {
    author: ActorId,
    intent: IntentId,
    gaps: Vec<Gap>,
    page: Option<Token>,
    left: u32,
    lengths: BTreeMap<OpId, u32>,
}

impl Edit {
    fn new(
        author: ActorId,
        intent: IntentId,
        gaps: Vec<Gap>,
        ids: &[OpId],
    ) -> Result<Self, Failure> {
        let expected: usize = gaps
            .iter()
            .map(|g| usize::from(g.delete) + usize::from(g.insert > 0))
            .sum();
        if ids.len() < expected {
            return Err(Failure::Protocol);
        }
        if ids.len() == expected {
            return Ok(Self::Known(names(&gaps, ids, None)?));
        }
        // An intent may span many other edits. A page token must move,
        // and even a peer offering fresh tokens forever has a bound.
        Ok(Self::Split(Search {
            author,
            intent,
            gaps,
            page: None,
            left: 1 << 20,
            lengths: ids.iter().map(|&id| (id, 0)).collect(),
        }))
    }
}

/// S2 builds splices right to left, a Delete before an Insert, but the
/// chunks of any single insertion come in their original order.
fn names(
    gaps: &[Gap],
    ids: &[OpId],
    lengths: Option<&BTreeMap<OpId, u32>>,
) -> Result<Vec<NameRun>, Failure> {
    let mut ids = ids.iter().copied();
    let mut out = Vec::new();
    for g in gaps.iter().rev() {
        if g.delete {
            let op = ids.next().ok_or(Failure::Protocol)?;
            if lengths.is_some_and(|l| l[&op] != 0) {
                return Err(Failure::Protocol);
            }
        }
        let mut left = g.insert;
        let start = out.len();
        while left > 0 {
            let op = ids.next().ok_or(Failure::Protocol)?;
            let n = lengths.map_or(left, |l| l[&op]);
            if n == 0 || n > left {
                return Err(Failure::Protocol);
            }
            out.push(NameRun::new(name(op, 0), n).map_err(|_| Failure::Protocol)?);
            left -= n;
        }
        out[start..].reverse();
    }
    if ids.next().is_some() {
        return Err(Failure::Protocol);
    }
    out.reverse();
    Ok(out)
}

pub(crate) struct Proof {
    pub edit: EditId,
    ids: Vec<OpId>,
    kind: Kind,
    checked: Option<(Digest, bool)>,
    delivered: bool,
}

impl Proof {
    pub fn pending(&self) -> bool {
        !self.delivered
    }

    pub fn undo(&self) -> Option<(StepId, OpId)> {
        if let Kind::Control(Some(step)) = self.kind {
            Some((step, self.ids[0]))
        } else {
            None
        }
    }

    /// A replacement snapshot must answer again if an earlier event was
    /// ignored in a gap. Partial history never crosses a connection.
    pub fn restart(&mut self, resync: bool) {
        if resync {
            self.delivered = false;
        }
        self.checked = None;
        if let Kind::Edit(Edit::Split(s)) = &mut self.kind {
            s.page = None;
            for n in s.lengths.values_mut() {
                *n = 0;
            }
        }
    }

    fn included(&self, point: &Point) -> Option<bool> {
        if self.ids.is_empty() {
            return Some(true);
        }
        self.checked
            .filter(|(digest, _)| *digest == point.fingerprint)
            .map(|(_, yes)| yes)
    }

    /// Ask for *every* operation, even on a duplicate, a no-text commit,
    /// or a commit whose only head is a previously parked child.
    pub fn call(&self, address: Address, point: &Point, at: At) -> Option<Call<'static>> {
        if self.delivered {
            return None;
        }
        match self.included(point) {
            None => Some(Call::ViewInclusion(ViewInclusion {
                branch: address.branch,
                at,
                ops: self.ids.clone(),
            })),
            Some(true) if let Kind::Edit(Edit::Split(s)) = &self.kind => {
                Some(Call::HistoryList(HistoryList {
                    branch: address.branch,
                    at,
                    doc: address.doc,
                    filter: Some(HistoryFilter {
                        author: Some(s.author),
                        intent: Some(s.intent),
                    }),
                    page: s.page.clone(),
                }))
            }
            _ => None,
        }
    }

    pub fn inclusion(&mut self, point: &Point, result: ViewInclusionResult) -> Result<(), Failure> {
        if result.version.fingerprint != point.fingerprint || result.answers.len() != self.ids.len()
        {
            return Err(Failure::Protocol);
        }
        self.checked = Some((
            point.fingerprint,
            result
                .answers
                .iter()
                .all(|a| a.state == InclusionState::Included),
        ));
        Ok(())
    }

    /// Some inserted text may never have been visible on the stream.
    /// Count the payload fragments at this version, never the visible
    /// text or a guessed split at the body limit.
    pub fn history(&mut self, point: &Point, h: HistoryListResult<'_>) -> Result<(), Failure> {
        let Kind::Edit(Edit::Split(s)) = &mut self.kind else {
            return Err(Failure::Protocol);
        };
        if h.version.fingerprint != point.fingerprint
            || s.left == 0
            || h.next.is_some() && h.next == s.page
        {
            return Err(Failure::Protocol);
        }
        s.left -= 1;
        for r in h.rows {
            if let Some(n) = s.lengths.get_mut(&r.op_id)
                && let HistoryPayload::Insert(insert) = r.payload
            {
                *n = n
                    .checked_add(insert.text.chars().count() as u32)
                    .ok_or(Failure::Protocol)?;
            }
        }
        s.page = h.next;
        if s.page.is_none() {
            self.kind = Kind::Edit(Edit::Known(names(&s.gaps, &self.ids, Some(&s.lengths))?));
        }
        Ok(())
    }

    pub fn answer(&mut self, point: &Point, place: Option<Pos>) -> Option<Answer> {
        if self.delivered || self.included(point) != Some(true) {
            return None;
        }
        let (names, place) = match &self.kind {
            Kind::Control(_) => (
                Vec::new(),
                place.filter(|_| point.heads.binary_search(&self.ids[0]).is_ok()),
            ),
            Kind::Edit(Edit::Known(names)) => (names.clone(), None),
            Kind::Edit(Edit::Split(_)) => return None,
        };
        self.delivered = true;
        Some(Answer {
            edit: self.edit,
            names,
            place,
        })
    }
}

#[cfg(test)]
mod tests;
