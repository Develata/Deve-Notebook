use super::*;
use crate::field::{Field, bytes, units};
use crate::{Answer, Call};

pub(super) struct Line {
    pub(super) doc: Document,
    pub(super) page: Page,
    start: usize,
    control: Option<(Field, Rect)>,
    pub(super) ink: Vec<Rect>,
}

fn pos(offset: usize) -> Pos {
    Pos {
        offset,
        affinity: Affinity::After,
    }
}

impl Panel {
    pub(crate) fn overlay(&mut self, field: Option<&Field>, origin: Option<Rect>) {
        self.place_line(field, origin, false)
    }
    pub(crate) fn place_line(&mut self, field: Option<&Field>, origin: Option<Rect>, tree: bool) {
        let pane = self.layers[0].frame.unwrap();

        if tree
            && let Some((old, at)) = self.line.as_ref().and_then(|l| l.control.as_ref())
            && Some(old) == field
            && Some(*at) == origin
        {
            return;
        }
        let width = if tree {
            origin.map_or(244., |r| r.width)
        } else {
            pane.width
        };
        if let Some(old) = self.line.take() {
            self.resources.borrow_mut().forget(old.doc.id());
        }
        self.layers[4].place(None);
        if let (Some(f), Some(at)) = (field, origin) {
            // Bound layout even when a whole paste arrives as preedit. Keep
            // the caret on the first line, dropping a prefix if necessary.
            let mut start = f.text.ceil_char_boundary(f.head.saturating_sub(4096));
            let end = f
                .text
                .floor_char_boundary((f.head + 4096).min(f.text.len()));
            for _ in 0..15 {
                let (doc, mut page) = label(
                    self.theme,
                    f.text[start..end].to_owned(),
                    width,
                    &mut self.resources.borrow_mut(),
                );
                let layout = page.layout(&doc);
                let Some(c) = layout
                    .caret(pos(f.head - start))
                    .ok()
                    .map(|c| c.rect)
                    .filter(|r| r.y < BAR && r.x < width)
                else {
                    self.resources.borrow_mut().forget(doc.id());
                    if start == f.head {
                        break;
                    }
                    start = f.text.ceil_char_boundary((start + f.head).div_ceil(2));
                    continue;
                };
                let mut ink = vec![Rect { width: 1., ..c }];
                let rects = |r: std::ops::Range<usize>| {
                    let mut v = vec![];
                    let _ = layout.rects(
                        r.start.clamp(start, end) - start..r.end.clamp(start, end) - start,
                        &mut v,
                    );
                    v
                };
                if let Some(mark) = f.marked() {
                    for r in rects(mark) {
                        ink.push(Rect {
                            y: (r.y + r.height).min(BAR - 1.),
                            height: 1.,
                            ..r
                        });
                    }
                }
                let w = layout.lines().next().map_or(0., |l| l.rect.width);
                let w = (w.max(c.x) + 24.).clamp(40., width);
                page.highlight = rects(f.selection());
                self.line = Some(Line {
                    doc,
                    page,
                    start,
                    control: tree.then(|| (f.clone(), at)),
                    ink,
                });
                self.layers[4].place(Some(Rect {
                    x: if tree {
                        at.x
                    } else {
                        at.x.clamp(pane.x, pane.x + width - w)
                    },
                    y: if tree {
                        at.y
                    } else {
                        at.y.clamp(TOP, TOP + pane.height - BAR)
                    },
                    width: if tree { width } else { w },
                    height: BAR,
                }));
                self.layers[4].mark();
                break;
            }
        }
    }
    pub(crate) fn refusal_line(&mut self, refused: Option<String>) {
        if self.refusal.as_ref().map(|(d, _)| d.text()) != refused.as_deref() {
            if let Some((d, _)) = self.refusal.take() {
                self.resources.borrow_mut().forget(d.id());
            }
            self.refusal = refused.map(|s| {
                label(
                    self.theme,
                    s,
                    self.size.width(),
                    &mut self.resources.borrow_mut(),
                )
            });
            self.layers[5].mark();
        }
        self.layers[5].place(self.refusal.as_ref().map(|_| Rect {
            x: self.left(),
            y: self.size.height() - BAR * 2.,
            width: self.size.width() - self.left(),
            height: BAR,
        }));
    }

    pub(crate) fn start(&self, doc: &Document) -> Option<Rect> {
        let s = self.selection?;
        let at = if s.anchor.offset < s.head.offset {
            s.anchor
        } else {
            s.head
        };
        let mut r = self.body.as_ref()?.layout(doc).caret(at).ok()?.rect;
        // Leave the selected source visible. Flip above on the last row.
        let pane = self.layers[0].frame?;
        r.x += pane.x;
        r.y += TOP
            + if r.y + r.height + BAR <= pane.height {
                r.height
            } else {
                -BAR
            };
        Some(r)
    }
    pub(crate) fn hit(&self, doc: &Document, x: f32, y: f32) -> Option<(usize, bool)> {
        let pane = self.layers[0].frame?;
        if y < TOP || y >= TOP + pane.height {
            return None;
        }
        let x = x - pane.x;
        let right = self.mode == ModeChoice::Split && x >= pane.width;
        let p = Point::new(if right { x - pane.width } else { x }, y - TOP)?;
        Some((
            if right { &self.right } else { &self.body }
                .as_ref()?
                .layout(doc)
                .hit(p)
                .at
                .offset,
            right,
        ))
    }
    pub(crate) fn inside(&self, x: f32, y: f32) -> bool {
        self.layers[4]
            .frame
            .is_some_and(|r| x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    }
    pub(crate) fn geometry(&self, f: &Field, call: &Call) -> Option<Answer> {
        let line = self.line.as_ref()?;
        let layout = line.page.layout(&line.doc);
        let frame = self.layers[4].frame?;
        match call {
            Call::Rect(range) => {
                let r = match range {
                    Some(r) => bytes(&f.text, r.clone(), true)?,
                    None => f.head..f.head,
                };
                let mut rect = layout
                    .caret(pos(r.start.checked_sub(line.start)?))
                    .ok()?
                    .rect;
                if r.end > r.start {
                    let mut v = vec![];
                    layout
                        .rects(r.start - line.start..r.end - line.start, &mut v)
                        .ok()?;
                    if let Some(first) = v.first() {
                        rect = *first;
                    }
                }
                if rect.y >= BAR {
                    return None;
                }
                rect.x += frame.x;
                rect.y += frame.y;
                Some(Answer::Rect(rect, Some(units(&f.text, r))))
            }
            Call::At(x, y) if self.inside(*x, *y) => {
                let at = layout.hit(Point::new(x - frame.x, y - frame.y)?).at.offset + line.start;
                Some(Answer::Index(units(&f.text, 0..at).end))
            }
            _ => None,
        }
    }
}
