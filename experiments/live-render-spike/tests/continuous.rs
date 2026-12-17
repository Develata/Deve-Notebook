use live_render_spike::{editor::*, height::Heights, host::*, index::*, mapping::*, paint::Canvas};
use std::time::{Duration, Instant};
#[test]
fn fenwick() {
    let mut v = vec![2.; 203];
    let mut h = Heights::new(v.iter().copied());
    let mut caught = false;
    for i in 0..500 {
        let j = i * 117 % v.len();
        let n = (i * 23 % 37 + 1) as f32;
        h.update(j, n - v[j]);
        v[j] = n;
        let y = (i * 91) as f32 % v.iter().sum::<f32>();
        let mut s = 0.;
        let expected = v
            .iter()
            .position(|x| {
                s += *x;
                s > y
            })
            .unwrap();
        assert_eq!(h.locate(y), expected);
        // Wrong implementation treats the lower row edge as inclusive.
        let inclusive = (0..v.len()).find(|&j| h.prefix(j + 1) >= y).unwrap();
        caught |= inclusive != expected;
    }
    assert!(caught, "fixture must exercise an exact row boundary");
}
#[test]
fn dialect() {
    for s in [
        "$x$",
        "$$\nx\n$$",
        "$\u{60}x\u{60}$",
        r"\(x\)",
        r"\[x\]",
        "\u{60}\u{60}\u{60}math ok\nx\n\u{60}\u{60}\u{60}",
    ] {
        let b = parse(s, None).unwrap();
        assert!(
            b[0].1
                .tokens
                .iter()
                .any(|t| matches!(t.1, Action::Math(..))),
            "{b:?}"
        );
    }
    for s in [
        "$x$2",
        "$\u{3000}x$",
        "$x\u{a0}$",
        "$$\n1\n=\n2\n$$",
        "\u{60}\u{60}\u{60}mathy\nx\n\u{60}\u{60}\u{60}",
    ] {
        let b = parse(s, None).unwrap();
        assert!(
            !b.iter()
                .any(|(_, b)| b.tokens.iter().any(|t| matches!(t.1, Action::Math(..)))),
            "{b:?}"
        );
    }
    let b = parse("$$\n1\n=\n2\n$$", None).unwrap();
    assert_eq!(b[0].1.heading, 1);
}
#[test]
fn distant_links() {
    let mut s = format!(
        "$$a\n=\nb$$\n\n[r]: /{}\n\n{}",
        "u".repeat(99),
        "[r]\n\n".repeat(1200)
    );
    s.push_str(&"p\n\n".repeat((120000 - s.len()) / 3));
    s.push_str(&"p".repeat(120000 - s.len()));
    let count = |t: &str| {
        parse(t, None)
            .unwrap()
            .iter()
            .map(|(_, b)| b.links.len())
            .sum::<usize>()
    };
    assert_eq!(count(&s), 1200);
    assert_eq!(count(&s.replace("a\n=\nb", "a=b")), 1199);
}
fn paint(e: &mut Editor) -> Vec<u32> {
    let mut pixels = vec![0; 480000];
    e.paint(&mut Canvas {
        pixels: &mut pixels,
        width: 800,
        height: 600,
        dpi: 1.,
    });
    pixels
}
#[test]
fn corpus() {
    let mut e = Editor::new(CORPUS, true, 50000);
    e.budget = Duration::from_secs(2);
    assert_eq!(e.text.sel.active, 86809);
    assert!(e.cost.built < e.slots.len() / 4);
    let n = e.parses;
    let before = paint(&mut e);
    for input in [
        Input::Scroll(31.),
        Input::Scroll(-31.),
        Input::Arrow(true),
        Input::Preedit("nihao".into(), Some(2..2)),
        Input::Cancel,
    ] {
        e.handle(input);
    }
    assert_eq!(n, e.parses);
    assert_eq!(e.text.raw, CORPUS);
    let y = e.caret().unwrap().y;
    e.handle(Input::Type("x".into()));
    assert!((e.caret().unwrap().y - y).abs() <= 0.5);
    assert_ne!(before, paint(&mut e));
    assert!(e.cost.built < 5);
    let formulas = include_str!("../../ui-spike/corpus/formulas.txt");
    let actual: Vec<_> = e
        .slots
        .iter()
        .flat_map(|s| &s.block.tokens)
        .filter_map(|t| {
            if let Action::Math(v, _) = &t.1 {
                Some(v.as_ref())
            } else {
                None
            }
        })
        .collect();
    assert!(
        actual.ends_with(&formulas.lines().collect::<Vec<_>>()),
        "{actual:?}"
    );
    for s in formulas.lines() {
        let mut app = Editor::new(&format!("z\n\n$$\n{s}\n$$"), true, 0);
        let pixels = paint(&mut app);
        assert_eq!(app.math.counters().rasterizations, 1);
        assert!(
            pixels[800 * 60..]
                .iter()
                .filter(|&&c| c != 0xffffff)
                .count()
                > 20
        )
    }
}
#[test]
fn reveal_and_fallback() {
    let mut e = Editor::new("abc\n\n甲**乙**$x$!", true, 0);
    let row = e.visible.last().unwrap();
    let geo = e.slots[row.block].geo.as_ref().unwrap();
    let x = geo.rows[0].lines[0]
        .glyphs
        .iter()
        .find(|g| g.metadata > 0)
        .unwrap()
        .x;
    e.handle(Input::Click(row.x + x + 1., row.y + 1.));
    assert_eq!(e.text.sel.active, 15);
    assert!(e.slots.last().unwrap().mode.source);
    e.handle(Input::Select(Selection::at(0)));
    e.budget = Duration::ZERO;
    let t = Instant::now();
    let (a, s) = e.apply(Input::Type("w".into()));
    e.update(a, s, t);
    let stale = e.pending.unwrap();
    assert!(e.slots[0].mode.source);
    assert_eq!(e.slots[0].block.raw, "wabc\n");
    assert!(!e.slots[2].mode.source && !e.slots[2].block.tokens.is_empty());
    e.handle(Input::Type("z".into()));
    assert!(!e.finish(stale));
    assert!(e.text.raw.starts_with("wzabc"));
}
#[test]
fn edits_match_whole() {
    let mut e = Editor::new(
        "z\n\n[a](one)\n\n[a](two)\n\n**a**\n\n$x$\n\n|a|b|\n|-|-|\n|1|2|",
        true,
        0,
    );
    assert_ne!(e.slots[2].block.links, e.slots[4].block.links);
    let mut seed = 5usize;
    let mut caught = false;
    for i in 0..45 {
        let old: Vec<_> = e.slots.iter().map(|s| (s.base, s.block.clone())).collect();
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let at = e
            .text
            .rope
            .char_to_byte(seed % (e.text.rope.len_chars() + 1));
        e.handle(Input::Select(Selection::at(at)));
        if i % 4 == 3 {
            e.handle(Input::Backspace)
        } else {
            e.handle(Input::Type(
                ["x", "# ", "中", "\n", "$", "*", "\u{60}\u{60}\u{60}"][i % 7].into(),
            ))
        }
        let mut reference = Editor::new(
            &e.text.raw,
            true,
            e.text.rope.byte_to_char(e.text.sel.active),
        );
        assert_eq!(e.slots.len(), reference.slots.len());
        for j in 0..e.slots.len() {
            reference.ensure(j);
            e.ensure(j);
            let a = &e.slots[j];
            let b = &reference.slots[j];
            let matches = |base, block: &Block| base == b.base && *block == b.block;
            assert!(matches(a.base, &a.block));
            // Mutant reuses an equal suffix without rebasing its origins.
            let back = e.slots.len() - j;
            if let Some(k) = old.len().checked_sub(back)
                && old[k..]
                    .iter()
                    .zip(&e.slots[j..])
                    .all(|((_, block), s)| *block == s.block)
            {
                caught |= !matches(old[k].0, &old[k].1);
            }
            let p = &a.geo.as_ref().unwrap().projection;
            let q = &b.geo.as_ref().unwrap().projection;
            assert!(p.covered(&a.block.raw));
            assert_eq!(p.pieces, q.pieces);
            assert_eq!(p.run.objects, q.run.objects);
            assert_eq!(a.measures, b.measures);
        }
    }
    assert!(caught, "no shifted reusable suffix");
}
#[test]
fn backspace_reveals_first() {
    let mut e = Editor::new("$x$!", true, 3);
    assert!(!e.slots[0].mode.source);
    e.handle(Input::Backspace);
    assert_eq!(e.text.raw, "$x$!");
    assert!(e.slots[0].mode.source);
    e.handle(Input::Backspace);
    assert_eq!(e.text.raw, "$x!");
}
#[test]
fn separators_preserve_scalar_and_byte_positions() {
    let raw = "\u{feff}a\r\n\r\n\n\r\0x\u{85}אבג\u{2028}文\u{2029}abc";
    let mut e = Editor::new(raw, true, 0);
    for i in 0..=raw.len() {
        if legal(raw, i) {
            e.handle(Input::Select(Selection::at(i)));
            assert!(e.caret().is_some(), "byte {i}");
        }
    }
    assert_eq!(e.text.raw, raw);
}
