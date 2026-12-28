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

/// Tab state. The six neighbors describe the line, caret and selection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tab {
    /// Document ID.
    pub id: [u8; 32],
    /// Presentation.
    pub mode: Mode,
    /// Run and character number, never a byte position.
    pub names: [Option<([u8; 32], u32)>; 6],
    /// Selection direction.
    pub backward: bool,
}
/// Window contents without any text or platform geometry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    /// Sidebar visibility.
    pub sidebar: bool,
    /// Outline preference.
    pub pinned: bool,
    /// Expanded node IDs.
    pub folders: Vec<[u8; 32]>,
    /// Selected tab.
    pub front: Option<[u8; 32]>,
    /// Tab strip order.
    pub tabs: Vec<Tab>,
}
impl Tab {
    fn saved(id: Id, p: Place) -> Self {
        let (a, b, backward) = p.range.unwrap_or_default();
        Self {
            id: id.0,
            mode: p.mode,
            names: [
                p.line.before,
                p.line.after,
                p.caret.before,
                p.caret.after,
                a,
                b,
            ]
            .map(|n| n.map(|n| (n.run.0, n.offset))),
            backward,
        }
    }
    pub(super) fn place(&self) -> Place {
        let [before, after, c, d, a, b] = self.names.map(|n| {
            n.map(|(run, offset)| Name {
                run: deve_editor::RunId(run),
                offset,
            })
        });
        Place {
            mode: self.mode,
            line: Anchor { before, after },
            caret: Anchor {
                before: c,
                after: d,
            },
            range: (a.is_some() || b.is_some()).then_some((a, b, self.backward)),
        }
    }
}
impl Shell {
    /// Capture before starting a window close.
    pub fn workspace(&mut self) -> Workspace {
        let mut places = self.tabs.asleep.clone();
        for (id, o) in self
            .tabs
            .background
            .iter_mut()
            .map(|(id, o)| (*id, o))
            .chain(std::iter::once((self.doc, &mut self.active)))
        {
            if id != Id::ROOT {
                places.insert(id, o.restore.unwrap_or_else(|| Place::save(o)));
            }
        }
        Workspace {
            sidebar: self.side.visible,
            pinned: self.outline.pinned,
            folders: self.side.expanded.iter().map(|x| x.0).collect(),
            front: (self.doc != Id::ROOT).then_some(self.doc.0),
            tabs: self
                .tabs
                .order
                .iter()
                .filter_map(|id| Some(Tab::saved(*id, *places.get(id)?)))
                .collect(),
        }
    }
    /// Apply to a fresh repository whose front tab was opened at construction.
    pub fn restore_workspace(&mut self, w: &Workspace) {
        self.side.visible = w.sidebar;
        self.side.expanded = w.folders.iter().copied().map(Id).collect();
        self.outline.pinned = w.pinned;
        self.active.panel.pinned = w.pinned;
        self.tabs.restoring = true;
        self.tabs.order.clear();
        for t in &w.tabs {
            let id = Id(t.id);
            self.tabs.order.push(id);
            if id == self.doc {
                self.active.panel.mode = t.mode;
                self.active.restore = Some(t.place());
            } else {
                self.tabs.asleep.insert(id, t.place());
            }
        }
        if self.doc != Id::ROOT && !self.tabs.order.contains(&self.doc) {
            self.tabs.order.push(self.doc)
        }
        self.sync_ui()
    }
    /// Bring an already-open document forward, or add a tab.
    pub fn show_document(&mut self, id: Id) {
        if self.client.is_some() && !id.is_reserved() {
            self.open_tab(id, true);
            self.sync_ui()
        }
    }
}
