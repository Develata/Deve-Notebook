use crate::{layout::*, math::*};
use std::{ops::Range, sync::Arc};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Hidden,
    Replacement,
    Transient,
    Decoded,
    Companion,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub source: Range<usize>,
    pub display: Range<usize>,
    pub kind: Kind,
}
#[derive(Debug, Default)]
pub struct Projection {
    pub pieces: Vec<Piece>,
    pub run: Inline,
    pub errors: usize,
    pub(crate) math_time: std::time::Duration,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Affinity {
    Before,
    After,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Hide,
    Decode(String),
    Math(Arc<str>, MathKind),
    Mark(String),
}
#[derive(Clone, Debug, PartialEq)]
pub struct Token(pub Range<usize>, pub Action);
impl Projection {
    pub fn push(&mut self, r: Range<usize>, s: &str, k: Kind) {
        let a = self.run.text.len();
        self.run.text.push_str(s);
        self.pieces.push(Piece {
            source: r,
            display: a..self.run.text.len(),
            kind: k,
        });
    }
    pub fn build(
        raw: &str,
        tokens: &[Token],
        math: &mut MathEngine,
        size: f32,
        width: f32,
    ) -> Self {
        let mut p = Self::default();
        let mut a = 0;
        for Token(r, t) in tokens {
            if r.start < a || raw.get(r.clone()).is_none() {
                continue;
            }
            if a < r.start {
                p.push(a..r.start, &raw[a..r.start], Kind::Text)
            }
            match t {
                Action::Hide => p.push(r.clone(), "", Kind::Hidden),
                Action::Decode(s) => p.push(r.clone(), s, Kind::Decoded),
                Action::Mark(s) => p.push(r.clone(), s, Kind::Transient),
                Action::Math(tex, k) => {
                    let t = std::time::Instant::now();
                    let result =
                        Object::measure(math, p.run.text.len(), tex.clone(), *k, size, width);
                    p.math_time += t.elapsed();
                    match result {
                        Ok(o) => {
                            p.run.objects.push(o);
                            p.push(r.clone(), "\u{fffc}", Kind::Replacement)
                        }
                        Err(_) => {
                            p.errors += 1;
                            p.push(r.clone(), &raw[r.clone()], Kind::Text)
                        }
                    }
                }
            }
            a = r.end;
        }
        if a < raw.len() || p.pieces.is_empty() {
            p.push(a..raw.len(), &raw[a..], Kind::Text)
        }
        p
    }
    pub fn map(&self, at: usize, forward: bool, bias: Affinity) -> Option<usize> {
        let candidates = self.pieces.iter().filter_map(|p| {
            if p.kind == Kind::Companion {
                return None;
            }
            let (a, b) = if forward {
                (&p.source, &p.display)
            } else {
                (&p.display, &p.source)
            };
            if at < a.start || at > a.end {
                return None;
            }
            Some(if p.kind == Kind::Text {
                b.start + (at - a.start)
            } else if !a.is_empty() && at == a.start {
                b.start
            } else if !a.is_empty() && at == a.end {
                b.end
            } else if bias == Affinity::Before {
                b.start
            } else {
                b.end
            })
        });
        match bias {
            Affinity::Before => candidates.min(),
            Affinity::After => candidates.max(),
        }
    }
    pub fn covered(&self, raw: &str) -> bool {
        let (mut a, mut b) = (0, 0);
        for p in &self.pieces {
            if p.source.start != a
                || p.display.start != b
                || raw.get(p.source.clone()).is_none()
                || self.run.text.get(p.display.clone()).is_none()
            {
                return false;
            }
            a = p.source.end;
            b = p.display.end;
        }
        (a, b) == (raw.len(), self.run.text.len())
    }
    pub fn interval(&self, c: &Cell) -> Range<usize> {
        let a = self.map(c.bytes.start, false, Affinity::After).unwrap_or(0);
        let b = self.map(c.bytes.end, false, Affinity::Before).unwrap_or(a);
        a.min(b)..a.max(b)
    }
}
pub fn intersects(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end && !a.is_empty() && !b.is_empty()
}
pub fn backspace_target(tokens: &[Token], at: usize) -> Option<Range<usize>> {
    tokens
        .iter()
        .find(|t| t.0.end == at && matches!(t.1, Action::Math(..)))
        .map(|t| t.0.clone())
}
#[derive(Debug, PartialEq)]
pub struct Hit {
    pub byte: usize,
    pub bias: Affinity,
    pub target: Kind,
}
impl Projection {
    pub fn hit(&self, l: &Line, x: f32) -> Hit {
        let d = l.hit(x);
        let cell = l
            .cells
            .iter()
            .find(|c| x - l.inset >= c.left && x - l.inset < c.right);
        let bias = if cell.is_some_and(|c| c.bytes.start == d) {
            Affinity::After
        } else {
            Affinity::Before
        };
        let piece = cell.and_then(|c| {
            self.pieces
                .iter()
                .find(|p| p.display.contains(&c.bytes.start))
        });
        Hit {
            byte: self.map(d, false, bias).unwrap_or_default(),
            bias,
            target: piece.map_or(Kind::Text, |p| p.kind),
        }
    }
    pub fn fragments<'a>(
        &'a self,
        l: &'a Line,
        origin: usize,
        source: Range<usize>,
    ) -> impl Iterator<Item = &'a Cell> {
        l.cells.iter().filter(move |c| {
            let r = self.interval(c);
            intersects(&(origin + r.start..origin + r.end), &source)
        })
    }
}
pub fn reveal(
    origin: usize,
    len: usize,
    active: usize,
    selection: &Range<usize>,
    review: Option<&Range<usize>>,
) -> bool {
    let r = origin..origin + len;
    (origin..=r.end).contains(&active)
        || intersects(&r, selection)
        || review.is_some_and(|d| intersects(&r, d))
}
