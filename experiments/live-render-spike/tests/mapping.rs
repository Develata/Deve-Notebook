use live_render_spike::{host::*, mapping::*, math::*};
use ropey::Rope;
#[test]
fn relation() {
    let raw = "甲**乙**$x$";
    let tokens = [
        Token(3..5, Action::Hide),
        Token(8..10, Action::Hide),
        Token(10..13, Action::Math("x".into(), MathKind::Inline)),
    ];
    let mut p = Projection::build(raw, &tokens, &mut MathEngine::new(), 18., 500.);
    assert!(p.covered(raw));
    for (a, b, c) in [(0, 0, 0), (3, 3, 5), (6, 8, 10), (9, 13, 13)] {
        assert_eq!(p.map(a, false, Affinity::Before), Some(b));
        assert_eq!(p.map(a, false, Affinity::After), Some(c));
        for i in b..=c {
            assert_eq!(p.map(i, true, Affinity::Before), Some(a))
        }
    }
    assert_eq!(backspace_target(&tokens, 13), Some(10..13));
    p.pieces.remove(1);
    assert!(!p.covered(raw));
}
#[test]
fn transactions() {
    for denied in [false, true] {
        let s = "\u{feff}a\r\n😀👩‍💻e\u{301}\0\r\n\n\r\u{85}\u{2028}\u{2029}";
        assert_eq!(utf16_byte(s, 3), None);
        assert_eq!(utf16_byte(s, 5), None);
        assert_eq!(utf16_byte(s, 6), Some(10));
        let m = Memory(0, Rope::from_str(s));
        let mut t = Text::new(
            42,
            if denied {
                Box::new(Refuse(m))
            } else {
                Box::new(m)
            },
        );
        let sel = Selection {
            anchor: 10,
            active: 6,
        };
        assert!(t.select(sel));
        let id = t.preedit("nihao", Some(2..2)).unwrap();
        t.cancel();
        assert_eq!(t.raw, s);
        assert!(!t.commit(id, "坏"));
        let id = t.preedit("nihao", None).unwrap();
        t.preedit("", None);
        t.select(Selection::at(0));
        assert!(!t.commit(Ticket { doc: 1, ..id }, "坏"));
        assert_eq!(t.commit(id, "你好"), !denied);
        assert!(!t.commit(id, "你好"));
        if denied {
            assert_eq!(t.refused.unwrap().insert, "你好")
        } else {
            assert_eq!(t.raw, s.replace("😀", "你好"));
            assert!(t.undo());
            assert!(!t.undo())
        }
        assert_eq!(t.raw, s);
        assert_eq!(t.rope, s);
    }
}
#[test]
fn selection_authors_review_and_mark() {
    let mut f = cosmic_text::FontSystem::new();
    let mut m = MathEngine::new();
    let raw = "**a**$x$";
    let tokens = [
        Token(0..2, Action::Hide),
        Token(3..5, Action::Hide),
        Token(5..8, Action::Math("x".into(), MathKind::Inline)),
    ];
    let p = Projection::build(raw, &tokens, &mut m, 18., 400.);
    let l = &p.run.shape(&mut f, 0..4, 18., 400.).unwrap()[0];
    let object = &l.cells[1];
    assert_eq!(p.hit(l, object.left + 1.).target, Kind::Replacement);
    for author in [15..16, 16..18] {
        assert_eq!(p.fragments(l, 10, author).count(), 1)
    }
    assert_eq!(p.fragments(l, 10, 8..13).count(), 1);
    assert!(reveal(10, 8, 0, &(0..0), Some(&(10..11))));
    assert!(!reveal(10, 8, 0, &(0..0), None));
    let old = Projection::build(raw, &[], &mut m, 18., 400.);
    let ol = &old.run.shape(&mut f, 0..8, 18., 400.).unwrap()[0];
    assert_eq!(old.fragments(ol, 10, 10..12).count(), 2);
    assert_eq!(old.fragments(ol, 10, 8..13).count(), 3);
    let marked = Projection::build(
        raw,
        &[Token(2..3, Action::Mark("nihao".into()))],
        &mut m,
        18.,
        400.,
    );
    assert_eq!(marked.run.text, "**nihao**$x$");
    assert!(marked.covered(raw));
}
