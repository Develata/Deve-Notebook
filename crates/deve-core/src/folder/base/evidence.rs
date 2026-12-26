//! Evidence from actual bytes and from the common visible character order.
use super::*;
use std::cell::OnceCell;

/// Only index a text when a long passage has to be looked up. Store byte
/// offsets, not copies of all the windows. A window may cut a scalar.
pub(super) struct Windows<'a> {
    text: &'a str,
    width: usize,
    offsets: OnceCell<Vec<u32>>,
}

impl<'a> Windows<'a> {
    pub(super) fn new(text: &'a str, width: usize) -> Self {
        Self {
            text,
            width,
            offsets: OnceCell::new(),
        }
    }

    fn has(&self, window: &[u8]) -> bool {
        if self.text.len() < self.width {
            return false;
        }
        let key = |i: u32| &self.text.as_bytes()[i as usize..][..self.width];
        let offsets = self.offsets.get_or_init(|| {
            let mut offsets: Vec<_> = (0..=(self.text.len() - self.width) as u32).collect();
            offsets.sort_unstable_by(|&i, &j| key(i).cmp(key(j)));
            offsets
        });
        offsets.binary_search_by(|&i| key(i).cmp(window)).is_ok()
    }

    pub(super) fn brings_back(&self, old: &Self, text: &str) -> bool {
        self.text.matches(text).count() > old.text.matches(text).count()
            || text
                .as_bytes()
                .windows(self.width)
                .any(|window| self.has(window) && !old.has(window))
    }

    pub(super) fn shares(&self, text: &str) -> bool {
        self.text.len() >= self.width
            && text
                .as_bytes()
                .windows(self.width)
                .any(|window| self.has(window))
    }
}

struct Gain<'a> {
    lo: u32,
    hi: u32,
    text: &'a str,
}

/// For an insertion, look between its nearest surviving neighbours.
/// Deletions in the meantime can put several gains in that interval.
pub(super) fn twice(script: &Script, draft: &str, main: &Text, delta: &[DiffRun]) -> bool {
    let mut chars = main.value.chars();
    let mut pos = 0;
    let mut gains = vec![];
    let mut open = None;
    for run in delta {
        if matches!(run, DiffRun::Same { .. }) {
            if let Some((lo, before)) = open.take() {
                let before: &str = before;
                gains.push(Gain {
                    lo,
                    hi: pos,
                    text: &before[..before.len() - chars.as_str().len()],
                });
            }
        } else {
            open.get_or_insert((pos, chars.as_str()));
        }
        match *run {
            DiffRun::Same { len } | DiffRun::New { len } => {
                chars.by_ref().take(len as usize).for_each(drop);
                if matches!(run, DiffRun::Same { .. }) {
                    pos += len;
                }
            }
            DiffRun::Lost { len, .. } => pos += len,
        }
    }
    if let Some((lo, before)) = open {
        gains.push(Gain {
            lo,
            hi: pos,
            text: before,
        });
    }
    for (h, _, text) in script.inserted(draft) {
        if text.is_empty() {
            continue;
        }
        let start = gains.partition_point(|g| g.hi < h.pos);
        let end = gains.partition_point(|g| g.lo <= h.pos + h.del);
        let came = &gains[start..end];
        if came.is_empty() {
            continue;
        }
        let joined;
        let other = if came.len() == 1 {
            came[0].text
        } else {
            joined = came.iter().map(|g| g.text).collect::<String>();
            &joined
        };
        if !other.is_empty() && (other.contains(text) || text.contains(other)) {
            return true;
        }
    }
    false
}

/// Fresh runs are the inserted bytes in the resulting document. If the
/// intervening old characters have all disappeared from MAIN, two insertions
/// can become neighbours.
pub(super) fn fresh(script: &Script, draft: &str, base: &Text, main: &Text) -> Vec<String> {
    let mut ids = base.ids();
    let mut pos = 0;
    let mut out: Vec<String> = vec![];
    let mut separated = true;
    for (h, _, text) in script.inserted(draft) {
        for id in ids.by_ref().take((h.pos - pos) as usize) {
            separated |= main.pos(id).is_some();
        }
        ids.by_ref().take(h.del as usize).for_each(drop);
        pos = h.pos + h.del;
        if !text.is_empty() {
            if separated {
                out.push(String::new());
            }
            out.last_mut().unwrap().push_str(text);
            separated = false;
        }
    }
    out
}
