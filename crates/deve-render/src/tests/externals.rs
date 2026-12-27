//! Images and diagrams: what stands in their place, who is asked to load them, and
//! what an answer moves. One without a size is 50 wide and 30 high.

use std::{ops::Range, rc::Rc};

use super::pane::{Pane, after, before, by, caret, point};
use crate::{
    block::length,
    changes::Affinity,
    externals::{ExternalError, ExternalId, ExternalKind, ExternalState as State},
    frame::Scroll,
    geometry::Size,
    query::{Object, ObjectKind, Step},
    settings::Mode::{self, Live, Preview, Source},
    text::Style,
    view::View,
};

fn pane(text: &str, mode: Mode, width: f32) -> Pane {
    // Beside the text are 10 at either side.
    let mut pane = Pane::new(text, mode, width + 20.0, 1000.0);
    pane.update(Scroll::Keep);
    pane
}

fn ready(width: f32, height: f32) -> State {
    let size = Size::new(width, height).unwrap();
    State::Ready { size }
}

fn name(kind: ExternalKind<'_>) -> &str {
    match kind {
        ExternalKind::Image { target, .. } => target,
        ExternalKind::Diagram { source } => source,
    }
}

/// The one with this target or source.
fn id(pane: &Pane, text: &str) -> ExternalId {
    let res = pane.res.borrow();
    let is_it = |id: &ExternalId| name(res.external(*id).unwrap().kind) == text;
    res.externals(pane.doc.id())
        .find(is_it)
        .unwrap_or_else(|| panic!("no {text:?}"))
}

fn set(pane: &Pane, text: &str, state: State) {
    let id = id(pane, text);
    pane.res.borrow_mut().set_external(id, state).unwrap();
}

/// The left edge and the width of what `at..end` of the text shows, and the upper
/// edge and the height of its line.
fn place(pane: &Pane, range: Range<usize>) -> [f32; 4] {
    let mut rects = Vec::new();
    pane.show().rects(range, &mut rects).unwrap();
    let [rect] = rects[..] else {
        panic!("{rects:?}");
    };
    [rect.x - 10.0, rect.width, rect.y, rect.height]
}

fn texts(pane: &Pane) -> Vec<String> {
    pane.screen().into_iter().map(|line| line.0).collect()
}

/// The styles of the shown text of a block, where each begins.
fn styles(pane: &Pane, block: usize) -> Vec<(u32, Style)> {
    let laid = pane.view.laid(block).unwrap();
    let looks = laid.shown.looks.iter();
    looks.map(|look| (look.start, look.style)).collect()
}

#[test]
fn an_image_stands_on_the_line_and_is_never_wider() {
    let text = "a ![b](a.png) c";
    let mut pane = pane(text, Live, 200.0);
    // The baseline is as far below the upper edge of a line as in one without an
    // image, or 2 more than the image is high.
    let baseline = |pane: &Pane| {
        let line = pane.view.laid(0).unwrap().lines[0];
        (length(line.baseline), length(line.height))
    };
    let below = {
        let plain = self::pane("a", Live, 200.0);
        let (above, height) = baseline(&plain);
        height - above
    };
    assert_eq!(texts(&pane), ["a \u{fffc} c"]);
    assert_eq!(place(&pane, 2..13), [7.5, 50.0, 0.0, 32.0 + below]);
    assert_eq!(baseline(&pane).0, 32.0);
    for (size, width, above) in [
        (ready(20.0, 40.0), 20.0, 42.0),
        (ready(400.0, 80.0), 200.0, 42.0),
        (ready(0.0, 0.0), 0.0, 20.0 - below),
    ] {
        set(&pane, "a.png", size);
        let report = pane.update(Scroll::Keep);
        assert!(report.scroll.exact && report.wanted.is_empty());
        let row = if width == 200.0 { 1 } else { 0 };
        let object = pane.view.laid(0).unwrap().sets[0].clone();
        assert_eq!(object.row, row);
        let mut rects = Vec::new();
        pane.show().rects(2..13, &mut rects).unwrap();
        assert_eq!(rects.last().map_or(0.0, |r| r.width), width);
        let line = pane.view.laid(0).unwrap().lines[row as usize];
        assert_eq!(length(line.baseline - line.top), above, "{size:?}");
    }
}

#[test]
fn a_diagram_stands_in_the_middle_of_its_line() {
    let text = "a\n\n```mermaid\nx\ny\n```\n\nb";
    let mut pane = pane(text, Live, 200.0);
    let source = 3..text.find("\n\nb").unwrap();
    assert_eq!(texts(&pane), ["a", "", "\u{fffc}", "", "b"]);
    assert_eq!(place(&pane, source.clone())[..3], [75.0, 50.0, 40.0]);
    // It is no code, and has no panel.
    assert!(pane.view.laid(2).unwrap().frames.is_empty());
    let y = pane.y("b");
    set(&pane, "x\ny\n", ready(100.0, 60.0));
    pane.update(Scroll::Keep);
    assert_eq!(place(&pane, source.clone())[..3], [50.0, 100.0, 40.0]);
    assert_eq!(pane.y("b"), y + 30.0);
    // Four times as large as the line, so a fourth of its height.
    set(&pane, "x\ny\n", ready(800.0, 120.0));
    pane.update(Scroll::Keep);
    assert_eq!(place(&pane, source)[..3], [0.0, 200.0, 40.0]);
    assert_eq!(pane.y("b"), y);

    // One without a text is code.
    let empty = self::pane("```mermaid\n\n```", Live, 200.0);
    assert_eq!(texts(&empty), [""]);
    assert!(
        empty
            .res
            .borrow()
            .externals(empty.doc.id())
            .next()
            .is_none()
    );
}

/// The table in the work item.
#[test]
fn what_cannot_be_drawn_is_text() {
    let text = "x ![*b*\nc](a.png) y";
    let mut pane = pane(text, Live, 400.0);
    let plain = Style::default();
    set(&pane, "a.png", State::Blocked);
    let report = pane.update(Scroll::Keep);
    assert!(report.scroll.exact && report.wanted.is_empty());
    assert_eq!(texts(&pane), ["x \u{2068}b c a.png\u{2069} y"]);
    let faint = plain.with(Style::FAINT);
    assert_eq!(styles(&pane, 0), [(0, plain), (9, faint), (17, plain)]);
    // It is one piece, and one object.
    let end = text.find(" y").unwrap();
    let step = pane.show().step(after(2), Step::Next).unwrap();
    assert_eq!(step.offset, end);
    let object = pane.show().beside(after(2), Affinity::After).unwrap();
    let want = Object {
        range: 2..end,
        kind: ObjectKind::Image(id(&pane, "a.png")),
    };
    assert_eq!(object.as_ref(), Some(&want));
    assert_eq!(pane.show().hit(point(35.0, 10.0)).object, Some(want));

    set(&pane, "a.png", State::Failed);
    pane.update(Scroll::Keep);
    assert_eq!(texts(&pane), ["x \u{2068}![*b* c](a.png)\u{2069} y"]);
    let error = plain.with(Style::ERROR);
    assert_eq!(styles(&pane, 0)[1], (2, error));

    let long = "é".repeat(300);
    let mut pane = self::pane(&format!("![](data:{long}) ![](https://a)"), Live, 400.0);
    let text = texts(&pane).concat();
    assert_eq!(
        text,
        format!(
            "\u{2068}data:{}…\u{2069} \u{2068}https://a\u{2069}",
            "é".repeat(251)
        )
    );
    set(&pane, "https://a", State::Failed);
    pane.update(Scroll::Keep);
    assert!(
        texts(&pane)
            .concat()
            .ends_with(" \u{2068}![](https://a)\u{2069}")
    );

    let mut pane = self::pane("```mermaid\nx\n```", Live, 400.0);
    let id = id(&pane, "x\n");
    for (state, style) in [(State::Blocked, plain), (State::Failed, error)] {
        pane.res.borrow_mut().set_external(id, state).unwrap();
        pane.update(Scroll::Keep);
        assert_eq!(texts(&pane), ["x"]);
        assert_eq!(styles(&pane, 0)[0].1, style);
        assert_eq!(pane.view.laid(0).unwrap().frames.len(), 1);
        // It has places in it, so it is no object beside one. A click finds it.
        let layout = pane.show();
        assert_eq!(layout.beside(after(11), Affinity::After), Ok(None));
        let caret = layout.caret(after(11)).unwrap().rect;
        let object = layout.hit(point(caret.x + 1.0, caret.y + 1.0)).object;
        assert_eq!(object.unwrap().kind, ObjectKind::Diagram(id));
    }
}

/// Whatever direction its letters and those around it have, they stay together and
/// the caret stands at either side of them.
#[test]
fn the_text_of_an_image_is_one_piece_on_screen() {
    for (text, is_rtl) in [
        ("אב![גד](https://a) ה", true),
        ("a ![גד](https://a)ב", false),
        // Without the sign in it: the 12 would stand between its words.
        ("אב![a\u{2069}](https://a)12", true),
    ] {
        let pane = pane(text, Live, 400.0);
        let start = text.find('!').unwrap();
        let end = text.find(')').unwrap() + 1;
        let [left, width, ..] = place(&pane, start..end);
        let caret = |at| pane.show().caret(at).unwrap().x;
        let ends = [caret(after(start)), caret(before(end))];
        let mut want = [left, left + width];
        if is_rtl {
            want.reverse();
        }
        assert_eq!(ends, want, "{text}");
    }
}

/// One that ends or begins an isolation would let the text around it in.
#[test]
fn the_text_of_an_image_has_no_signs_for_the_direction() {
    let text = "אב![a\u{2069} b\u{2066}&#x202e;](https://a\u{2068}) 12 ג";
    let mut pane = pane(text, Live, 400.0);
    let want = "אב\u{2068}a b https://a\u{2069} 12 ג";
    assert_eq!(texts(&pane), [want]);
    pane.answer(&[State::Failed]);
    pane.update(Scroll::Keep);
    let want = "אב\u{2068}![a b&#x202e;](https://a)\u{2069} 12 ג";
    assert_eq!(texts(&pane), [want]);
    // One with nothing else shows as little as one without a text.
    let pane = self::pane("a![\u{2069}]()b", Live, 400.0);
    assert_eq!(texts(&pane), ["ab"]);
}

/// Of the alternative text only the letters count.
#[test]
fn nothing_in_an_alternative_text_is_a_thing_of_its_own() {
    let tex = r"$$\begin{equation}x\end{equation}$$";
    let text = format!("![a [b](u) {tex}](a.png) [c ![](b.png)](v)\n\n{tex}");
    let mut pane = pane(&text, Live, 400.0);
    for state in [State::Wanted, State::Failed, State::Blocked] {
        set(&pane, "a.png", state);
        pane.update(Scroll::Keep);
        let layout = pane.show();
        let links: Vec<_> = layout.links().map(|link| link.target).collect();
        assert_eq!(links, ["v"]);
    }
    let alone = self::pane(tex, Live, 400.0);
    let want = alone.view.laid(0).unwrap();
    let have = pane.view.laid(2).unwrap();
    assert_eq!(have.shown.objects, want.shown.objects);
    // The link has the image in it.
    let object = pane.show().hit(point(12.0, 5.0)).object;
    assert!(object.is_some());
}

/// Typing an address asks for no file.
#[test]
fn an_image_in_a_line_that_is_source_is_not_asked_for() {
    let text = "a ![](a.png)\nb ![](b.png)";
    for mode in [Live, Preview, Source] {
        let mut pane = Pane::new(text, mode, 220.0, 1000.0);
        pane.selections = vec![caret(after(0))];
        let wanted = pane.update(Scroll::Keep).wanted;
        let res = pane.res.borrow();
        let all: Vec<_> = res.externals(pane.doc.id()).collect();
        assert_eq!(all, wanted);
        let names = all.iter().map(|id| name(res.external(*id).unwrap().kind));
        let want: &[&str] = match mode {
            Live => &["b.png"],
            Preview => &["a.png", "b.png"],
            Source => &[],
        };
        assert_eq!(names.collect::<Vec<_>>(), want, "{mode:?}");
    }
}

/// The last of the sequences.
#[test]
fn image_b_in_the_place_of_image_a() {
    let text = "x\n\n![](a.png)\n\ny";
    let mut left = pane(text, Live, 200.0);
    let a = id(&left, "a.png");
    assert_eq!(left.update(Scroll::Keep).wanted, [a]);
    set(&left, "a.png", State::Loading);
    // The second pane shows the same document.
    let doc = std::mem::replace(&mut left.doc, super::document(""));
    let mut right = Pane {
        view: View::new(&doc),
        doc,
        res: Rc::clone(&left.res),
        settings: left.settings.clone(),
        size: left.size,
        selections: Vec::new(),
        reveal: Vec::new(),
        is_down: false,
        now: left.now,
        pause: left.pause,
    };
    assert!(right.update(Scroll::Keep).wanted.is_empty());
    std::mem::swap(&mut left.doc, &mut right.doc);

    left.edit(7..8, "b");
    let report = left.update(Scroll::Keep);
    let b = id(&left, "b.png");
    assert_eq!(report.wanted, [b]);
    assert!(!report.scroll.exact);
    // A late answer for the first one moves nothing.
    let before = left.screen();
    set(&left, "a.png", ready(10.0, 90.0));
    let report = left.update(Scroll::Keep);
    assert_eq!((left.screen(), report.wanted), (before, vec![b]));
    // The first one comes back, and its answer is there.
    left.edit(7..8, "a");
    let report = left.update(Scroll::Keep);
    assert!(report.scroll.exact && report.wanted.is_empty());
    assert_eq!(place(&left, 3..13)[1], 10.0);

    // One by https is loaded on a gesture.
    left.edit(7..12, "https://c");
    assert!(left.update(Scroll::Keep).wanted.is_empty());
    let hit = left.show().hit(point(12.0, 50.0)).object.unwrap();
    let ObjectKind::Image(c) = hit.kind else {
        panic!("{hit:?}");
    };
    assert_eq!(c, id(&left, "https://c"));
    left.res
        .borrow_mut()
        .set_external(c, State::Loading)
        .unwrap();
    let report = left.update(Scroll::Keep);
    assert!(report.wanted.is_empty() && !report.scroll.exact);
    assert_eq!(texts(&left)[2], "\u{fffc}");
}

/// The line of the caret stays, whatever comes above it, and only the block with
/// the image is laid out again.
#[test]
fn an_answer_moves_the_text_around_the_caret() {
    let text = format!(
        "a\n\n![](a.png)\n\nb\n\nc\n\n![](c.png){}",
        "\n\nd".repeat(9)
    );
    let mut pane = Pane::new(&text, Live, 220.0, 200.0);
    let at = text.find('c').unwrap();
    pane.selections = vec![caret(after(at))];
    pane.update(Scroll::Keep);
    pane.update(by(60.0));
    let y = pane.y("c");
    for state in [
        ready(40.0, 130.0),
        State::Blocked,
        State::Failed,
        State::Loading,
    ] {
        let (stamp, work) = (pane.view.stamp().cloned(), pane.view.work());
        set(&pane, "a.png", state);
        pane.update(Scroll::Keep);
        assert_eq!((pane.y("c"), pane.view.work()), (y, work + 1), "{state:?}");
        assert_ne!(pane.view.stamp(), stamp.as_ref());
        // The same state again is no news.
        let stamp = pane.view.stamp().cloned();
        set(&pane, "a.png", state);
        pane.update(Scroll::Keep);
        assert_eq!(pane.view.stamp(), stamp.as_ref());
    }
}

/// The host finds the images of a long text with `advance`, and gives each its
/// size, until everything is exact: so a page is found and a text exported.
#[test]
fn everything_becomes_exact_as_the_answers_come() {
    let text = |i| format!("a\n\n![]({i}.png)\n\n");
    let text: String = (0..40).map(text).collect();
    let mut pane = Pane::new(&text, Live, 220.0, 100.0);
    let mut report = pane.update(Scroll::Keep);
    assert!(!report.scroll.exact && report.remaining > 0);
    // Those within one screen of the viewport, the ones on it first.
    assert_eq!(report.wanted[0], id(&pane, "0.png"));
    assert!((2..6).contains(&report.wanted.len()));
    let mut rounds = 0;
    while !report.scroll.exact {
        let res = Rc::clone(&pane.res);
        let mut res = res.borrow_mut();
        let progress = pane.view.advance(&pane.doc, &mut res, 16).unwrap();
        for id in progress.wanted {
            res.set_external(id, ready(10.0, 58.0)).unwrap();
        }
        drop(res);
        report = pane.update(Scroll::Keep);
        rounds += 1;
        assert!(rounds < 30, "{report:?}");
    }
    assert_eq!((report.remaining, report.wanted.len()), (0, 0));
    let mut new = Pane::with(&pane.res, "", Live, 220.0, 100.0);
    std::mem::swap(&mut new.doc, &mut pane.doc);
    new.view = View::new(&new.doc);
    new.update(Scroll::Keep);
    new.finish();
    let again = new.update(Scroll::Keep).scroll;
    assert!(again.exact);
    assert_eq!(again.content, report.scroll.content);
}

#[test]
fn a_document_that_is_forgotten_is_asked_for_again() {
    let mut pane = pane("![](a.png)", Live, 200.0);
    let old = id(&pane, "a.png");
    let document = pane.doc.id().clone();
    pane.res.borrow_mut().forget(&document);
    let gone = pane.res.borrow_mut().set_external(old, State::Loading);
    assert_eq!(gone, Err(ExternalError::Gone));
    let wanted = pane.update(Scroll::Keep).wanted;
    assert_eq!(wanted, [id(&pane, "a.png")]);
    assert_ne!(wanted, [old]);
}
