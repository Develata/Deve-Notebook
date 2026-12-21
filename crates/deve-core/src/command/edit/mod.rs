//! Resolve both views and decide the entire edit at the writer cut.
mod build;
mod compare;
mod detail;
#[cfg(test)]
mod tests;

use super::{Context, Decision, auth::Selection, base, document::Heads, refuse, tree};
use crate::diff::{self, BaseText};
pub(in crate::command) use build::Build;
use compare::Changes;
use deve_ledger::store::{
    Prepared, Result, StoreError, TextView,
    codec::{Conflict, Detail},
};
use deve_model::{
    Caps, DocId, NodeKind, Target,
    code::Code,
    request::{CommandBase, EditInput},
};
/// Splice index, range in B, last start of its slide, text.
#[cfg(feature = "testkit")]
pub(crate) type Normalized = Vec<(u32, u32, u32, u32, String)>;

#[cfg(feature = "testkit")]
thread_local! {
    /// The last edit's splices after the diff and the slide, recorded only
    /// while armed. A refusal's detail does not show them all.
    pub(crate) static NORMALIZED: std::cell::RefCell<Option<Normalized>> =
        const { std::cell::RefCell::new(None) };
    static SPLICES_ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Record the splices of every later edit on this thread, and clear the last.
#[cfg(feature = "testkit")]
pub(crate) fn arm_splices() {
    SPLICES_ARMED.set(true);
    NORMALIZED.set(None);
}

/// Field errors and replays can return before the edit reaches preparation.
#[cfg(feature = "testkit")]
pub(crate) fn clear_splices() {
    if SPLICES_ARMED.get() {
        NORMALIZED.set(None);
    }
}

/// Count the hook; copy the splices only when armed. Unarmed, as in a timed
/// run, it must not allocate: a copy would add up to a request's size to the
/// peak and allocation time to every edit.
#[cfg(feature = "testkit")]
fn record_splices(edits: &[Change<'_>]) {
    deve_ledger::store::HookCounts::record_splices();
    if !SPLICES_ARMED.get() {
        return;
    }
    NORMALIZED.set(Some(
        edits
            .iter()
            .map(|e| (e.index, e.pos, e.width(), e.last, e.text.into()))
            .collect(),
    ));
}

struct Base<'a> {
    text: &'a TextView,
    len: u32,
}

impl BaseText for Base<'_> {
    fn len(&self) -> u32 {
        self.len
    }
    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        self.text
            .visible_runs()
            .flat_map(|(id, offset, len)| {
                self.text
                    .text_of(id, offset, len)
                    .into_iter()
                    .flat_map(|(_, chars)| chars)
            })
            .skip(start as usize)
    }
}

// The insertion borrows the request, including after a whole-draft slide.
#[derive(Clone, Copy)]
struct Change<'a> {
    index: u32,
    pos: u32,
    end: u32,
    last: u32,
    text: &'a str,
}

impl Change<'_> {
    fn width(self) -> u32 {
        self.end - self.pos
    }
    fn slide_end(self) -> u32 {
        self.last + self.width()
    }
}

fn normalize<'a>(
    base: &Base<'_>,
    input: &'a EditInput<'a>,
    limits: Option<diff::DiffLimits>,
) -> std::result::Result<Vec<Change<'a>>, diff::DiffDefect> {
    match input {
        EditInput::Splices(list) => Ok(list
            .iter()
            .enumerate()
            .filter(|(_, s)| s.len != 0 || !s.text.is_empty())
            .map(|(i, s)| Change {
                index: i as u32,
                pos: s.pos,
                end: s.pos + s.len,
                last: s.pos,
                text: s.text,
            })
            .collect()),
        EditInput::Whole(draft) => {
            let result = diff::diff_v1(base, draft, limits.expect("field check enabled whole"))?;
            let mut chars = draft.chars();
            let mut at = 0;
            let mut changes = Vec::with_capacity(result.hunks.len());
            for (i, (h, range)) in result.hunks.into_iter().zip(result.ranges).enumerate() {
                // Replay has already proved ordered, in-bounds draft offsets.
                chars
                    .by_ref()
                    .take((h.ins.start - at) as usize)
                    .for_each(drop);
                let tail = chars.as_str();
                chars.by_ref().take(h.ins.len()).for_each(drop);
                let text = &tail[..tail.len() - chars.as_str().len()];
                at = h.ins.end;
                changes.push(Change {
                    index: i as u32,
                    pos: h.pos,
                    end: h.pos + h.del,
                    last: range.map_or(h.pos, |r| r.1),
                    text,
                });
            }
            Ok(changes)
        }
    }
}

impl<'a> Context<'a, '_, '_> {
    pub(super) fn edit(
        self,
        doc: DocId,
        base: &'a CommandBase,
        merge: bool,
        input: &'a EditInput<'a>,
        defect: &mut Option<diff::DiffDefect>,
    ) -> Result<Decision<'a>> {
        let branch = base.branch;
        let cut = self.cut;
        let heads = Heads {
            doc,
            base,
            known: base::maxima(cut, &base.base)?,
            text: cut.heads(Target::Doc(doc), branch)?,
            tree: cut.heads(Target::Tree, branch)?,
        };
        let cold_tree;
        let current = if let Some(t) = self.current_tree(branch, &heads.tree)? {
            t
        } else {
            cold_tree = tree::tree(cut, &heads.tree, branch)?;
            &cold_tree
        };
        let mut query = cut.frontier_l(&heads.known);
        if tree::in_base(cut, &mut query, branch, doc)? != Some(NodeKind::Doc) {
            drop(query);
            return heads.refusal(cut, current, Code::NodeNotInBase, doc);
        }
        let same = base::covers(&mut query, &heads.text)?;
        // Only a stale edit needs this query again for parent descent.
        let descent = (!same).then_some(query);
        let load = |frontier| {
            cut.text_view(doc, frontier, branch)?
                .ok_or(StoreError::StoreCorrupt("missing edit view"))
        };
        // A base that covers the current heads reads the current text. The
        // base's view of a stale edit is never kept.
        let cold;
        let text = if let Some(view) = same
            .then(|| self.current_text(doc, branch, &heads.text))
            .transpose()?
            .flatten()
        {
            view
        } else {
            cold = load(&heads.known)?;
            &cold
        };
        let before = Base {
            text,
            len: text.visible_runs().map(|(_, _, len)| len).sum(),
        };
        if let EditInput::Splices(list) = input
            && list
                .iter()
                .any(|s| s.pos.checked_add(s.len).is_none_or(|end| end > before.len))
        {
            return Ok(refuse(Code::OutOfRange, Detail::None));
        }
        if let Some(node) = tree::broken_path(current, doc) {
            return heads.dead(cut, current, node);
        }
        #[cfg(feature = "testkit")]
        let before = Base {
            len: before.len
                + u32::from(
                    matches!(input, EditInput::Whole(_))
                        && std::mem::take(self.call.fail_next_diff_check),
                ),
            ..before
        };
        let edits = match normalize(&before, input, self.call.limits.diff) {
            Ok(edits) => edits,
            Err(error) => {
                // A store Err would stop the writer. Use the store's abort-only
                // branch and replace its private result before leaving Engine.
                *defect = Some(error);
                return Ok(Prepared::Unrecorded(Code::ClockUnavailable));
            }
        };
        #[cfg(feature = "testkit")]
        {
            #[cfg(test)]
            let _check = (!SPLICES_ARMED.get()).then(tests::unarmed_allocates_nothing);
            record_splices(&edits);
        }
        let changes = if same || edits.is_empty() {
            Changes::clean(edits)
        } else {
            let tip;
            let now = if let Some(view) = self.current_text(doc, branch, &heads.text)? {
                view
            } else {
                tip = load(&heads.text)?;
                &tip
            };
            Changes::compare(edits, text, now, merge)?
        };
        if let Some(code) = changes.refusal() {
            let fields = heads.conflict(
                cut,
                Conflict::Ranges {
                    splices: vec![],
                    hunks: vec![],
                },
            )?;
            return Ok(Prepared::Refused {
                code,
                detail: changes.conflict(fields),
            });
        }
        let grant = match self.signing(branch, Caps::TEXT)? {
            Selection::Continue(id) => id,
            Selection::Break(answer) => return Ok(answer),
        };
        if changes.edits.is_empty() {
            return Ok(Prepared::AlreadyAchieved);
        }
        let parents = if let Some(mut query) = descent {
            base::parents(cut, &heads.text, |id| Ok(query.contains(id)? == Some(true)))?
        } else {
            heads.text
        };
        Build::prepare(&self, doc, base, grant, parents, changes)
    }
}
