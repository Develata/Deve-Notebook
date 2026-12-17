use live_render_spike::{editor::*, host::*, mapping::Affinity};
use std::time::{Duration, Instant};

#[test]
fn decoded_table_separators() {
    for cell in ["א&#10;x", "x&#10;א", "א&#13;x", "א\u{2029}x", "א&#x85;x"] {
        let raw = format!("top\n\n| h | k |\n|---|---|\n| {cell} | y |\n");
        let e = Editor::new(&raw, true, 0);
        let table = e.slots.iter().find(|s| !s.block.rows.is_empty()).unwrap();
        let g = table.geo.as_ref().unwrap();
        assert_eq!((g.projection.errors, g.rows[1].columns), (0, 2));
        assert!(g.rows[1].lines.iter().flat_map(|l| &l.cells).any(|c| c.rtl));
    }
}

#[test]
fn separators_before_combining_marks() {
    for sep in ['\u{85}', '\u{2029}', '\u{1e}', '\u{1c}', '\u{1d}', '\u{5}'] {
        let raw = format!("top\n\nx{sep}\u{301}y");
        let mut e = Editor::new(&raw, true, 0);
        let at = raw.find('\u{301}').unwrap();
        e.handle(Input::Select(Selection::at(at)));
        assert_eq!(e.text.sel.active, at);
        let caret = e.caret().unwrap();
        assert!(caret.x.is_finite() && caret.x > 60. && caret.h > 0.);
        assert_eq!(e.text.raw, raw);
    }
}

#[test]
fn reject_grapheme_interiors() {
    let raw = "top\n\nae\u{301}b 👩‍💻 z";
    let mut e = Editor::new(raw, true, 0);
    for cluster in ["e\u{301}", "👩‍💻"] {
        let start = raw.find(cluster).unwrap();
        let end = start + cluster.len();
        e.handle(Input::Select(Selection::at(start)));
        let r = e.caret().unwrap();
        for (i, _) in cluster.char_indices().skip(1) {
            let at = start + i;
            assert!(!e.text.select(Selection::at(at)));
            assert!(!e.text.select(Selection {
                anchor: at,
                active: end
            }));
            e.handle(Input::Select(Selection::at(at)));
            assert_eq!(e.text.sel, Selection::at(start));
            let c = e.caret().unwrap();
            assert_eq!((r.x, r.y, r.h), (c.x, c.y, c.h));
        }
        e.handle(Input::Arrow(true));
        assert_eq!(e.text.sel, Selection::at(end));
        let z = e.caret().unwrap();
        assert_eq!((r.y, r.h), (z.y, z.h));
        assert!(z.x > r.x);
        for (x, at) in [(r.x + 0.1, start), (z.x - 0.1, end)] {
            assert_eq!(e.hit(x, r.y + r.h / 2.).unwrap().byte, at);
        }
    }
}

fn top(e: &Editor) -> (usize, f32) {
    let f = e.visible.first().unwrap();
    let s = &e.slots[f.block];
    let g = s.geo.as_ref().unwrap();
    let l = &g.rows[f.row].lines[0];
    (
        s.base + g.projection.map(l.start, false, Affinity::After).unwrap(),
        f.y + l.top * f.scale,
    )
}

#[test]
fn fallback_scroll() {
    let mut s = CORPUS.to_string();
    let byte = |i| CORPUS.char_indices().nth(i).unwrap().0;
    s.replace_range(
        byte(44962)..byte(54946),
        &"$x_{000}$ 和 $y_{000}$\n\n$$\n\\frac{1}{1+x_{000}^2}\n$$\n\n".repeat(192),
    );
    let mut e = Editor::new(&s, true, 44000);
    let begin = e.at(e.text.rope.char_to_byte(44962));
    e.scroll = e.heights.prefix(begin) - 600.;
    e.layout(None, true);
    e.budget = Duration::from_secs(100);
    for _ in 0..60 {
        e.handle(Input::Scroll(220.));
    }
    let before = top(&e);
    let late = e
        .visible
        .iter()
        .rev()
        .find(|f| e.slots[f.block].block.display())
        .unwrap()
        .block;
    let heights = e.slots.iter().map(|s| s.height).collect::<Vec<_>>();
    let n = e.parses;
    e.show_source(&[late]);
    assert!(e.slots[late].mode.source);
    for (i, h) in heights.iter().enumerate() {
        if i != late {
            assert_eq!(e.slots[i].height, *h);
            assert!(!e.slots[i].late)
        }
    }
    let during = top(&e);
    assert!(e.finish(e.pending.unwrap()));
    assert_eq!((during, top(&e)), (before, before));
    assert_eq!(e.parses, n);
    assert_eq!(
        heights,
        e.slots.iter().map(|s| s.height).collect::<Vec<_>>()
    );
    let first = e.visible[0].block;
    assert!(e.slots[first].block.display());
    e.show_source(&[first]);
    assert_eq!(top(&e), before);
    assert!(e.finish(e.pending.unwrap()));
    assert_eq!(top(&e), before);
    e.handle(Input::Scroll(220.));
    let top_after_scroll = top(&e);
    // Edit before the viewport. Compare the same source, shifted by one byte.
    e.budget = Duration::ZERO;
    let t = Instant::now();
    let (a, s) = e.apply(Input::Type("x".into()));
    e.update(a, s, t);
    let expected = (top_after_scroll.0 + 1, top_after_scroll.1);
    assert_eq!(top(&e), expected);
    assert!(e.finish(e.pending.unwrap()));
    assert_eq!(top(&e), expected);
}

#[test]
fn typing_wrap_keeps_view() {
    let mut e = Editor::new(CORPUS, true, 50000);
    let before = top(&e);
    let y = e.caret().unwrap().y;
    e.budget = Duration::from_secs(10);
    for _ in 0..120 {
        e.handle(Input::Type("x".into()));
        assert_eq!(top(&e), before);
    }
    assert!(e.caret().unwrap().y > y);
}

#[test]
fn budget_applies_to_work_in_the_block() {
    let mut e = Editor::new("abc\n\n$x$\n\n$y$", true, 0);
    e.budget = Duration::from_secs(5);
    e.slots[2].invalidate();
    let (a, s) = e.apply(Input::Scroll(0.));
    // Simulate a frame already late before the cheap math work began.
    e.update(a, s, Instant::now() - Duration::from_secs(6));
    assert!(e.cost.math > Duration::ZERO && e.pending.is_none());
    e.budget = Duration::ZERO;
    e.slots[2].invalidate();
    let (a, s) = e.apply(Input::Scroll(0.));
    e.update(a, s, Instant::now());
    assert!(e.slots[2].mode.source);
    assert!(!e.slots[4].mode.source);
    assert!(e.finish(e.pending.unwrap()));
    assert!(!e.slots[2].mode.source);
}
#[test]
fn graphemes_join_across_splices() {
    for (raw, insert) in [("\u{301}b", "e"), ("💻b", "👩‍"), ("\nb", "\r")] {
        let mut e = Editor::new(raw, true, 0);
        e.handle(Input::Type(insert.into()));
        assert_eq!(e.text.sel.active, e.text.raw.len() - 1);
        assert!(legal(&e.text.raw, e.text.sel.active));
        e.handle(Input::Undo);
        assert_eq!(e.text.raw, raw);
    }
}
#[test]
fn cancelled_parse_replaces_only_the_selected_span() {
    let mut e = Editor::new("hello\n\nabc\n\ndef\n\n$x$", true, 0);
    e.handle(Input::Select(Selection {
        anchor: 8,
        active: 14,
    }));
    e.budget = Duration::ZERO;
    let (a, s) = e.apply(Input::Type("中".into()));
    e.update(a, s, Instant::now());
    let expected = "hello\n\na中f\n\n$x$";
    assert_eq!(e.text.raw, expected);
    assert_eq!(
        e.slots
            .iter()
            .map(|s| s.block.raw.as_str())
            .collect::<String>(),
        expected
    );
    let last = e.slots.last().unwrap();
    assert!(!last.mode.source);
    assert_eq!(last.base, expected.find('$').unwrap());
    assert!(e.finish(e.pending.unwrap()));
    assert_eq!(e.text.raw, expected);
}
