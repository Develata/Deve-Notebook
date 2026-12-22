//! Live text for a watched view, derived from the replica's reporting sink.

use crate::{DocumentPage, TextChange, TextRun};
use deve_ledger::store::TextView;
use ropey::Rope;

pub(crate) struct Viewer {
    text: Rope,
    runs: Vec<TextRun>,
}

impl Viewer {
    pub(crate) fn from_view(view: &TextView, available: u64) -> Option<Self> {
        let mut runs: Vec<TextRun> = Vec::new();
        let mut text = String::new();
        for (op, offset, len) in view.visible_runs() {
            let (author, chars) = view.text_of(op, offset, len).expect("visible run");
            text.extend(chars);
            if let Some(prior) = runs.last_mut()
                && prior.op == op
                && prior.offset + prior.len == offset
            {
                prior.len += len;
            } else {
                runs.push(TextRun {
                    op,
                    offset,
                    len,
                    author,
                });
            }
            if Self::estimate(text.len(), runs.capacity()) > available {
                return None;
            }
        }
        (Self::estimate(text.len(), runs.capacity()) <= available).then(|| Self {
            text: Rope::from_str(&text),
            runs,
        })
    }

    pub(crate) fn charge(&self) -> u64 {
        Self::estimate(self.text.len_bytes(), self.runs.capacity())
    }

    fn estimate(bytes: usize, capacity: usize) -> u64 {
        let bytes = bytes as u64;
        // Estimate the rope's tree overhead plus the run allocation.
        bytes
            .saturating_add(bytes.div_ceil(1024).max(1).saturating_mul(128))
            .saturating_add((capacity as u64).saturating_mul(size_of::<TextRun>() as u64))
    }

    pub(crate) fn apply(&mut self, edits: &[TextChange]) {
        for edit in edits {
            match edit {
                TextChange::Insert { pos, run, text } => {
                    let pos = *pos as usize;
                    let at = self.split(pos);
                    self.text.insert(pos, text);
                    self.runs.insert(at, *run);
                    let joined_left = self.join(at);
                    self.join(if joined_left { at } else { at + 1 });
                }
                TextChange::Delete { pos, len } => {
                    let pos = *pos as usize;
                    let end = pos + *len as usize;
                    let first = self.split(pos);
                    let last = self.split(end);
                    self.text.remove(pos..end);
                    self.runs.drain(first..last);
                    self.join(first);
                }
            }
        }
    }

    fn split(&mut self, mut pos: usize) -> usize {
        if pos == self.text.len_chars() {
            return self.runs.len();
        }
        for (index, run) in self.runs.iter_mut().enumerate() {
            if pos == 0 {
                return index;
            }
            if pos < run.len as usize {
                let TextRun {
                    op,
                    offset,
                    len,
                    author,
                } = *run;
                run.len = pos as u32;
                self.runs.insert(
                    index + 1,
                    TextRun {
                        op,
                        offset: offset + pos as u32,
                        len: len - pos as u32,
                        author,
                    },
                );
                return index + 1;
            }
            pos -= run.len as usize;
        }
        unreachable!("reporting positions are in the visible view")
    }

    fn join(&mut self, right: usize) -> bool {
        if right != 0
            && let Some(&b) = self.runs.get(right)
        {
            let a = &mut self.runs[right - 1];
            if a.op == b.op && a.author == b.author && a.offset + a.len == b.offset {
                a.len += b.len;
                self.runs.remove(right);
                return true;
            }
        }
        false
    }

    pub(crate) fn page(&self, start: usize, limit: usize) -> Option<(DocumentPage, Option<usize>)> {
        let end = start.saturating_add(limit).min(self.text.len_chars());
        let slice = self.text.get_slice(start..end)?;
        let mut runs = Vec::new();
        let mut pos = 0;
        for &run in &self.runs {
            let run_end = pos + run.len as usize;
            let low = pos.max(start);
            let high = run_end.min(end);
            if low < high {
                runs.push(TextRun {
                    offset: run.offset + (low - pos) as u32,
                    len: (high - low) as u32,
                    ..run
                });
            }
            if run_end >= end {
                break;
            }
            pos = run_end;
        }
        let text = slice.to_string();
        let next = (end < self.text.len_chars()).then_some(end);
        Some((DocumentPage { text, runs }, next))
    }
}
