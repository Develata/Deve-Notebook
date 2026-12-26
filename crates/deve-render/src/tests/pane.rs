//! A document with a view of it, as a host has them, and texts to look at.

use std::{cell::RefCell, rc::Rc};

use proptest::prelude::*;

use super::{document, font, settings};
use crate::{
    changes::{Affinity, Pos},
    document::{Document, Edit, TextRevision},
    externals::ExternalState,
    frame::{Input, Millis, Report, Scroll, Selection},
    geometry::{Delta, Point, Rect, Size},
    query::Layout,
    resources::{Limits, Resources},
    settings::{Mode, Settings},
    source::tests::any_text,
    view::View,
};

pub(super) fn resources() -> Resources {
    Resources::new(
        font::fonts(),
        Limits {
            formulas: 1 << 20,
            glyphs: 1 << 20,
        },
    )
    .unwrap()
}

pub(super) fn before(offset: usize) -> Pos {
    let affinity = Affinity::Before;
    Pos { offset, affinity }
}

pub(super) fn after(offset: usize) -> Pos {
    let affinity = Affinity::After;
    Pos { offset, affinity }
}

pub(super) fn caret(head: Pos) -> Selection {
    Selection { anchor: head, head }
}

pub(super) fn point(x: f32, y: f32) -> Point {
    Point::new(x, y).unwrap()
}

/// Down, if it is positive.
pub(super) fn by(y: f32) -> Scroll {
    Scroll::By(Delta::new(0.0, y).unwrap())
}

/// The text area is 20 narrower than the viewport, and at most 400 wide.
pub(super) struct Pane {
    pub doc: Document,
    pub res: Rc<RefCell<Resources>>,
    pub view: View,
    pub settings: Settings,
    pub size: Size,
    pub selections: Vec<Selection>,
    pub reveal: Vec<std::ops::Range<usize>>,
    pub is_down: bool,
    pub now: Millis,
    /// The time from one update to the next.
    pub pause: u64,
}

impl Pane {
    pub fn new(text: &str, mode: Mode, width: f32, height: f32) -> Self {
        Self::with(
            &Rc::new(RefCell::new(resources())),
            text,
            mode,
            width,
            height,
        )
    }

    /// One that shares its resources with others.
    pub fn with(
        res: &Rc<RefCell<Resources>>,
        text: &str,
        mode: Mode,
        width: f32,
        height: f32,
    ) -> Self {
        let doc = document(text);
        Self {
            view: View::new(&doc),
            doc,
            res: Rc::clone(res),
            settings: settings(mode),
            size: Size::new(width, height).unwrap(),
            selections: Vec::new(),
            reveal: Vec::new(),
            is_down: false,
            now: Millis(0),
            pause: 1_000,
        }
    }

    pub fn update(&mut self, scroll: Scroll) -> Report {
        self.now.0 += self.pause;
        let input = Input {
            now: self.now,
            revision: self.doc.revision(),
            settings: &self.settings,
            viewport: self.size,
            scroll,
            selections: &self.selections,
            pointer_down: self.is_down,
            reveal: &self.reveal,
        };
        let res = &mut self.res.borrow_mut();
        self.view.update(&self.doc, res, &input).unwrap()
    }

    pub fn show(&self) -> Layout<'_> {
        let stamp = self.view.stamp().unwrap();
        self.view.layout(&self.doc, stamp).unwrap()
    }

    /// Replaces `range`, and moves the selections along.
    pub fn edit(&mut self, range: std::ops::Range<usize>, text: &str) {
        let from = self.doc.revision();
        let to = TextRevision(from.0 + 1);
        self.doc.edit(from, to, &[Edit { range, text }]).unwrap();
        for selection in &mut self.selections {
            for at in [&mut selection.anchor, &mut selection.head] {
                *at = self.doc.map(from, *at).unwrap();
            }
        }
        for range in &mut self.reveal {
            let map = |at| self.doc.map(from, at).unwrap().offset;
            let start = map(after(range.start));
            *range = start..map(before(range.end)).max(start);
        }
    }

    /// Selects and reveals parts of the text.
    pub fn touch(&mut self, touches: &Touches) {
        let text = self.doc.text();
        let ranges = touches.iter().map(|(start, long)| {
            let end = (start + long).min(0.9999);
            offset(text, *start)..offset(text, end)
        });
        let mut ranges: Vec<_> = ranges.collect();
        self.reveal = ranges.split_off(ranges.len().min(1));
        let selection = |r: std::ops::Range<usize>| Selection {
            anchor: after(r.end),
            head: after(r.start),
        };
        self.selections = ranges.into_iter().map(selection).collect();
    }

    /// Gives the images and diagrams these states, as far as each may have its own.
    /// How many there are.
    pub fn answer(&mut self, states: &[ExternalState]) -> usize {
        let mut res = self.res.borrow_mut();
        let all: Vec<_> = res.externals(self.doc.id()).collect();
        for (id, state) in all.iter().zip(states.iter().cycle()) {
            let _ = res.set_external(*id, *state);
        }
        all.len()
    }

    /// Lays out everything, so that no height is an estimate.
    pub fn finish(&mut self) {
        let res = &mut self.res.borrow_mut();
        let left = self.view.advance(&self.doc, res, usize::MAX).unwrap();
        assert_eq!((left.remaining, left.unread), (0, 0));
    }

    /// The lines on screen: what they show, and where.
    pub fn screen(&self) -> Vec<(String, Rect)> {
        let lines = self.show().lines();
        lines.map(|l| (l.text.to_owned(), l.rect)).collect()
    }

    /// The upper edge of the line that shows `text`.
    pub fn y(&self, text: &str) -> f32 {
        let lines = self.screen();
        let line = lines.iter().find(|l| l.0 == text);
        line.unwrap_or_else(|| panic!("{text:?} is not in {lines:?}"))
            .1
            .y
    }
}

/// Parts of a text, each by its start and its length.
pub(super) type Touches = Vec<(f64, f64)>;

/// The first one is a selection. Half of them have no length.
pub(super) fn any_touches() -> impl Strategy<Value = Touches> {
    let long = prop_oneof![Just(0.0), 0.0..0.2f64, 0.0..1.0f64];
    prop::collection::vec((0.0..1.0f64, long), 0..4)
}

/// How far a host can be with an image.
pub(super) fn any_state() -> impl Strategy<Value = ExternalState> {
    let size = (0.0..120.0f32, 0.0..60.0f32);
    prop_oneof![
        1 => Just(ExternalState::Wanted),
        1 => Just(ExternalState::Loading),
        1 => Just(ExternalState::Failed),
        1 => Just(ExternalState::Blocked),
        4 => size.prop_map(|(w, h)| ExternalState::Ready {
            size: Size::new(w, h).unwrap()
        }),
    ]
}

/// The place in a text at a part of it.
pub(super) fn offset(text: &str, part: f64) -> usize {
    text.floor_char_boundary((part * (text.len() + 1) as f64) as usize)
}

/// Texts of up to `pieces` pieces, with what layout can get wrong beside what
/// reading can.
pub(super) fn any_page(pieces: usize) -> impl Strategy<Value = String> {
    let more = [
        "word words wordless ",
        "אבג",
        "א ב, ",
        "12 ",
        "ffi",
        "e\u{301}",
        "\u{301}",
        "&fjlig;",
        "&NotEqualTilde;",
        "$x^2$",
        "$\\frac{a}{b}$",
        "$\\href{u}{x}+\\href{v}{y}$",
        "$$\\frac{a}{b}$$",
        "$$\\begin{equation}a\\label{a}\\end{equation}$$",
        "\n\n$$x\\tag{T}\\label{b}$$\n\n",
        "$\\eqref{a}$",
        "$\\ref{b}+\\ref{a}$",
        "\n\n$$\nx\n$$\n\n",
        "[a **b** c](u)",
        "[ab אבג cd](v)",
        "[^n]",
        "\n\n# H ",
        "\n\n",
        "\n\n",
        "\n",
        "- [x] ",
        "\n\n***\n\n",
        "\n\n| a | b |\n|:-:|--|\n| c |\n",
        "\n\n|a $\\frac{a}{b}$ words|x|\n|-|-:|\n||`b\\|c`|d|\n|e<br>f| |\n",
        "\n> |*a* wordless|אב|$$x$$|\n> |:-|---|:-:|\n> | d | e",
        "|",
        "![b *c*](a.png)",
        "[![b](b.png) c](u)",
        "![a $x$ [b](c)](https://a)",
        "![](#a)",
        "\n\n```mermaid\na\n```\n\n",
        "\n- ```mermaid\n  b\n  c\n  ```\n",
        "\n\n|![](a.png)|![c](c.png) d|\n|-|-|\n",
        "\u{fffc}",
        "一二三四五。",
    ];
    let more = prop::sample::select(more.to_vec()).prop_map(str::to_owned);
    let piece = prop_oneof![3 => more, 1 => any_text()];
    prop::collection::vec(piece, 0..pieces).prop_map(|v| v.concat())
}
