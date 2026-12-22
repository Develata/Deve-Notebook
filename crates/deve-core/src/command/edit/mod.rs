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
    DiffRun, Prepared, Result, TextView,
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

/// Which comparison a stale edit runs, for the test kit's side-by-side
/// check before the old one goes (D93, step 2).
#[cfg(feature = "testkit")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Comparison {
    /// The list from C's replica.
    Since,
    /// B's view by replay, and the hidden-order query.
    Old,
    /// The list's answer, after checking it against the old comparison.
    Both,
}

#[cfg(feature = "testkit")]
thread_local! {
    static COMPARISON: std::cell::Cell<Comparison> = const { std::cell::Cell::new(Comparison::Since) };
}

/// In `Both`, the old comparison's work stays out of the counts and points
/// the tests read: it is not the edit's.
#[cfg(feature = "testkit")]
fn quietly<T>(mode: Comparison, run: impl FnOnce() -> T) -> T {
    if mode != Comparison::Both {
        return run();
    }
    deve_ledger::store::with_point_observer(
        |_, _| {},
        || deve_ledger::store::with_hook_counts(run).0,
    )
}

/// Set the comparison of every later edit on this thread.
#[cfg(feature = "testkit")]
pub(crate) fn set_comparison(c: Comparison) {
    COMPARISON.set(c);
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

/// B's text: a view of it, or C's view with the list (every `Lost` run
/// named).
struct Base<'a> {
    text: &'a TextView,
    list: Option<&'a [DiffRun]>,
    len: u32,
}

impl BaseText for Base<'_> {
    fn len(&self) -> u32 {
        self.len
    }
    fn scalars_from(&self, start: u32) -> impl Iterator<Item = char> + '_ {
        let (view, since) = match self.list {
            None => (Some(self.text.visible_runs()), None),
            Some(list) => (None, Some(compare::b_chars(self.text, list, 0, self.len))),
        };
        view.into_iter()
            .flatten()
            .chain(since.into_iter().flatten())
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
        let current = self.current_tree(branch, &heads.tree)?;
        let current = &*current;
        let mut query = cut.frontier_l(&heads.known);
        if tree::in_base(cut, &mut query, branch, doc)? != Some(NodeKind::Doc) {
            drop(query);
            return heads.refusal(cut, current, Code::NodeNotInBase, doc);
        }
        let same = base::covers(&mut query, &heads.text)?;
        let now = self.current_text(doc, branch, &heads.text)?;
        let now = &*now;
        // A stale edit reads B from C's replica (D93): B's own text heads,
        // which are also the new ops' parents, and the list between them
        // and C.
        let (parents, mut list) = if same {
            drop(query);
            (heads.text.clone(), None)
        } else {
            let parents =
                base::parents(cut, &heads.text, |id| Ok(query.contains(id)? == Some(true)))?;
            drop(query);
            let list = now.diff_since(&parents)?;
            (parents, Some(list))
        };
        #[cfg(feature = "testkit")]
        let mode = COMPARISON.get();
        // The old way: B's view by replay, never kept.
        #[cfg(feature = "testkit")]
        let old = match mode {
            Comparison::Old | Comparison::Both if !same => Some(quietly(mode, || {
                cut.text_view(doc, &heads.known, branch)?.ok_or(
                    deve_ledger::store::StoreError::StoreCorrupt("missing edit view"),
                )
            })?),
            _ => None,
        };
        let b_len = |list: &[DiffRun]| {
            let lens = list.iter().map(|run| match *run {
                DiffRun::Same { len } | DiffRun::Lost { len, .. } => len,
                DiffRun::New { .. } => 0,
            });
            lens.fold(0u32, u32::saturating_add)
        };
        // A whole text reads B's characters, so it needs every name.
        if matches!(input, EditInput::Whole(_))
            && let Some(l) = &list
            && l.iter()
                .any(|r| matches!(r, DiffRun::Lost { first: None, .. }))
        {
            list = Some(now.diff_since_named(&parents)?);
        }
        let before = Base {
            text: now,
            len: list.as_deref().map_or(now.visible_len(), b_len),
            list: list.as_deref(),
        };
        #[cfg(feature = "testkit")]
        let before = match (&old, mode) {
            (Some(text), Comparison::Old) => Base {
                text,
                list: None,
                len: text.visible_runs().map(|(_, _, len)| len).sum(),
            },
            _ => before,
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
        let changes = match &list {
            Some(list) if !edits.is_empty() => Changes::since(edits, list, merge)?,
            _ => Changes::clean(edits),
        };
        #[cfg(feature = "testkit")]
        let (mut changes, old) = match old {
            Some(old) if !changes.edits.is_empty() => {
                let edits = changes.edits.to_vec();
                let old = quietly(mode, || Changes::compare(edits, &old, now, merge))?;
                (changes, Some(old))
            }
            _ => (changes, None),
        };
        #[cfg(not(feature = "testkit"))]
        let mut changes = changes;
        if let Some(code) = changes.refusal() {
            if let Some(list) = &list {
                changes.name(now, list, || now.diff_since_named(&parents))?;
            }
            #[cfg(feature = "testkit")]
            if let Some(old) = old {
                if mode == Comparison::Old {
                    changes = old;
                } else {
                    changes.assert_same(&old);
                }
            }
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
        #[cfg(feature = "testkit")]
        if let Some(old) = old {
            if mode == Comparison::Old {
                changes = old;
            } else {
                changes.assert_same(&old);
            }
        }
        let grant = match self.signing(branch, Caps::TEXT)? {
            Selection::Continue(id) => id,
            Selection::Break(answer) => return Ok(answer),
        };
        if changes.edits.is_empty() {
            return Ok(Prepared::AlreadyAchieved);
        }
        Build::prepare(&self, doc, base, grant, parents, changes)
    }
}
