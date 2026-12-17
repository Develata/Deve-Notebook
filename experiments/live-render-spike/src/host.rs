//! Scalar positions stop at the host boundary. Internally only checked UTF-8 slices.
use ropey::Rope;
use std::ops::Range;
use unicode_segmentation::{GraphemeCursor, UnicodeSegmentation};
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub span: Range<u32>,
    pub insert: String,
}
pub trait Host {
    fn snapshot(&self) -> (u64, Rope);
    fn apply(&mut self, base: u64, e: &Edit) -> Option<u64>;
    fn authors(&self) -> Vec<(Range<u32>, u8)> {
        vec![]
    }
}
pub struct Memory(pub u64, pub Rope);
impl Host for Memory {
    fn snapshot(&self) -> (u64, Rope) {
        (self.0, self.1.clone())
    }
    fn apply(&mut self, base: u64, e: &Edit) -> Option<u64> {
        if base != self.0 || e.span.end > self.1.len_chars() as u32 || e.span.start > e.span.end {
            return None;
        }
        self.1.remove(e.span.start as usize..e.span.end as usize);
        self.1.insert(e.span.start as usize, &e.insert);
        self.0 += 1;
        Some(self.0)
    }
    fn authors(&self) -> Vec<(Range<u32>, u8)> {
        let n = self.1.len_chars() as u32;
        vec![(0..n / 2, 1), (n / 2..n, 2)]
    }
}
pub struct Refuse(pub Memory);
impl Host for Refuse {
    fn snapshot(&self) -> (u64, Rope) {
        self.0.snapshot()
    }
    fn apply(&mut self, _: u64, _: &Edit) -> Option<u64> {
        None
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub active: usize,
}
impl Selection {
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.active)..self.anchor.max(self.active)
    }
    pub fn at(at: usize) -> Self {
        Self {
            anchor: at,
            active: at,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    pub doc: u64,
    pub base: u64,
    pub id: u64,
}
#[derive(Debug, Clone)]
pub struct Mark {
    pub ticket: Ticket,
    pub target: Selection,
    pub text: String,
    pub cursor: Option<Range<usize>>,
}
pub struct Text {
    host: Box<dyn Host>,
    pub doc: u64,
    pub rev: u64,
    pub rope: Rope,
    pub raw: String,
    pub sel: Selection,
    pub mark: Option<Mark>,
    serial: u64,
    // Old UTF-8 span and new end, including undo and IME commits.
    pub(crate) splice: (Range<usize>, usize),
    pub refused: Option<Edit>,
    undo: Vec<(Range<usize>, String)>,
}
pub fn utf16_byte(text: &str, n: usize) -> Option<usize> {
    let mut left = n;
    for (i, c) in text.char_indices() {
        if left == 0 {
            return legal(text, i).then_some(i);
        }
        left = left.checked_sub(c.len_utf16())?;
    }
    (left == 0).then_some(text.len())
}
pub fn legal(text: &str, i: usize) -> bool {
    text.is_char_boundary(i)
        && GraphemeCursor::new(i, text.len(), true).is_boundary(text, 0) == Ok(true)
}

// A splice can join graphemes across its end. Advance the resulting caret,
// but keep the exact scalar splice for undo.
pub(crate) fn boundary_after(text: &str, i: usize) -> usize {
    if legal(text, i) {
        return i;
    }
    GraphemeCursor::new(i, text.len(), true)
        .next_boundary(text, 0)
        .expect("complete UTF-8 input")
        .unwrap_or(text.len())
}
impl Text {
    pub fn new(doc: u64, host: Box<dyn Host>) -> Self {
        let (rev, rope) = host.snapshot();
        Self {
            doc,
            host,
            rev,
            raw: rope.to_string(),
            rope,
            sel: Selection::default(),
            mark: None,
            serial: 0,
            splice: (0..0, 0),
            refused: None,
            undo: vec![],
        }
    }
    pub fn authors(&self) -> Vec<(Range<usize>, u8)> {
        self.host
            .authors()
            .into_iter()
            .map(|(r, id)| {
                (
                    self.rope.char_to_byte(r.start as usize)
                        ..self.rope.char_to_byte(r.end as usize),
                    id,
                )
            })
            .collect()
    }
    pub fn select(&mut self, s: Selection) -> bool {
        if !legal(&self.raw, s.active) || !legal(&self.raw, s.anchor) {
            return false;
        }
        self.sel = s;
        true
    }
    pub fn preedit(&mut self, text: &str, cursor: Option<Range<usize>>) -> Option<Ticket> {
        if let Some(r) = &cursor
            && (r.start > r.end || !legal(text, r.start) || !legal(text, r.end))
        {
            return None;
        }
        if self.mark.is_none() {
            if text.is_empty() {
                return None;
            }
            self.serial += 1;
            self.mark = Some(Mark {
                ticket: Ticket {
                    doc: self.doc,
                    base: self.rev,
                    id: self.serial,
                },
                target: self.sel,
                text: String::new(),
                cursor: None,
            });
        }
        let m = self.mark.as_mut()?;
        m.text = text.into();
        m.cursor = cursor;
        Some(m.ticket)
    }
    pub fn cancel(&mut self) {
        if let Some(m) = self.mark.take() {
            self.sel = m.target
        }
    }
    pub fn commit(&mut self, t: Ticket, s: &str) -> bool {
        if t.base != self.rev || self.mark.as_ref().is_none_or(|m| m.ticket != t) {
            return false;
        }
        self.cancel();
        self.replace(s)
    }
    pub fn replace(&mut self, s: &str) -> bool {
        if self.mark.is_some() {
            return false;
        }
        let r = self.sel.range();
        let span = self.rope.byte_to_char(r.start) as u32..self.rope.byte_to_char(r.end) as u32;
        let e = Edit {
            span: span.clone(),
            insert: s.into(),
        };
        let Some(next) = self.host.apply(self.rev, &e) else {
            self.refused = Some(e);
            return false;
        };
        let at = r.start + s.len();
        self.undo.push((r.start..at, self.raw[r.clone()].into()));
        self.rope.remove(span.start as usize..span.end as usize);
        self.rope.insert(span.start as usize, s);
        self.splice = (r.clone(), at);
        self.raw.replace_range(r, s);
        self.rev = next;
        self.sel = Selection::at(boundary_after(&self.raw, at));
        self.refused = None;
        true
    }
    pub fn undo(&mut self) -> bool {
        self.cancel();
        let Some((r, s)) = self.undo.pop() else {
            return false;
        };
        let old = self.sel;
        self.sel = Selection {
            anchor: r.start,
            active: r.end,
        };
        if self.replace(&s) {
            self.undo.pop();
            true
        } else {
            self.sel = old;
            self.undo.push((r, s));
            false
        }
    }
    pub fn step(&self, right: bool) -> usize {
        let a = self.sel.active;
        if right {
            self.raw[a..]
                .graphemes(true)
                .next()
                .map_or(a, |g| a + g.len())
        } else {
            self.raw[..a]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        }
    }
}
