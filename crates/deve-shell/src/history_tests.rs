use super::*;
use deve_editor::*;
fn show(o: &mut Opening) {
    let p = o.panel.layers[PanelId::Status as usize];
    if p.dirty {
        let r = p.frame.unwrap();
        let mut px = vec![0; r.width as usize * r.height as usize * 4];
        o.panel
            .draw(PanelId::Status, &mut px, r.width as u32)
            .unwrap();
        // As Shell::acknowledge without a message of the tree.
        if o.confirming() {
            o.warning_shown = true
        }
        o.presented(o.panel.layers[PanelId::Status as usize]);
    }
}
fn undos(e: &Editor) -> Vec<EditId> {
    e.pending()
        .filter(|p| p.changes.is_none())
        .map(|p| p.edit)
        .collect()
}
fn two() -> Opening {
    let res = std::rc::Rc::new(std::cell::RefCell::new(
        Resources::new(vec![], Limits::default()).unwrap(),
    ));
    let mut o = Opening::new(None, res, EN);
    let mut e = Editor::open(
        Start::new(Revision(0), Text::default(), Names::default()),
        0,
    )
    .unwrap();
    e.take(0, HostEvent::Access(Access::ReadWrite));
    for w in ["one", "two"] {
        e.insert(0, w).unwrap();
        e.end_step(0);
    }
    // Both words are in the document.
    for rev in 0..2 {
        let len = rev as u32 * 3;
        let edit = e.pending().next().map(|p| p.edit);
        let Some(edit) = edit else { break };
        let _ = e.requests();
        let word = ["one", "two"][rev as usize];
        let name = Name {
            run: RunId([rev as u8 + 1; 32]),
            offset: 0,
        };
        let mut b = Builder::new(len);
        b.insert(Pos(len), word, name).unwrap();
        let changes = b.finish().unwrap();
        let names = vec![
            NameRun::new(
                Name {
                    run: RunId([rev as u8 + 1; 32]),
                    offset: 0,
                },
                3,
            )
            .unwrap(),
        ];
        e.take(
            0,
            HostEvent::Changed {
                from: Revision(rev),
                to: Revision(rev + 1),
                changes,
                answer: Some(deve_editor::Answer {
                    edit,
                    names,
                    place: None,
                }),
            },
        );
    }
    assert!(e.undo(0).unwrap() && e.undo(0).unwrap());
    let _ = e.requests();
    assert_eq!(undos(&e).len(), 2);
    o.editor = Some(e);
    o.handle(0, Event::Resize(960., 640., 1.));
    o.refresh(Scroll::Keep, false);
    show(&mut o);

    o
}
#[test]
fn each_history_loss_has_its_own_frame() {
    for refused in 0..=2 {
        let mut o = two();
        let ids = undos(o.editor.as_ref().unwrap());
        for &edit in &ids[..refused] {
            o.editor.as_mut().unwrap().take(
                1,
                HostEvent::Refused {
                    edit,
                    code: "EmptyUndo".into(),
                    then: Then::Draft,
                },
            );
        }
        o.refresh(Scroll::Keep, false);
        for i in 0..2 {
            if i == 0 {
                o.leave_by = Some(0);
                o.try_close();
            }
            assert_eq!(
                o.effect.take(),
                Some(Effect::Stay),
                "{refused} refusals, loss {i}"
            );
            assert!(!o.warning_shown);
            assert!(o.panel.layers[PanelId::Status as usize].dirty);
            show(&mut o);
            assert!(o.warning_shown);
            o.leave_by = Some(0);
            o.try_close();
        }
        assert!(o.effect.is_none());
    }
}
#[test]
fn a_refusal_after_the_warning() {
    for during_close in [true, false] {
        let mut o = two();
        if !during_close {
            o.leave_by = Some(0);
            o.try_close();
            assert_eq!(o.effect.take(), Some(Effect::Stay));
            show(&mut o);
            assert!(o.warning_shown);
        } else {
            o.leave_by = Some(1000);
        }
        let first = undos(o.editor.as_ref().unwrap())[0];
        let code = "EmptyUndo".into();
        o.editor.as_mut().unwrap().take(
            1,
            HostEvent::Refused {
                edit: first,
                code,
                then: Then::Draft,
            },
        );
        o.refresh(Scroll::Keep, false);
        assert!(o.confirming());
        assert!(!o.warning_shown);
        assert!(o.panel.layers[PanelId::Status as usize].dirty);
        if during_close {
            assert_eq!(o.effect.take(), Some(Effect::Stay));
        }
        show(&mut o);
        assert!(o.warning_shown);
        assert!(
            !o.confirming(),
            "a presented refusal no longer covers the tree"
        );
        o.leave_by = Some(0);
        o.try_close();
        assert_eq!(o.effect.take(), Some(Effect::Stay));
        assert!(!o.warning_shown);
        assert!(o.panel.status.contains("Close again"));
    }
}
#[test]
fn a_close_without_a_frame_does_not_count() {
    for held in [true, false] {
        let mut o = two();
        o.leave_by = Some(0);
        o.try_close();
        assert_eq!(o.effect.take(), Some(Effect::Stay));
        o.leave_by = Some(1);
        o.now = 1;
        o.hold_close = held;
        o.try_close();
        assert_eq!(o.effect.take(), Some(Effect::Stay));
    }
}
#[test]
fn quit_stops_before_starting_other_closes() {
    crate::fixture::window(|s| {
        crate::fixture::load(s, "abc");
        let mut hidden = two();
        hidden.leave_by = Some(0);
        hidden.try_close();
        hidden.effect.take();
        s.tabs.background.push((Id([3; 32]), hidden));
        s.quit(1);
        assert!(!s.active.leaving());
    });
}
#[test]
fn unrelated_status_cannot_accept_a_history_loss() {
    crate::fixture::window(|s| {
        s.active = two();
        s.active.leave_by = Some(0);
        s.active.try_close();
        s.active.effect.take();
        s.sync_ui();
        let mut w = Widget::new(
            super::Action::Label,
            super::Role::Label,
            "Another notice",
            [0., 0., 100., 20.],
        );
        w.status = true;
        s.active.panel.widgets.push(w);
        s.acknowledge(PanelId::Status);
        assert!(!s.active.warning_shown);
    });
}
