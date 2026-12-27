//! The editor and the actual public layout interface, with no platform or engine.
#![cfg(feature = "layout")]

use deve_editor::{
    Builder, Byte, CaretTo, Direction, Editor, HostEvent, Motion, Name, NameRun, Names, Pointer,
    Pos, Revision, RunId, Selection, Start, Text, Unit, VisualError,
};
use deve_render::{
    Affinity, ExternalState, Layout, Length, Mode, Object, ObjectKind, Passage, Point,
    Pos as Place, QueryError, Selection as Places, Size, Stale, Stamp, Step, TextRevision,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

mod pane;
use pane::Pane;

fn name(id: u8) -> Name {
    Name {
        run: RunId([id; 32]),
        offset: 0,
    }
}

#[test]
fn a_current_empty_plan_advances_time_just_like_a_tick() {
    let pending = || {
        let mut editor = open("- [x] a");
        editor.select(0, Selection::caret(Pos(7)));
        editor.insert(1, "字").unwrap();
        assert!(editor.requests().is_empty());
        editor
    };
    let mut planned = pending();
    let mut ticked = pending();
    let due = planned.next_call().unwrap();
    let plan = planned
        .frame()
        .unwrap()
        .document
        .set_checked(2..5, true)
        .unwrap();
    let version = planned.version();
    assert!(
        planned
            .apply_plan(due.saturating_sub(1), &plan, CaretTo::Carried)
            .unwrap()
            .is_identity()
    );
    assert!(planned.requests().is_empty());
    assert!(
        planned
            .apply_plan(10_000, &plan, CaretTo::Carried)
            .unwrap()
            .is_identity()
    );
    ticked.tick(10_000);
    let expected = ticked.requests();
    assert!(matches!(
        &expected[..],
        [deve_editor::Request::Submit { .. }]
    ));
    assert_eq!(planned.requests(), expected);
    assert_eq!(planned.next_call(), ticked.next_call());
    assert_eq!(planned.version(), version);
    assert_eq!(planned.selection(), ticked.selection());
    assert_eq!(planned.view().to_string(), "- [x] a字");
}

fn open(s: &str) -> Editor {
    let text = Text::try_from(s).unwrap();
    let run = (!text.is_empty()).then(|| NameRun::new(name(1), text.len()).unwrap());
    let mut start = Start::new(Revision(0), text, Names::new(run).unwrap());
    start.backups = false;
    Editor::open(start, 0).unwrap()
}

/// Somebody else writes. If the user holds the pointer down, it shows 10 seconds
/// after the press, which was at 1.
fn remote(editor: &mut Editor, at: u32, s: &str) {
    let mut change = Builder::new(editor.view().len());
    change.insert(Pos(at), s, name(2)).unwrap();
    let step = editor.take(
        1,
        HostEvent::Changed {
            from: Revision(0),
            to: Revision(1),
            changes: change.finish().unwrap(),
            answer: None,
        },
    );
    let is_down = editor.frame().unwrap().pointer_down;
    assert_eq!(step.is_identity(), is_down);
    assert_ne!(editor.tick(10_001).is_identity(), is_down);
}

#[test]
fn shares_one_document_and_converts_both_ends_in_the_old_text() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Editor>();
    let mut editor = open("中🦀ab🐱");
    let mut left = Pane::new(&mut editor, Mode::Live);
    let mut right = Pane::new(&mut editor, Mode::Source);
    let l = left.update(&mut editor);
    let r = right.update(&mut editor);
    assert_eq!(l.document(), r.document());
    let ptr = editor.frame().unwrap().document.text().as_ptr();
    editor.select(
        1,
        Selection {
            anchor: Pos(4),
            head: Pos(1),
        },
    );
    let old = editor.frame().unwrap();
    assert_eq!(old.document.text().as_ptr(), ptr);
    assert_eq!(
        (old.selection.anchor.offset, old.selection.head.offset),
        (9, 3)
    );
    assert_eq!(old.selection.head.affinity, Affinity::After);
    let start = old.selection.head;
    editor
        .apply(
            2,
            0,
            &[(Byte(0)..Byte(3), "aa"), (Byte(8)..Byte(13), "𝟙")],
            CaretTo::Carried,
        )
        .unwrap();
    let frame = editor.frame().unwrap();
    assert_eq!(frame.document.text(), "aa🦀a𝟙");
    assert_eq!(frame.map(&l, start).unwrap().offset, 2);
    assert_eq!(frame.map(&r, start).unwrap().offset, 2);
    assert_eq!(l.document(), right.update(&mut editor).document());
    assert_eq!(l.document(), left.update(&mut editor).document());
}

#[test]
fn task_intent_survives_repagination_and_repeating_it_creates_no_step() {
    use deve_render::{Flow, Margins, Paper};
    let prefix = "中🦀\r\n\r\n- ";
    let mut editor = open(&format!("{prefix}[ ] hello"));
    let mut pane = Pane::new(&mut editor, Mode::Live);
    let len = editor.view().len();
    let selection = Selection {
        anchor: Pos(len),
        head: Pos(len - 5),
    };
    editor.select(0, selection);
    let first = pane.update(&mut editor);
    let marker = prefix.len()..prefix.len() + 3;
    let tick = |editor: &mut Editor| {
        editor
            .frame()
            .unwrap()
            .document
            .set_checked(marker.clone(), true)
            .unwrap()
    };
    let plan = tick(&mut editor);
    let paper = Paper::new(
        Size::new(135., 75.).unwrap(),
        Margins::default(),
        2,
        Length::new(12.).unwrap(),
        1.25,
    )
    .unwrap();
    pane.settings.flow = Flow::Pages(paper);
    let paged = pane.update(&mut editor);
    assert_ne!(first.generation(), paged.generation());
    let changed = editor.apply_plan(1, &plan, CaretTo::Carried).unwrap();
    assert_eq!(changed.hunks().count(), 1);
    assert_eq!(editor.selection(), selection);
    assert_eq!(
        editor.frame().unwrap().document.text(),
        format!("{prefix}[x] hello")
    );
    assert!(matches!(
        editor.requests().as_slice(),
        [deve_editor::Request::Submit { .. }]
    ));
    assert_eq!(editor.pending().count(), 1);
    assert!(matches!(
        editor.apply_plan(2, &plan, CaretTo::Carried),
        Err(VisualError::Stale(Stale::Revision { .. }))
    ));
    let again = tick(&mut editor);
    assert!(
        editor
            .apply_plan(3, &again, CaretTo::Carried)
            .unwrap()
            .is_identity()
    );
    assert_eq!(editor.pending().count(), 1);
    assert_eq!(editor.version(), 1);
    assert!(editor.requests().is_empty());
    let latest = pane.update(&mut editor);
    assert_eq!(latest.revision(), TextRevision(1));
    assert!(
        editor
            .move_visual(4, &pane.view, &latest, Motion::Right, false)
            .is_ok()
    );
}

#[test]
fn a_matching_text_and_version_do_not_authorize_another_documents_plan() {
    let (mut one, mut two) = (open("- [ ] same"), open("- [ ] same"));
    let tick = |editor: &mut Editor| {
        editor
            .frame()
            .unwrap()
            .document
            .set_checked(2..5, true)
            .unwrap()
    };
    let foreign = tick(&mut one);
    let old = tick(&mut two);
    let rejected = |two: &mut Editor, plan| {
        assert_eq!(
            two.apply_plan(0, plan, CaretTo::Carried),
            Err(VisualError::Stale(Stale::Document))
        );
        assert_eq!(two.view().to_string(), "- [ ] same");
        assert!(two.requests().is_empty());
    };
    rejected(&mut two, &foreign);
    two.detach_layout();
    rejected(&mut two, &old);
    let current = tick(&mut two);
    rejected(&mut two, &old);
    remote(&mut two, 0, "🦀");
    assert!(matches!(
        two.apply_plan(2, &current, CaretTo::Carried),
        Err(VisualError::Stale(Stale::Revision {
            have: TextRevision(1)
        }))
    ));
    assert_eq!(two.view().to_string(), "🦀- [ ] same");
    assert!(two.requests().is_empty());
}

#[test]
fn delimiter_conversion_preserves_inner_characters_and_is_atomic_at_the_limit() {
    let source = r"字 \(a🦀\) and \(b\) end";
    let convert = |editor: &mut Editor| {
        editor
            .frame()
            .unwrap()
            .document
            .convert_delimiters(None)
            .unwrap()
    };
    for limit in [3, 4] {
        let text = Text::try_from(source).unwrap();
        let names = Names::new([NameRun::new(name(1), text.len()).unwrap()]).unwrap();
        let mut start = Start::new(Revision(0), text, names);
        start.max_edit = limit;
        start.backups = false;
        let mut editor = Editor::open(start, 0).unwrap();
        let selection = Selection {
            anchor: Pos(6),
            head: Pos(4),
        };
        editor.select(0, selection);
        let plan = convert(&mut editor);
        let result = editor.apply_plan(1, &plan, CaretTo::Carried);
        if limit == 3 {
            assert_eq!(
                result,
                Err(VisualError::Input(deve_editor::InputError::TooLarge))
            );
            assert_eq!(editor.view().to_string(), source);
            assert_eq!(editor.selection(), selection);
            assert_eq!(editor.version(), 0);
            assert!(editor.requests().is_empty());
            assert!(!editor.can_undo());
            continue;
        }
        let edits = result.unwrap();
        let hunks: Vec<_> = edits.hunks().map(|h| (h.deleted, h.inserted)).collect();
        assert_eq!(hunks, [(2, "$"); 4]);
        assert_eq!(
            editor.frame().unwrap().document.text(),
            "字 $a🦀$ and $b$ end"
        );
        assert_eq!(
            editor.selection(),
            Selection {
                anchor: Pos(5),
                head: Pos(3)
            }
        );
        assert_eq!(editor.requests().len(), 1);
        assert_eq!(editor.pending().count(), 1);
        let again = convert(&mut editor);
        assert!(
            editor
                .apply_plan(2, &again, CaretTo::Carried)
                .unwrap()
                .is_identity()
        );
        assert_eq!(editor.pending().count(), 1);
    }
}

#[test]
fn list_intent_keeps_crlf_and_places_the_caret_before_the_old_suffix() {
    let before = "- [x] 前😀";
    let mut editor = open(&format!("{before}后\r\n"));
    editor.select(0, Selection::caret(Pos(before.chars().count() as u32)));
    let frame = editor.frame().unwrap();
    let plan = frame
        .document
        .list_enter(
            frame.selection.head.offset,
            deve_render::ListAction::Continue,
        )
        .unwrap();
    editor.apply_plan(1, &plan, CaretTo::Behind).unwrap();
    let left = format!("{before}\r\n- [ ] ");
    let frame = editor.frame().unwrap();
    assert_eq!(frame.document.text(), format!("{left}后\r\n"));
    assert_eq!(frame.selection.head.offset, left.len());
    assert_eq!(frame.selection.head, frame.selection.anchor);
    assert_eq!(editor.pending().count(), 1);
    assert_eq!(editor.requests().len(), 1);
}

#[test]
fn stale_syntax_cannot_flush_a_new_batch() {
    let mut editor = open("- [ ] a");
    let version = editor.version();
    editor.insert(1, "字").unwrap();
    let next = editor.next_call();
    let result = editor.apply(
        10_000,
        version,
        &[(Byte(3)..Byte(4), "x")],
        CaretTo::Carried,
    );
    assert_eq!(result, Err(deve_editor::InputError::Stale));
    assert!(editor.requests().is_empty());
    assert_eq!(editor.next_call(), next);
    assert_eq!(editor.view().to_string(), "字- [ ] a");
}

#[test]
fn refuses_foreign_old_or_detached_layouts_before_an_edit_can_leave() {
    let mut editor = open("abc");
    let mut pane = Pane::new(&mut editor, Mode::Live);
    let stale = pane.update(&mut editor);
    pane.settings.mode = Mode::Source;
    let current = pane.update(&mut editor);
    assert_ne!(stale.generation(), current.generation());
    let mut another = Pane::new(&mut editor, Mode::Live);
    let foreign = another.update(&mut editor);
    assert!(matches!(
        editor.move_visual(1, &pane.view, &stale, Motion::Right, false),
        Err(VisualError::Stale(Stale::Generation { .. }))
    ));
    assert!(matches!(
        editor.move_visual(1, &pane.view, &foreign, Motion::Left, false),
        Err(VisualError::Stale(Stale::View))
    ));
    editor.insert(2, "字").unwrap();
    assert!(matches!(
        editor.backspace_visual(10_000, &pane.view, &current),
        Err(VisualError::Stale(Stale::Revision { .. }))
    ));
    assert_eq!(editor.selection(), Selection::caret(Pos(1)));
    assert!(editor.requests().is_empty());
    assert_eq!(editor.view().to_string(), "字abc");
    let s = pane.update(&mut editor);
    let place = editor.frame().unwrap().selection.head;
    editor.detach_layout();
    assert_eq!(
        editor.move_visual(3, &pane.view, &s, Motion::Right, false),
        Err(VisualError::Stale(Stale::Document))
    );
    assert!(editor.frame().unwrap().map(&s, place).is_none());
    assert!(matches!(
        editor.move_visual(3, &pane.view, &s, Motion::Right, false),
        Err(VisualError::Stale(Stale::Document))
    ));
}

#[test]
fn desired_x_survives_ticks_short_lines_and_other_peoples_edits() {
    let mut editor = open("aaaaaa\na\naaaaaa");
    let mut pane = Pane::new(&mut editor, Mode::Source);
    editor.select(0, Selection::caret(Pos(5)));
    let s = pane.update(&mut editor);
    editor
        .move_visual(0, &pane.view, &s, Motion::Down, false)
        .unwrap();
    assert_eq!(editor.selection(), Selection::caret(Pos(8)));
    editor.tick(1);
    remote(&mut editor, 0, "x");
    let s = pane.update(&mut editor);
    editor
        .move_visual(2, &pane.view, &s, Motion::Down, true)
        .unwrap();
    assert_eq!(
        editor.selection(),
        Selection {
            anchor: Pos(9),
            head: Pos(15)
        }
    );
    let s = pane.update(&mut editor);
    editor
        .move_visual(3, &pane.view, &s, Motion::Up, false)
        .unwrap();
    assert_eq!(editor.selection().head, Pos(9));
    editor.select(4, Selection::caret(Pos(8)));
    let s = pane.update(&mut editor);
    editor
        .move_visual(5, &pane.view, &s, Motion::Down, false)
        .unwrap();
    assert_eq!(editor.selection(), Selection::caret(Pos(10)));
}

// A position strictly in one half of a glyph or object, without assuming the width of a font.
fn inside(
    editor: &mut Editor,
    pane: &Pane,
    s: &Stamp,
    bytes: std::ops::Range<usize>,
    weight: f32,
) -> Point {
    let f = editor.frame().unwrap();
    let layout = pane.view.layout(f.document, s).unwrap();
    let mut boxes = Vec::new();
    layout.rects(bytes, &mut boxes).unwrap();
    let r = boxes[0];
    Point::new(r.x + r.width * weight, r.y + r.height / 2.0).unwrap()
}

#[test]
fn click_holds_reveal_and_backspace_enters_the_formula_before_deleting() {
    let text = "a\n\nb $x$ c";
    let mut e = open(text);
    let mut p = Pane::new(&mut e, Mode::Live);
    let stamp = p.update(&mut e);
    let pt = inside(&mut e, &p, &stamp, 5..8, 0.9);
    let hit = p
        .view
        .layout(e.frame().unwrap().document, &stamp)
        .unwrap()
        .hit(pt);
    assert_eq!(hit.object.unwrap().kind, deve_render::ObjectKind::Formula);
    assert_eq!(hit.at.offset, 8);
    let at = hit.at;
    e.pointer(1, &p.view, &stamp, pt, Pointer::Press).unwrap();
    assert!(e.frame().unwrap().pointer_down);
    assert_eq!(e.frame().unwrap().selection.head, at);
    let held = p.update(&mut e);
    let f = e.frame().unwrap();
    assert!(
        p.view
            .layout(f.document, &held)
            .unwrap()
            .hit(pt)
            .object
            .is_some()
    );
    e.release_pointer();
    let shown = p.update(&mut e);
    let f = e.frame().unwrap();
    let layout = p.view.layout(f.document, &shown).unwrap();
    assert!(layout.revealed().iter().any(|r| r.contains(&6)));
    assert!(
        layout
            .beside(f.selection.head, Affinity::Before)
            .unwrap()
            .is_none()
    );

    // The preview keeps the object visible at its trailing edge.
    p.settings.mode = Mode::Preview;
    let stamp = p.update(&mut e);
    let step = e.backspace_visual(2, &p.view, &stamp).unwrap();
    assert!(step.is_identity());
    assert_eq!(e.view().to_string(), text);
    assert_eq!(e.selection(), Selection::caret(Pos(7)));
    assert!(e.requests().is_empty());
    p.settings.mode = Mode::Live;
    let s = p.update(&mut e);
    e.backspace_visual(3, &p.view, &s).unwrap();
    assert_eq!(e.view().to_string(), "a\n\nb $$ c");
    assert_eq!(e.frame().unwrap().document.text(), "a\n\nb $$ c");
}

#[test]
fn double_click_and_drag_across_a_remote_insertion_preserve_the_first_word() {
    let mut e = open("aa bbb cccc");
    let mut p = Pane::new(&mut e, Mode::Source);
    let s = p.update(&mut e);
    // Right half of the last b selects bbb, even at the boundary before a space.
    let point = inside(&mut e, &p, &s, 5..6, 0.9);
    e.pointer(1, &p.view, &s, point, Pointer::Word).unwrap();
    assert_eq!(
        e.selection(),
        Selection {
            anchor: Pos(3),
            head: Pos(6)
        }
    );
    let point = inside(&mut e, &p, &s, 0..1, 0.2);
    e.pointer(2, &p.view, &s, point, Pointer::Drag).unwrap();
    assert_eq!(
        e.selection(),
        Selection {
            anchor: Pos(6),
            head: Pos(0)
        }
    );
    remote(&mut e, 0, "💾 ");
    assert!(matches!(
        e.pointer(3, &p.view, &s, point, Pointer::Drag),
        Err(VisualError::Stale(_))
    ));
    let s = p.update(&mut e);
    let point = inside(&mut e, &p, &s, 12..13, 0.75);
    e.pointer(4, &p.view, &s, point, Pointer::Drag).unwrap();
    assert_eq!(
        e.selection(),
        Selection {
            anchor: Pos(5),
            head: Pos(13)
        }
    );
    e.release_pointer();
    assert_eq!(
        e.pointer(5, &p.view, &s, point, Pointer::Drag),
        Err(VisualError::NoPress)
    );
    assert!(!e.frame().unwrap().pointer_down);
    e.pointer(6, &p.view, &s, point, Pointer::Extend).unwrap();
    assert_eq!(e.selection().anchor, Pos(5));
    e.select_all(7);
    assert!(!e.frame().unwrap().pointer_down);
}

#[test]
fn missing_geometry_is_retryable_without_editing_or_publishing() {
    let mut e = open(&"one two three\n\n".repeat(1_000));
    let mut p = Pane::new(&mut e, Mode::Source);
    let s = p.update(&mut e);
    let end = e.view().end();
    e.select(1, Selection::caret(end));
    let Err(VisualError::Query(QueryError::NotLaidOut(need))) =
        e.move_visual(2, &p.view, &s, Motion::Up, false)
    else {
        panic!("the last paragraph should be outside the first viewport");
    };
    assert_eq!(e.selection().head, end);
    assert!(e.requests().is_empty());
    p.view
        .prepare(e.frame().unwrap().document, &mut p.resources, &need)
        .unwrap();
    // Up first needs the caret x and may then need the line above it.
    if let Err(VisualError::Query(QueryError::NotLaidOut(need))) =
        e.move_visual(2, &p.view, &s, Motion::Up, false)
    {
        p.view
            .prepare(e.frame().unwrap().document, &mut p.resources, &need)
            .unwrap();
        e.move_visual(2, &p.view, &s, Motion::Up, false).unwrap();
    }
    assert!(e.selection().head < end);
}

#[test]
fn bidi_graphemes_and_line_stops_keep_the_renderers_side_until_text_changes() {
    let text = "x a\u{301} 🤷‍♀️ אבג 345.";
    let mut e = open(text);
    let mut p = Pane::new(&mut e, Mode::Source);
    let s = p.update(&mut e);
    for at in 0..=e.view().len() {
        if !e.view().is_grapheme_boundary(Pos(at)) {
            continue;
        }
        for (motion, step) in [
            (Motion::Left, Step::Left),
            (Motion::Right, Step::Right),
            (Motion::Next, Step::Next),
            (Motion::Previous, Step::Previous),
            (Motion::LineStart, Step::LineStart),
            (Motion::LineEnd, Step::LineEnd),
        ] {
            e.select(0, Selection::caret(Pos(at)));
            let f = e.frame().unwrap();
            let expected = p
                .view
                .layout(f.document, &s)
                .unwrap()
                .step(f.selection.head, step)
                .unwrap();
            e.move_visual(0, &p.view, &s, motion, false).unwrap();
            assert_eq!(
                e.frame().unwrap().selection.head,
                expected,
                "at {at}, {motion:?}"
            );
            assert!(e.view().is_grapheme_boundary(e.selection().head));
        }
    }
    e.select(0, Selection::default());
    e.move_visual(0, &p.view, &s, Motion::Word(Direction::Forward), true)
        .unwrap();
    assert_eq!(
        e.selection(),
        Selection {
            anchor: Pos(0),
            head: Pos(1)
        }
    );
    e.move_visual(0, &p.view, &s, Motion::Next, false).unwrap();
    assert_eq!(e.selection(), Selection::caret(Pos(1)));
    remote(&mut e, 0, "字");
    let f = e.frame().unwrap();
    assert_eq!(f.selection.head.offset, 4);
    assert_eq!(f.selection.head.affinity, Affinity::Before);
}

#[test]
fn a_displayed_stop_inside_source_syntax_respects_the_source_cluster() {
    let mut e = open("*\u{301}b* end");
    let mut p = Pane::new(&mut e, Mode::Preview);
    let s = p.update(&mut e);
    let f = e.frame().unwrap();
    let layout = p.view.layout(f.document, &s).unwrap();
    let displayed = layout
        .snap(deve_render::Pos {
            offset: 1,
            affinity: Affinity::After,
        })
        .unwrap();
    assert_eq!(displayed.offset, 1);
    let r = layout.caret(displayed).unwrap().rect;
    let point = Point::new(r.x, r.y + r.height / 2.0).unwrap();
    let target = layout.hit(point).at;
    assert_eq!(target.offset, 1);
    e.pointer(1, &p.view, &s, point, Pointer::Press).unwrap();
    assert_eq!(e.selection(), Selection::default());
    e.release_pointer();
    e.move_visual(2, &p.view, &s, Motion::Next, false).unwrap();
    assert_eq!(e.selection().head, Pos(2));
    e.move_visual(3, &p.view, &s, Motion::Previous, false)
        .unwrap();
    assert_eq!(e.selection().head, Pos(0));
}

#[test]
fn unicode_selection_is_erased_even_if_a_formula_is_near_the_head() {
    let mut e = open("$x$字🦀");
    let mut p = Pane::new(&mut e, Mode::Preview);
    e.select(
        1,
        Selection {
            anchor: Pos(5),
            head: Pos(3),
        },
    );
    let stamp = p.update(&mut e);
    let step = e.backspace_visual(1, &p.view, &stamp).unwrap();
    assert_eq!(step.hunks().next().unwrap().deleted, 2);
    assert_eq!(e.frame().unwrap().document.text(), "$x$");
}

#[test]
fn crossing_to_the_other_side_of_a_bidi_boundary_finishes_the_batch() {
    let mut e = open("אבגz");
    e.insert(0, "ab").unwrap();
    assert!(e.requests().is_empty());
    let mut p = Pane::new(&mut e, Mode::Source);
    let stamp = p.update(&mut e);
    let f = e.frame().unwrap();
    let layout = p.view.layout(f.document, &stamp).unwrap();
    let old_rect = layout.caret(f.selection.head).unwrap().rect;
    let after = deve_render::Pos {
        offset: 2,
        affinity: Affinity::After,
    };
    let other = layout.caret(after).unwrap().rect;
    assert_ne!(old_rect.x, other.x);
    let at = Point::new(other.x - 0.1, other.y + other.height / 2.0).unwrap();
    assert_eq!(layout.hit(at).at, after);
    e.pointer(1, &p.view, &stamp, at, Pointer::Press).unwrap();
    assert_eq!(e.selection().head, Pos(2));
    assert_eq!(e.frame().unwrap().selection.head, after);
    assert!(matches!(
        e.requests().as_slice(),
        [deve_editor::Request::Submit { .. }]
    ));
}

#[test]
fn loss_of_layout_cannot_erase_the_current_selection() {
    let mut e = open("a字");
    let mut p = Pane::new(&mut e, Mode::Live);
    e.select_all(0);
    let s = p.update(&mut e);
    p.view.follow(e.frame().unwrap().document).unwrap();
    assert_eq!(
        e.backspace_visual(1, &p.view, &s),
        Err(VisualError::Stale(Stale::NoLayout))
    );
    assert_eq!(e.view().to_string(), "a字");
    let s = p.update(&mut e);
    assert!(!e.backspace_visual(2, &p.view, &s).unwrap().is_identity());
    assert_eq!(e.frame().unwrap().document.text(), "");
}

#[test]
fn the_last_hit_and_the_selection_follow_different_neighbors() {
    // Click just before 'e'. The hit belongs to that letter. The selection's
    // anchor, once the head goes back over it, is at the end of the range.
    for by_pointer in [false, true] {
        let mut e = open("abcdefgh");
        let mut p = Pane::new(&mut e, Mode::Source);
        let stamp = p.update(&mut e);
        let point = inside(&mut e, &p, &stamp, 4..5, 0.01);
        e.pointer(1, &p.view, &stamp, point, Pointer::Press)
            .unwrap();
        let hit = e.frame().unwrap().selection.head;
        assert_eq!((hit.offset, hit.affinity), (4, Affinity::After));
        if by_pointer {
            for offset in [6, 3] {
                let point = inside(&mut e, &p, &stamp, offset..offset + 1, 0.01);
                e.pointer(2, &p.view, &stamp, point, Pointer::Drag).unwrap();
            }
        } else {
            e.release_pointer();
            for motion in [Motion::Next, Motion::Previous, Motion::Previous] {
                e.move_visual(2, &p.view, &stamp, motion, true).unwrap();
            }
        }
        assert_eq!(
            e.selection(),
            Selection {
                anchor: Pos(4),
                head: Pos(3)
            }
        );
        let stamp = p.update(&mut e);
        remote(&mut e, 4, "X");
        assert_eq!(
            e.selection(),
            Selection {
                anchor: Pos(4),
                head: Pos(3)
            }
        );
        let f = e.frame().unwrap();
        assert_eq!(f.document.text(), "abcdXefgh");
        assert_eq!(f.map(&stamp, hit).unwrap().offset, 5);
        assert_eq!(
            (f.selection.anchor.offset, f.selection.anchor.affinity),
            (4, Affinity::Before)
        );
        assert_eq!(
            (f.selection.head.offset, f.selection.head.affinity),
            (3, Affinity::After)
        );
        p.update(&mut e);
    }
}

/// Out of a selection a step goes to its edge, as in `Editor::go`. Which one is
/// at the left depends on the direction of the line.
#[test]
fn a_step_out_of_a_selection_goes_to_its_edge() {
    let (left, right) = (Motion::Left, Motion::Right);
    for (text, first, last) in [
        ("aa bbb cccc", left, right),
        ("aa\nbbb cccc", left, right),
        ("אב גדה ו", right, left),
        ("אב\nגדה ו", right, left),
    ] {
        let mut e = open(text);
        let mut p = Pane::new(&mut e, Mode::Source);
        let s = p.update(&mut e);
        for (anchor, head) in [(1, 5), (5, 1)] {
            for (motion, to) in [
                (first, 1),
                (last, 5),
                (Motion::Previous, 1),
                (Motion::Next, 5),
            ] {
                let (anchor, head) = (Pos(anchor), Pos(head));
                e.select(0, Selection { anchor, head });
                e.move_visual(0, &p.view, &s, motion, false).unwrap();
                let to = Selection::caret(Pos(to));
                assert_eq!(e.selection(), to, "{text:?} {anchor:?} {motion:?}");
                // With the shift key it is a step of the head.
                e.select(0, Selection { anchor, head });
                e.move_visual(0, &p.view, &s, motion, true).unwrap();
                assert_eq!(e.selection().anchor, anchor);
                assert_ne!(e.selection().head, head);
            }
        }
    }
}

/// In a paragraph that runs from right to left, a row can have only Latin
/// letters. What counts is how the row of the head runs on screen, as for a
/// step from there.
#[test]
fn the_row_of_the_head_decides_which_edge_is_left() {
    let text = format!("אב {}", "abcdef ".repeat(20));
    let mut e = open(text.trim_end());
    let end = e.view().end();
    let mut p = Pane::new(&mut e, Mode::Source);
    let s = p.update(&mut e);
    let f = e.frame().unwrap();
    let layout = p.view.layout(f.document, &s).unwrap();
    let rows: Vec<_> = layout.lines().map(|line| line.text).collect();
    assert!(rows.len() > 1 && rows[0].starts_with('א'), "{rows:?}");
    assert!(rows.last().unwrap().is_ascii(), "{rows:?}");
    for (anchor, head, left) in [(Pos(1), end, Pos(1)), (end, Pos(1), end)] {
        for (motion, to) in [
            (Motion::Left, left),
            (Motion::Right, if left == end { Pos(1) } else { end }),
        ] {
            e.select(0, Selection { anchor, head });
            e.move_visual(0, &p.view, &s, motion, false).unwrap();
            assert_eq!(e.selection(), Selection::caret(to), "{head:?} {motion:?}");
        }
    }
}

/// Hidden source gives one stop two names, here 2 and 8. A word step from
/// either one goes to a word that is displayed, never just to the other name.
/// It makes no difference how the caret came there.
#[test]
fn a_word_step_does_not_stop_at_the_other_name_of_its_place() {
    let mut e = open("[a](foo) b");
    let mut p = Pane::new(&mut e, Mode::Preview);
    let s = p.update(&mut e);
    let by_key = [(0, Motion::Next, 2), (9, Motion::Previous, 8)];
    for (start, key, at) in by_key {
        for (extend, comes) in [(false, true), (false, false), (true, true), (true, false)] {
            for (direction, near, far) in [(Direction::Forward, 10, 10), (Direction::Back, 0, 1)] {
                e.select(0, Selection::caret(Pos(if comes { start } else { at })));
                if comes {
                    e.move_visual(0, &p.view, &s, key, false).unwrap();
                    assert_eq!(e.selection(), Selection::caret(Pos(at)), "{key:?}");
                }
                e.move_visual(0, &p.view, &s, Motion::Word(direction), extend)
                    .unwrap();
                let Selection { anchor, head } = e.selection();
                let what = format!("{direction:?} from {at}, {extend}, {comes}: {head:?}");
                assert!((near..=far).contains(&head.0), "{what}");
                assert_eq!(anchor, if extend { Pos(at) } else { head }, "{what}");
            }
        }
    }
}

/// The words are those that the reader sees. Hidden ones are none, a word with
/// markup in it is one, and an entity is what it stands for.
#[test]
fn a_word_step_goes_by_what_is_displayed() {
    let (back, on) = (Direction::Back, Direction::Forward);
    let preview = [
        // `a ! c`: the hidden `foo` is no word.
        ("a [!](foo) c", 11, back, 0),
        ("a [!](foo) c", 1, on, 12),
        ("fo**o**bar x", 0, on, 10),
        ("x fo**o**bar", 12, back, 2),
        // `été x` and `x été`
        ("&eacute;t&eacute; x", 0, on, 17),
        ("x &eacute;t&eacute;", 19, back, 2),
        // `a&b`, `fj`
        ("a&amp;b", 1, on, 7),
        ("a&amp;b", 6, back, 0),
        ("&fjlig; x", 0, on, 7),
        // An object is a word.
        ("a $x$ b", 1, on, 5),
        ("a $x$ b", 6, back, 2),
        // Two texts can meet in one place, with no line end between them.
        ("a $$x$$ b", 1, on, 7),
        ("a $$x$$ b", 7, on, 9),
        ("a $$x$$ b", 9, back, 8),
        ("a $$x$$ b", 8, back, 2),
        ("a $$x$$ b", 2, back, 0),
        // The character that stands for one is none.
        ("a \u{fffc} b", 1, on, 5),
        // And a task box is none, as `[ ]` in the source is none.
        ("- [ ] ab\n- [ ] cd", 8, on, 17),
        ("- [ ] ab\n- [ ] cd", 15, back, 6),
        // An image that cannot be drawn shows its words, and is one piece.
        ("![two words](mailto:a@b.org) x", 0, on, 28),
        ("x ![two words](mailto:a@b.org)", 30, back, 2),
        // Also if it shows no letter.
        ("a ![!](#) b", 1, on, 9),
        ("a ![!](#) b", 10, back, 2),
        // A break inside of a paragraph or a cell ends a word.
        ("e<br>f g", 0, on, 1),
        ("e<br>f g", 1, on, 6),
        ("e<br>f g", 6, back, 5),
        ("e<br>f g", 5, back, 0),
        ("e\\\nf g", 1, on, 4),
        ("e\\\nf g", 3, back, 0),
        ("|a|\n|-|\n|e<br>f|", 10, on, 15),
        ("|a|\n|-|\n|e<br>f|", 15, back, 14),
        ("|a|\n|-|\n|e<br>f|", 14, back, 9),
        // Words that touch what stands in place of an image go on over it.
        ("x![two words](mailto:a@b.org)y z", 0, on, 29),
        ("w x![two words](mailto:a@b.org)y", 32, back, 3),
        // From inside of an entity at the edge of the document.
        ("x &eacute;", 5, on, 10),
        ("x &amp;", 4, on, 7),
    ];
    let live = [
        // Hidden, since the caret is in another paragraph.
        ("x\n\nfo**o**bar y", 1, on, 13),
        ("fo**o**bar\n\ny", 12, back, 0),
        ("- [ ] ab\n- [ ] cd", 8, on, 17),
        ("z\n\n! $$x$$ b", 1, on, 10),
        // The line of the caret is shown as source.
        ("x\n\nfo**o**bar y", 14, back, 10),
        ("x\n\nfo**o**bar y", 10, back, 7),
        ("x\n\nfo**o**bar y", 7, on, 8),
    ];
    let of = |mode, rows: &[_]| rows.iter().map(|row| (mode, *row)).collect::<Vec<_>>();
    let rows = [of(Mode::Preview, &preview[..]), of(Mode::Live, &live[..])].concat();
    for (mode, (text, at, direction, to)) in rows {
        let mut e = open(text);
        let mut p = Pane::new(&mut e, mode);
        for extend in [false, true] {
            e.select(0, Selection::caret(Pos(at)));
            let s = p.update(&mut e);
            e.move_visual(0, &p.view, &s, Motion::Word(direction), extend)
                .unwrap();
            let Selection { anchor, head } = e.selection();
            assert_eq!(head, Pos(to), "{text:?} {mode:?} {direction:?} from {at}");
            assert_eq!(anchor, if extend { Pos(at) } else { head }, "{text:?}");
        }
    }
}

/// A diagram that cannot be drawn is shown as its source. That is text like any
/// other, and no object as a whole.
#[test]
fn a_diagram_shown_as_its_source_is_text() {
    for (source, heads) in [("A-->B", [15, 19, 26]), ("-->", [24, 24, 24])] {
        let mut e = open(&format!("a\n\n```mermaid\n{source}\n```\n\nb"));
        let mut p = Pane::new(&mut e, Mode::Preview);
        e.select(0, Selection::caret(Pos(1)));
        let s = p.update(&mut e);
        // While it is drawn it is one word.
        let on = Motion::Word(Direction::Forward);
        e.move_visual(0, &p.view, &s, on, false).unwrap();
        let end = 3 + 11 + source.len() as u32 + 4;
        assert_eq!(e.selection().head, Pos(end), "{source}");

        let id = e.frame().unwrap().document.id().clone();
        let diagram = p.resources.externals(&id).next().unwrap();
        p.resources
            .set_external(diagram, ExternalState::Failed)
            .unwrap();
        e.select(0, Selection::caret(Pos(1)));
        let s = p.update(&mut e);
        for head in heads {
            e.move_visual(0, &p.view, &s, on, false).unwrap();
            assert_eq!(e.selection().head, Pos(head), "{source}");
        }
    }
}

/// The caret stands inside of an entity, and is drawn at the start of the text.
/// A key that goes there moves nothing on screen. With the shift key it selects
/// nothing then, and not a half of the entity.
#[test]
fn a_key_that_moves_nothing_on_screen_selects_nothing() {
    let keys = [
        Motion::Word(Direction::Back),
        Motion::Previous,
        Motion::Left,
        Motion::LineStart,
        Motion::Up,
    ];
    for (text, at) in [("&eacute; x", 3), ("&amp; x", 2)] {
        let mut e = open(text);
        let mut p = Pane::new(&mut e, Mode::Preview);
        let s = p.update(&mut e);
        for key in keys {
            let caret = Selection::caret(Pos(at));
            e.select(0, caret);
            e.move_visual(0, &p.view, &s, key, true).unwrap();
            assert_eq!(e.selection(), caret, "{text:?} {key:?}");
            // Without it the caret comes out of the entity.
            e.move_visual(0, &p.view, &s, key, false).unwrap();
            assert_eq!(e.selection(), Selection::caret(Pos(0)), "{key:?}");
        }
        // The other way there is something to select.
        e.select(0, Selection::caret(Pos(at)));
        let on = Motion::Word(Direction::Forward);
        e.move_visual(0, &p.view, &s, on, true).unwrap();
        let Selection { anchor, head } = e.selection();
        assert!(anchor == Pos(at) && head > anchor, "{text:?} {head:?}");
        let frame = e.frame().unwrap();
        let range = frame.selection.anchor.offset..frame.selection.head.offset;
        let layout = p.view.layout(frame.document, &s).unwrap();
        let mut rects = Vec::new();
        layout.rects(range, &mut rects).unwrap();
        assert!(rects.iter().any(|rect| rect.width > 0.0), "{text:?}");
    }
}

/// Whether something can be seen to be selected.
fn shows_a_selection(e: &mut Editor, p: &mut Pane, s: &Stamp) -> bool {
    let Places { anchor, head, .. } = e.frame().unwrap().selection;
    let range = anchor.offset.min(head.offset)..anchor.offset.max(head.offset);
    let rects = ask(e, p, s, |layout| {
        let mut rects = Vec::new();
        layout.rects(range.clone(), &mut rects)?;
        Ok(rects)
    });
    rects.unwrap().iter().any(|rect| rect.width > 0.0)
}

/// The anchor is inside of an entity. The head goes on and then comes back to
/// where the anchor is drawn. Nothing is selected there, and not the hidden half
/// (joint review of 6a).
#[test]
fn a_selection_that_is_turned_round_selects_nothing_hidden() {
    let (on, back) = (Direction::Forward, Direction::Back);
    for (text, at, start) in [
        ("&eacute; x", 3, 0),
        ("&amp; x", 2, 0),
        ("a &eacute; x", 5, 2),
    ] {
        let mut e = open(text);
        let mut p = Pane::new(&mut e, Mode::Preview);
        let s = p.update(&mut e);
        let caret = Selection::caret(Pos(at));
        for (away, home) in [
            (Motion::Word(on), Motion::Word(back)),
            (Motion::Next, Motion::Previous),
            (Motion::Right, Motion::Left),
        ] {
            e.select(0, caret);
            press(&mut e, &mut p, &s, away, true);
            assert!(e.selection().head > Pos(at), "{text:?} {away:?}");
            assert!(shows_a_selection(&mut e, &mut p, &s));
            while e.selection().head > Pos(at) {
                press(&mut e, &mut p, &s, home, true);
            }
            assert_eq!(e.selection(), caret, "{text:?} {home:?}");
            // It goes on over the anchor.
            press(&mut e, &mut p, &s, home, true);
            let Selection { anchor, head } = e.selection();
            assert_eq!(anchor, Pos(at));
            assert_eq!(head < Pos(at), start > 0, "{text:?} {home:?}");
            assert_eq!(shows_a_selection(&mut e, &mut p, &s), start > 0);
        }
        // The same with the pointer.
        let document = e.frame().unwrap().document;
        let place = Place {
            offset: start,
            affinity: Affinity::Before,
        };
        let layout = p.view.layout(document, &s).unwrap();
        let caret_at = layout.caret(place).unwrap().rect;
        let point = Point::new(caret_at.x, caret_at.y + caret_at.height / 2.0).unwrap();
        e.select(0, caret);
        e.pointer(0, &p.view, &s, point, Pointer::Extend).unwrap();
        assert_eq!(e.selection(), caret, "{text:?}");
        let far = Point::new(400.0, point.y()).unwrap();
        for (point, is_empty) in [(far, false), (point, true)] {
            e.pointer(0, &p.view, &s, point, Pointer::Drag).unwrap();
            let is = e.selection();
            assert_eq!((is.anchor, is.is_empty()), (Pos(at), is_empty));
        }
    }
}

/// Two keys with the shift key, from every place of random texts. What is
/// selected then is seen, or it is nothing. The two sides of a wrap or of a
/// change of direction are drawn in different places, and so are blank lines.
#[test]
fn two_keys_with_shift_select_nothing_that_looks_like_nothing() {
    let keys = [
        [
            Motion::Word(Direction::Forward),
            Motion::Word(Direction::Back),
        ],
        [Motion::Next, Motion::Previous],
        [Motion::Right, Motion::Left],
        [Motion::LineEnd, Motion::LineStart],
        [Motion::Down, Motion::Up],
    ];
    let own = [
        "a\n\n\n\nb",
        "&eacute;&amp;\n\n&amp;",
        "ab **אב**[t](u)**אב** אב**c**",
        "אב[t](u)אב **c** אב",
    ];
    let own = own.map(String::from).into_iter();
    let (mut turned, mut nothing) = (0, 0);
    for text in own.chain(texts(100)) {
        for mode in [Mode::Live, Mode::Preview] {
            let mut e = open(&text);
            let mut p = Pane::new(&mut e, mode);
            for at in (0..=e.view().end().0).map(Pos) {
                e.select(0, Selection::caret(at));
                let at = e.selection().head;
                let s = p.update(&mut e);
                let seen = |e: &mut Editor, p: &mut Pane, place: Place| {
                    ask(e, p, &s, |layout| {
                        let passage = layout.passage(place)?;
                        let caret = layout.caret(place)?;
                        Ok((ends(&passage), passage.at, caret.rect))
                    })
                };
                let here = e.frame().unwrap().selection.head;
                // A preview can show nothing at all.
                let Some(here) = seen(&mut e, &mut p, here) else {
                    continue;
                };
                for [one, other] in keys {
                    for [first, second] in [[one, other], [other, one]] {
                        e.select(0, Selection::caret(at));
                        press(&mut e, &mut p, &s, first, true);
                        let between = e.selection();
                        press(&mut e, &mut p, &s, second, true);
                        let is = e.selection();
                        assert_eq!(is.anchor, at);
                        let head = e.frame().unwrap().selection.head;
                        let there = seen(&mut e, &mut p, head).unwrap();
                        let what =
                            format!("{text:?} {mode:?} {first:?} {at:?}: {between:?} {is:?}");
                        assert!(is.is_empty() || there != here, "{what}");
                        turned += usize::from(!between.is_empty());
                        nothing += usize::from(!between.is_empty() && is.is_empty());
                    }
                }
            }
        }
    }
    assert!(turned > 10_000 && nothing > 5_000, "{turned} {nothing}");
}

/// An anchor that is not laid out is somewhere else, and the key does not wait
/// for it.
#[test]
fn a_far_anchor_does_not_stop_the_key() {
    let mut e = open(&format!("a b c\n\n{}", "word\n\n".repeat(300)));
    let mut p = Pane::new(&mut e, Mode::Preview);
    let anchor = e.view().end();
    let head = Pos(1);
    e.select(0, Selection { anchor, head });
    let s = p.update(&mut e);
    let key = Motion::Word(Direction::Forward);
    e.move_visual(0, &p.view, &s, key, true).unwrap();
    let head = Pos(3);
    assert_eq!(e.selection(), Selection { anchor, head });
}

/// With the shift key the head goes where the caret would go without it. Only if
/// that is the same place on screen, it stays: from there nothing is seen to be
/// selected. Lines without a text are different places, though they look alike.
#[test]
fn a_key_with_shift_goes_where_the_caret_would_be_seen_to_go() {
    let keys = [
        Motion::Word(Direction::Forward),
        Motion::Word(Direction::Back),
        Motion::Next,
        Motion::Previous,
        Motion::Left,
        Motion::Right,
        Motion::LineStart,
        Motion::LineEnd,
        Motion::Up,
        Motion::Down,
    ];
    // The two sides of a wrap or of a change of direction are one place in the
    // text and two on screen, also if hidden source lies between them.
    let wrap = format!(
        "{}**b**[t](u) &amp;{}",
        "word ".repeat(11),
        " word".repeat(11)
    );
    let own = [
        "a\n\n\n\nb",
        "&eacute;&amp;\n\n&amp;",
        "**a**\n***\n\n\n**b**",
        "ab **אב**[t](u)**אב** אב**c**",
        "אב[t](u)אב **c** אב",
        &wrap,
    ];
    let own = own.map(String::from).into_iter();
    let (mut moved, mut stayed) = (0, 0);
    for text in own.chain(texts(150)) {
        for mode in [Mode::Live, Mode::Source, Mode::Preview] {
            let mut e = open(&text);
            let mut p = Pane::new(&mut e, mode);
            for at in (0..=e.view().end().0).map(Pos) {
                e.select(0, Selection::caret(at));
                // It never stands inside of a grapheme.
                let at = e.selection().head;
                let s = p.update(&mut e);
                let seen = |e: &mut Editor, p: &mut Pane| {
                    let head = e.frame().unwrap().selection.head;
                    ask(e, p, &s, |layout| {
                        let passage = layout.passage(head)?;
                        let caret = layout.caret(head)?;
                        Ok((ends(&passage), passage.at, caret.rect))
                    })
                };
                // A preview can show nothing at all.
                let Some(here) = seen(&mut e, &mut p) else {
                    continue;
                };
                for key in keys {
                    e.select(0, Selection::caret(at));
                    press(&mut e, &mut p, &s, key, false);
                    let to = e.selection().head;
                    let there = seen(&mut e, &mut p).unwrap();
                    let head = if there == here { at } else { to };
                    e.select(0, Selection::caret(at));
                    press(&mut e, &mut p, &s, key, true);
                    let is = e.selection();
                    let what = format!("{text:?} {mode:?} {key:?}: {here:?} {there:?}");
                    assert_eq!(is, Selection { anchor: at, head }, "{what}");
                    moved += usize::from(head != at);
                    stayed += usize::from(head != to);
                }
            }
            // A held key comes as far with the shift key as without it. Between
            // lines of different directions `Left` and `Right` can go in circles.
            for from in [Pos(0), e.view().end()] {
                for key in keys {
                    e.select(0, Selection::caret(from));
                    let s = p.update(&mut e);
                    let head = e.frame().unwrap().selection.head;
                    if ask(&mut e, &mut p, &s, |layout| layout.caret(head)).is_none() {
                        continue;
                    }
                    let mut last = |extend| {
                        e.select(0, Selection::caret(from));
                        let head = |e: &mut Editor| e.frame().unwrap().selection.head;
                        for _ in 0..2 * text.len() + 10 {
                            let before = head(&mut e);
                            press(&mut e, &mut p, &s, key, extend);
                            if head(&mut e) == before {
                                let caret = ask(&mut e, &mut p, &s, |layout| layout.caret(before));
                                return Some(caret.map(|caret| caret.rect));
                            }
                        }
                        None
                    };
                    let (plain, extended) = (last(false), last(true));
                    assert_eq!(plain, extended, "{text:?} {mode:?} {key:?} from {from:?}");
                }
            }
        }
    }
    assert!(moved > 10_000 && stayed > 100, "{moved} {stayed}");
}

/// The anchor is where the first press began, also at the second one.
#[test]
fn a_word_step_with_the_shift_key_keeps_the_first_anchor() {
    let mut e = open("aa bb cc");
    let mut p = Pane::new(&mut e, Mode::Preview);
    let s = p.update(&mut e);
    for (from, direction, heads) in [
        (0, Direction::Forward, [2, 5, 8]),
        (8, Direction::Back, [6, 3, 0]),
    ] {
        let anchor = Pos(from);
        e.select(0, Selection::caret(anchor));
        for head in heads.map(Pos) {
            e.move_visual(0, &p.view, &s, Motion::Word(direction), true)
                .unwrap();
            assert_eq!(e.selection(), Selection { anchor, head });
        }
    }
}

/// Answers a question, and lays out what it misses.
fn ask<T>(
    e: &mut Editor,
    p: &mut Pane,
    s: &Stamp,
    question: impl Fn(&Layout<'_>) -> Result<T, QueryError>,
) -> Option<T> {
    let document = e.frame().unwrap().document;
    loop {
        let need = match question(&p.view.layout(document, s).unwrap()) {
            Ok(answer) => return Some(answer),
            Err(QueryError::NotLaidOut(need)) => need,
            Err(QueryError::NoSuchPlace) => return None,
            Err(error) => panic!("{error:?}"),
        };
        p.view.prepare(document, &mut p.resources, &need).unwrap();
    }
}

/// A word on screen: which text it is in, where there, and its two places.
type Word = (usize, Range<usize>, [Place; 2]);

/// Everything that is displayed, found from every place of the source: the
/// first and the last place of each text, in their order, and the words.
fn displayed(e: &mut Editor, p: &mut Pane, s: &Stamp) -> (Vec<[Place; 2]>, Vec<Word>) {
    let source = e.view().to_string();
    let offsets = (0..=source.len()).filter(|at| source.is_char_boundary(*at));
    let (mut texts, mut objects) = (Vec::new(), Vec::new());
    for offset in offsets {
        for affinity in [Affinity::Before, Affinity::After] {
            let at = Place { offset, affinity };
            let object = ask(e, p, s, |layout| layout.beside(at, affinity)).flatten();
            objects.extend(object.filter(|o| !matches!(o.kind, ObjectKind::TaskBox { .. })));
            let found = ask(e, p, s, |layout| {
                let passage = layout.passage(at)?;
                let segments = passage.text.split_word_bound_indices();
                let segments = segments.map(|(at, segment)| {
                    let range = at..at + segment.len();
                    let has_letter = segment.chars().any(char::is_alphanumeric);
                    // The sign before the text in place of an image joins what is
                    // before it, which has nothing of the image.
                    let own = segment.trim_end_matches('\u{2068}').len();
                    let own = passage.places(at..at + own);
                    (range.clone(), has_letter, own, passage.places(range))
                });
                Ok((ends(&passage), segments.collect::<Vec<_>>()))
            });
            texts.extend(found.filter(|found| !texts.contains(found)));
        }
    }
    texts.sort_by_key(|(ends, _)| ends.map(|end| end.offset));
    let mut words = Vec::new();
    for (text, (_, segments)) in texts.iter().enumerate() {
        for (range, has_letter, own, places) in segments {
            // All of an object is in it, whatever that looks like.
            let [start, end] = own.map(|at| at.offset);
            let has = |object: &Object| start <= object.range.start && object.range.end <= end;
            if *has_letter || objects.iter().any(has) {
                words.push((text, range.clone(), *places));
            }
        }
    }
    (texts.into_iter().map(|(ends, _)| ends).collect(), words)
}

/// The first and the last place of a text.
fn ends(passage: &Passage<'_>) -> [Place; 2] {
    let len = passage.text.len();
    [passage.places(0..0)[0], passage.places(len..len)[1]]
}

/// From every place of random texts, a step leads to the first word that ends
/// beyond the caret, or to the last one that begins before it, of all that is
/// displayed.
#[test]
fn a_word_step_leads_to_the_nearest_of_all_displayed_words() {
    let (mut found, mut edges) = (0, 0);
    for text in texts(300) {
        for mode in [Mode::Live, Mode::Preview] {
            let mut e = open(&text);
            let mut p = Pane::new(&mut e, mode);
            for at in 0..=e.view().end().0 {
                e.select(0, Selection::caret(Pos(at)));
                let s = p.update(&mut e);
                let from = e.frame().unwrap().selection.head;
                let here = ask(&mut e, &mut p, &s, |layout| {
                    let passage = layout.passage(from)?;
                    Ok((ends(&passage), passage.at))
                });
                // A preview can show nothing at all.
                let Some((here, inside)) = here else { continue };
                let (texts, words) = displayed(&mut e, &mut p, &s);
                let here = (texts.iter().position(|t| *t == here).unwrap(), inside);
                for direction in [Direction::Forward, Direction::Back] {
                    let back = direction == Direction::Back;
                    let word = if back {
                        let before = |word: &&Word| (word.0, word.1.start) < here;
                        words.iter().rfind(before).map(|word| word.2[0])
                    } else {
                        let beyond = |word: &&Word| (word.0, word.1.end) > here;
                        words.iter().find(beyond).map(|word| word.2[1])
                    };
                    let edge = if back {
                        texts[0][0]
                    } else {
                        texts[texts.len() - 1][1]
                    };
                    let to = word.unwrap_or(edge).offset;
                    // From hidden source it can lie the other way.
                    let wrong = if back {
                        to > from.offset
                    } else {
                        to < from.offset
                    };
                    let to = if wrong { from.offset } else { to };
                    let to = e.view().pos_of(Byte(to)).unwrap();
                    let to = if to > Pos(at) {
                        e.view().ceil_grapheme(to)
                    } else {
                        e.view().floor_grapheme(to)
                    };
                    e.select(0, Selection::caret(Pos(at)));
                    press(&mut e, &mut p, &s, Motion::Word(direction), false);
                    let is = e.selection().head;
                    assert_eq!(is, to, "{text:?} {mode:?} {direction:?} from {at}");
                    *(if word.is_some() {
                        &mut found
                    } else {
                        &mut edges
                    }) += 1;
                }
            }
        }
    }
    assert!(found > 5_000 && edges > 1_000, "{found} {edges}");
}

/// A key, with all that it needs laid out.
fn press(e: &mut Editor, p: &mut Pane, s: &Stamp, key: Motion, extend: bool) {
    while let Err(error) = e.move_visual(0, &p.view, s, key, extend) {
        let VisualError::Query(QueryError::NotLaidOut(need)) = error else {
            panic!("{error:?}");
        };
        let document = e.frame().unwrap().document;
        p.view.prepare(document, &mut p.resources, &need).unwrap();
    }
}

/// A step goes on over rows, blocks and cells without a word, and stays at the
/// two ends of the document.
#[test]
fn a_word_step_crosses_what_has_no_word() {
    let text = "fo**o**bar, [!](not/this) x\n\n---\n\n| a | &eacute;t&eacute; |\n|---|---|\n| ... | $y$ |\n\n!\n";
    let at = |part: &str| text[..text.find(part).unwrap()].chars().count() as u32;
    let end = at("!\n") + 1;
    let ends = [
        at(","),
        at(" x") + 2,
        at("| a") + 3,
        at("t&eac") + 9,
        at("$y") + 3,
        end,
        end,
    ];
    let starts = [at("$y"), at("&eac"), at("a | &"), at("x\n"), 0, 0];
    let mut e = open(text);
    let mut p = Pane::new(&mut e, Mode::Preview);
    e.select(0, Selection::caret(Pos(0)));
    for (direction, stops) in [
        (Direction::Forward, &ends[..]),
        (Direction::Back, &starts[..]),
    ] {
        for stop in stops {
            let s = p.update(&mut e);
            e.move_visual(0, &p.view, &s, Motion::Word(direction), false)
                .unwrap();
            assert_eq!(e.selection().head, Pos(*stop), "{direction:?}");
        }
    }
}

/// Where all the source is displayed, a word step is that of `Editor::go`.
#[test]
fn in_the_source_a_word_step_is_the_one_without_a_layout() {
    let mut steps = 0;
    for text in texts(400) {
        let mut e = open(&text);
        let mut p = Pane::new(&mut e, Mode::Source);
        for at in 0..=e.view().end().0 {
            for direction in [Direction::Back, Direction::Forward] {
                e.select(0, Selection::caret(Pos(at)));
                let from = e.selection();
                e.go(0, Unit::Word, direction);
                let plain = e.selection();
                e.select(0, from);
                let s = p.update(&mut e);
                e.move_visual(0, &p.view, &s, Motion::Word(direction), false)
                    .unwrap();
                assert_eq!(e.selection(), plain, "{text:?} {from:?} {direction:?}");
                steps += 1;
            }
        }
    }
    assert!(steps > 5_000, "{steps}");
}

/// A word right behind the hidden source is the next one, and is not skipped.
#[test]
fn a_word_step_takes_the_word_that_touches_hidden_source() {
    let mut e = open("c a[b](foo)d e");
    let mut p = Pane::new(&mut e, Mode::Preview);
    let s = p.update(&mut e);
    for (at, direction, to) in [(5, Direction::Forward, 12), (4, Direction::Back, 2)] {
        e.select(0, Selection::caret(Pos(at)));
        e.move_visual(0, &p.view, &s, Motion::Word(direction), false)
            .unwrap();
        assert_eq!(e.selection().head, Pos(to), "{direction:?}");
    }
}

const PIECES: [&str; 27] = [
    "!",
    "![!](#)",
    "a",
    "bc ",
    "字",
    " ",
    "\n",
    "\n\n",
    "**",
    "*",
    "`",
    "$x$",
    "$$y+z$$",
    "[t](http://e.org/p)",
    "\u{301}",
    "🤷‍♀️",
    "- ",
    "> ",
    "# ",
    "&amp;",
    "\\",
    "<b>",
    "- [ ] ",
    "| a | b |\n|---|---|\n| c | d |\n",
    "\r\n",
    "![i](q.png)",
    "אב",
];

/// Random Markdown, always the same.
fn texts(count: u32) -> impl Iterator<Item = String> {
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut draw = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    (0..count).map(move |_| {
        let len = 1 + draw(9);
        (0..len).map(|_| PIECES[draw(PIECES.len())]).collect()
    })
}

/// The next displayed stop beside the caret. None if nothing is displayed.
fn next_stop(e: &mut Editor, p: &Pane, s: &Stamp, on: bool) -> Option<Pos> {
    let f = e.frame().unwrap();
    let layout = p.view.layout(f.document, s).unwrap();
    let step = if on { Step::Next } else { Step::Previous };
    let stop = layout.step(f.selection.head, step).ok()?;
    Some(e.view().pos_of(Byte(stop.offset)).unwrap())
}

/// In a preview a whole word can be hidden, such as the address of a link. A key
/// that ended there would never come out of it. And a caret can stand in hidden
/// source, beyond the last stop on its side: a key does not take it back.
#[test]
fn a_key_gets_on_in_its_direction_until_nothing_is_displayed_there() {
    let mut e = open("x\n\n[a](foo)\n\nnext");
    let mut p = Pane::new(&mut e, Mode::Preview);
    let s = p.update(&mut e);
    let forward = Motion::Word(Direction::Forward);
    let heads = [1, 5, 17].map(|head| {
        e.move_visual(0, &p.view, &s, forward, false).unwrap();
        (e.selection().head.0, head)
    });
    assert!(heads.iter().all(|(is, head)| is == head), "{heads:?}");

    let (mut moved, mut ends) = (0, 0);
    let keys = [
        (Motion::Next, true),
        (Motion::Previous, false),
        (forward, true),
        (Motion::Word(Direction::Back), false),
    ];
    for text in texts(400) {
        for mode in [Mode::Live, Mode::Source, Mode::Preview] {
            for (motion, on) in keys {
                let mut e = open(&text);
                let end = e.view().end();
                let mut p = Pane::new(&mut e, mode);
                for at in 0..=end.0 {
                    e.select(0, Selection::caret(Pos(at)));
                    let from = e.selection().head;
                    let s = p.update(&mut e);
                    let next = next_stop(&mut e, &p, &s, on);
                    let _ = e.move_visual(0, &p.view, &s, motion, false);
                    let to = e.selection().head;
                    if let Some(next) = next.filter(|_| to != from) {
                        // Not just to another name of the same place.
                        let is_far = if on { to >= next } else { to <= next };
                        assert!(
                            is_far,
                            "{text:?} {mode:?} {motion:?} {from:?} {to:?} {next:?}"
                        );
                    }
                    let is_on = if on { to >= from } else { to <= from };
                    assert!(is_on, "{text:?} {mode:?} {motion:?} {from:?} {to:?}");
                }
                e.select(0, Selection::caret(if on { Pos(0) } else { end }));
                loop {
                    let what = format!("{text:?} {mode:?} {motion:?} at {:?}", e.selection());
                    let s = p.update(&mut e);
                    let from = e.selection().head;
                    match e.move_visual(0, &p.view, &s, motion, false) {
                        Ok(()) => {}
                        // A preview can show nothing at all.
                        Err(VisualError::Query(QueryError::NoSuchPlace)) => break,
                        Err(error) => panic!("{error:?}: {what}"),
                    }
                    let to = e.selection().head;
                    assert!(if on { to >= from } else { to <= from }, "{to:?}: {what}");
                    if to != from {
                        moved += 1;
                        continue;
                    }
                    let stop = next_stop(&mut e, &p, &s, on).unwrap();
                    let more = match on {
                        true => e.view().ceil_grapheme(stop) > to,
                        false => e.view().floor_grapheme(stop) < to,
                    };
                    assert!(!more, "stuck before {stop:?}: {what}");
                    ends += 1;
                    break;
                }
            }
        }
    }
    assert!(moved > 10_000 && ends > 4_000, "{moved} {ends}");
}
