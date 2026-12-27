//! Read local history off the engine thread. Copy only display fields
//! for a page. A frontier is needed only for the one item being shown.
use super::{
    Code, Error, Result,
    bridge::{Connection, Writer},
    intake, jobs,
};
use deve_ledger::store::{
    self,
    folder::{Candidate, Fingerprint, Kept, Kind, Mark, Reason, Row, View, Write},
};
use deve_model::{BranchId, DocId, Target};
use std::{collections::VecDeque, fmt::Write as _};

pub(super) const PAGE: usize = 32;

/// Bounded result for lists of unknown length.
pub struct Page<T> {
    /// The requested slice.
    pub rows: Vec<T>,
    /// The next starting position.
    pub next: Option<u64>,
}

/// A local reason for a branch, without retaining its text.
pub struct Proposal {
    /// Which document was changed.
    pub doc: DocId,
    /// Branch containing this save.
    pub branch: BranchId,
    /// Unix milliseconds when available.
    pub time: Option<u64>,
    /// Why the edit needed review.
    pub reason: Reason,
}

/// One note left on this device.
pub struct Note {
    /// Which document was changed.
    pub doc: DocId,
    /// Device-local number.
    pub number: u64,
    /// Identifies the exact note at this number, including its intent and heads.
    pub stamp: [u8; 32],
    /// Which text needs review.
    pub range: std::ops::Range<u64>,
    /// Why.
    pub reason: Kind,
}

struct Window<T> {
    skip: u64,
    page: Page<T>,
}

impl<T> Window<T> {
    fn start(skip: u64) -> Self {
        Self {
            skip,
            page: Page {
                rows: Vec::new(),
                next: None,
            },
        }
    }
    fn push(&mut self, item: T) -> bool {
        if self.skip != 0 {
            self.skip -= 1;
        } else if self.page.rows.len() == PAGE {
            return false;
        } else {
            self.page.rows.push(item);
        }
        true
    }
    fn finish(mut self, offset: u64, more: bool) -> Page<T> {
        if more {
            self.page.next = offset.checked_add(self.page.rows.len() as u64);
        }
        self.page
    }
}

const ABSENT: Error = Error::Code(Code::NoFolder);

// A number can be used again after clearing the newest mark or
// restoring a backup. Identify a note by its key and canonical value.
fn stamp<R: Row>(key: R::Key, row: &R) -> store::Result<[u8; 32]> {
    Ok(Fingerprint::of(&row.encode(key)?).hash)
}

fn selected(view: &View, key: (DocId, u64), expected: [u8; 32]) -> store::Result<Option<Mark>> {
    let Some(note) = view.get::<Mark>(key)? else {
        return Ok(None);
    };
    Ok((stamp(key, &note)? == expected).then_some(note))
}

impl Connection {
    /// List one page, without consulting the current folder.
    pub fn candidates(&self, offset: u64) -> Result<Page<Proposal>> {
        let mut window = Window::start(offset);
        let mut more = false;
        self.reader().folder(|view| {
            view.visit::<Candidate>(&[], |branch, c| {
                more = !window.push(Proposal {
                    branch,
                    doc: c.doc,
                    time: c.time,
                    reason: c.reason,
                });
                Ok(!more)
            })
        })?;
        Ok(window.finish(offset, more))
    }

    /// A discarded mark can never remove the save or its history.
    pub fn clear_mark(&mut self, doc: DocId, number: u64, expected: [u8; 32]) -> Result<()> {
        jobs::local(self, move |_, view, writes, _, _| {
            let key = (doc, number);
            if selected(view, key, expected)?.is_none() {
                return Ok(Write::Skip(Err(ABSENT)));
            }
            writes.remove::<Mark>(key);
            Ok(Write::Rows(Ok(())))
        })
    }

    /// SavedOver has its own list and a shorter display horizon.
    pub fn marks(&self, offset: u64, saved_over: bool) -> Result<Page<Note>> {
        let mut window = Window::start(offset);
        let mut tail = VecDeque::new();
        let mut last = None;
        let mut more = false;
        self.reader().folder(|view| {
            view.visit::<Mark>(&[], |(doc, number), m| {
                if saved_over != (m.kind == Kind::SavedOver) {
                    return Ok(true);
                }
                let note = Note {
                    doc,
                    number,
                    stamp: stamp((doc, number), &m)?,
                    range: m.range,
                    reason: m.kind,
                };
                if !saved_over {
                    more = !window.push(note);
                    return Ok(!more);
                }
                if last != Some(doc) {
                    if !tail.drain(..).all(|n| window.push(n)) {
                        more = true;
                        return Ok(false);
                    }
                    last = Some(doc);
                }
                if tail.len() == 100 {
                    tail.pop_front();
                }
                tail.push_back(note);
                Ok(true)
            })
        })?;
        more |= !tail.into_iter().all(|n| window.push(n));
        Ok(window.finish(offset, more))
    }

    /// Render the marked text at the recorded cut, before later edits.
    pub fn show_mark(&self, doc: DocId, number: u64, expected: [u8; 32]) -> Result<String> {
        let m = self
            .reader()
            .folder(|view| selected(view, (doc, number), expected))?
            .ok_or(ABSENT)?;
        let version = intake::text(self.reader(), doc, &m.heads, BranchId::MAIN)?;
        let length = m.range.end.saturating_sub(m.range.start);
        let text: String = version
            .chars()
            .skip(m.range.start as usize)
            .take(length as usize)
            .collect();
        Ok(format!(
            "{:?} [{}..{}] {text:?}",
            m.kind, m.range.start, m.range.end
        ))
    }

    /// The first comparison never changes. The second uses today's
    /// MAIN, even after the proposal itself is no longer at its tip.
    pub fn show_candidate(&self, branch: BranchId) -> Result<String> {
        let c = self
            .reader()
            .folder(|view| view.get::<Candidate>(branch))?
            .ok_or(ABSENT)?;
        let main = self
            .reader()
            .at_cut(|cut| cut.heads(Target::Doc(c.doc), BranchId::MAIN))?;
        let draft = intake::text(self.reader(), c.doc, &c.version.heads, branch)?;
        let mut out = format!("{:?}\n", c.reason);
        for (title, heads) in [("N", c.base), ("MAIN", main)] {
            let value = intake::text(self.reader(), c.doc, &heads, BranchId::MAIN)?;
            writeln!(out, "--- {title}\n+++ candidate").unwrap();
            compare(&mut out, &value, &draft)?;
        }
        Ok(out)
    }

    /// Store copies remain available after detaching the folder.
    pub fn copies(&self) -> Result<Vec<(DocId, [u8; 32], u64)>> {
        Ok(self.reader().folder(|view| view.kept())?)
    }

    /// Verify length and hash while decoding the one requested value.
    pub fn export(&self, doc: DocId, key: [u8; 32]) -> Result<Vec<u8>> {
        Ok(self
            .reader()
            .folder(|view| super::kept::checked(view, (doc, key), &view.kept()?))?
            .ok_or(ABSENT)?
            .0)
    }

    /// Remove only the requested local copy and its paired length.
    pub fn discard(&mut self, doc: DocId, key: [u8; 32]) -> Result<()> {
        jobs::local(self, move |_, view, writes, _, _| {
            if super::kept::checked(view, (doc, key), &view.kept()?)?.is_none() {
                return Ok(Write::Skip(Err(ABSENT)));
            }
            if super::kept::referenced(view, doc, key)? {
                return Ok(Write::Skip(Err(Error::Code(Code::PathBlocked))));
            }
            writes.remove::<Kept>((doc, key));
            Ok(Write::Rows(Ok(())))
        })
    }
}

fn compare(out: &mut String, old: &str, new: &str) -> Result<()> {
    let changes = crate::diff::lines::lines(old, new, &mut Default::default(), false)
        .map_err(|_| Error::Code(Code::TooManyChanges))?;
    let mut left = old.chars();
    let mut position = 0;
    for (h, _, added) in changes.inserted(new) {
        left.by_ref()
            .take((h.pos - position) as usize)
            .for_each(drop);
        let tail = left.as_str();
        left.by_ref().take(h.del as usize).for_each(drop);
        let removed = &tail[..tail.len() - left.as_str().len()];
        position = h.pos + h.del;
        writeln!(out, "@@ {} @@\n-{removed:?}\n+{added:?}", h.pos).unwrap();
    }
    Ok(())
}
