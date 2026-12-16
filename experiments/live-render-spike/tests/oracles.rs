//! Independent small oracles and mutants. These assertions are deliberately
//! about identity and geometry, not a screenshot hash.
use live_render_spike::{editor::*, host::*, index::parse, mapping::*, math::MathEngine};
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;
#[test]
fn unstyled_boundaries() {
    let raw = "文👩‍💻fi e\u{301}אבג";
    let e = Editor::new(raw, true, 0);
    let mut expected: Vec<_> = raw.grapheme_indices(true).map(|(i, _)| i).collect();
    expected.push(raw.len());
    let g = e.slots[0].geo.as_ref().unwrap();
    let mut observed: Vec<_> = g
        .rows
        .iter()
        .flat_map(|r| &r.lines)
        .flat_map(|l| &l.cells)
        .flat_map(|c| [c.bytes.start, c.bytes.end])
        .collect();
    observed.sort();
    observed.dedup();
    assert_eq!(observed, expected);
    let wrong: Vec<_> = raw
        .char_indices()
        .map(|(i, _)| i)
        .chain([raw.len()])
        .collect();
    assert_ne!(wrong, expected);
}
#[test]
fn positions_vs_utf16_prefixes() {
    let raw = "a😀\r\nb👩‍💻";
    let oracle = |x| {
        raw.char_indices()
            .map(|(i, _)| i)
            .chain([raw.len()])
            .find(|&i| {
                raw[..i].encode_utf16().count() == x
                    && !(raw[..i].ends_with('\r') && raw[i..].starts_with('\n'))
            })
    };
    for x in 0..=raw.encode_utf16().count() + 1 {
        assert_eq!(utf16_byte(raw, x), oracle(x))
    }
    assert_ne!(Some(2), oracle(2));
}
#[test]
fn same_display_different_links_and_origins() {
    let mut e = Editor::new("top\n\n[same](abc)\n\n[same](xyz)", true, 0);
    e.handle(Input::Type("文".into()));
    let indexed: Vec<_> = e
        .slots
        .iter()
        .flat_map(|s| {
            s.block
                .links
                .iter()
                .map(|(r, u)| (s.base + r.start, u.as_str()))
        })
        .collect();
    let reference: Vec<_> = ["abc", "xyz"]
        .iter()
        .map(|u| (e.text.raw.find(&format!("[same]({u})")).unwrap(), *u))
        .collect();
    assert_eq!(indexed, reference);
    let mut stale = indexed.clone();
    stale[1].1 = stale[0].1;
    assert_ne!(stale, reference);
    let mut stale_origin = indexed;
    stale_origin[1].0 -= 3;
    assert_ne!(stale_origin, reference)
}
#[test]
fn no_write_no_parse_and_atomic_commit() {
    let raw = "head\r\n\r\n**body** e\u{301}👩‍💻\r\n\r\n$x$";
    let mut e = Editor::new(raw, true, 0);
    e.budget = Duration::from_secs(10);
    let begin = raw.find("body").unwrap();
    let end = raw.find("$x$").unwrap() + 3;
    let s = Selection {
        anchor: begin,
        active: end,
    };
    let before = e.parses;
    for i in [
        Input::Select(s),
        Input::Scroll(1.),
        Input::Preedit("$n".into(), Some(1..2)),
        Input::Cancel,
    ] {
        e.handle(i);
        assert_eq!((&e.text.raw[..], e.parses, e.text.rev), (raw, before, 0))
    }
    assert_ne!(e.text.raw, raw.replace("\r\n", "\n"));
    assert_ne!(e.parses, before + 1);
    e.handle(Input::Preedit("zhong".into(), None));
    e.handle(Input::Commit("中".into()));
    let mut reference = raw.to_string();
    reference.replace_range(begin..end, "中");
    assert_eq!(e.text.raw, reference);
    assert_ne!(reference, format!("{}中中", &raw[..begin]));
    assert_eq!(e.text.rev, 1);
    e.handle(Input::Undo);
    assert_eq!(e.text.raw, raw);
}
#[test]
fn bad_formula_keeps_exact_source() {
    let s = "a\n\n$\\frac{$";
    let blocks = parse(s, None).unwrap();
    let b = &blocks.last().unwrap().1;
    let p = Projection::build(&b.raw, &b.tokens, &mut MathEngine::new(), 17., 680.);
    assert_eq!(p.errors, 1);
    assert_eq!(p.run.text, b.raw);
    assert_ne!(p.run.text, "\u{fffc}");
    assert!(p.covered(&b.raw));
}
#[test]
fn unclosed_fence_and_long_paragraph() {
    let start = "text\n\n";
    let s = format!(
        "{start}{}\n\n\u{60}\u{60}\u{60}\n$x$\n\n# Heading",
        "中文x".repeat(1800)
    );
    let mut e = Editor::new(&s, true, 0);
    e.ensure(2);
    assert!(e.slots[2].measures.len() > 50);
    let code = &e.slots.last().unwrap().block;
    assert!(code.code && code.tokens.iter().all(|t| !matches!(t.1, Action::Math(..))));
    let bad = parse("$x$\n\n# Heading", None).unwrap();
    assert!(bad.iter().any(|(_, b)| b.heading == 1));
    assert!(!e.slots.iter().any(|s| s.block.heading == 1));
}
