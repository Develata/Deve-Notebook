//! Source names survive a new editor and a different revision.
use super::*;
use deve_editor::{Name, Names, Pos, Selection};
use deve_render::{Affinity, Align};

#[derive(Default, Clone, Copy)]
struct Anchor {
    before: Option<Name>,
    after: Option<Name>,
}
fn name(names: &Names, mut at: u32) -> Option<Name> {
    for r in names.runs() {
        if at < r.len() {
            let mut n = r.first();
            n.offset += at;
            return Some(n);
        }
        at -= r.len()
    }
    None
}
fn locate(names: &Names, n: Name) -> Option<u32> {
    let mut at = 0;
    for r in names.runs() {
        let a = r.first();
        if a.run == n.run && (a.offset..a.offset + r.len()).contains(&n.offset) {
            return Some(at + (n.offset - a.offset));
        }
        at += r.len()
    }
    None
}
impl Anchor {
    fn at(names: &Names, p: Pos) -> Self {
        Self {
            before: p.0.checked_sub(1).and_then(|x| name(names, x)),
            after: name(names, p.0),
        }
    }
    fn find(self, names: &Names) -> Option<Pos> {
        self.after
            .and_then(|n| locate(names, n))
            .or_else(|| locate(names, self.before?).map(|p| p + 1))
            .map(Pos)
    }
}
#[derive(Default, Clone, Copy)]
pub(super) struct Place {
    pub mode: Mode,
    line: Anchor,
    caret: Anchor,
    range: Option<(Option<Name>, Option<Name>, bool)>,
}
impl Place {
    pub fn save(o: &mut Opening) -> Self {
        let top = frame(&mut o.editor).and_then(|d| o.panel.top(d));
        let Some(e) = &o.editor else {
            return Self {
                mode: o.panel.mode,
                ..Self::default()
            };
        };
        let names = e.confirmed().names();
        let sel = e.selection();
        let first = top
            .and_then(|b| e.view().pos_of(deve_editor::Byte(b)).ok())
            .unwrap_or(Pos(0));
        Self {
            mode: o.panel.mode,
            line: Anchor::at(names, first),
            caret: Anchor::at(names, sel.head),
            range: (!sel.is_empty()).then(|| {
                (
                    name(names, sel.start().0),
                    name(names, sel.end().0 - 1),
                    sel.anchor > sel.head,
                )
            }),
        }
    }
    pub fn restore(self, e: &mut Editor, now: u64) -> Scroll {
        let names = e.confirmed().names();
        let top = self.line.find(names).unwrap_or(Pos(0));
        let selection = if let Some((a, b, back)) = self.range {
            match (
                a.and_then(|n| locate(names, n)),
                b.and_then(|n| locate(names, n)),
            ) {
                (Some(start), Some(end)) if start <= end => {
                    let (a, b) = (Pos(start), Pos(end + 1));
                    if back {
                        Selection { anchor: b, head: a }
                    } else {
                        Selection { anchor: a, head: b }
                    }
                }
                (Some(p), _) => Selection::caret(Pos(p)),
                (_, Some(p)) => Selection::caret(Pos(p + 1)),
                _ => Selection::caret(top),
            }
        } else {
            Selection::caret(self.caret.find(names).unwrap_or(top))
        };
        let at = deve_render::Pos {
            offset: e.view().byte_of(top).unwrap().0,
            affinity: Affinity::After,
        };
        e.select(now, selection);
        Scroll::To {
            at,
            align: Align::Start,
        }
    }
}
