//! Changes between a command being offered and delivered.
use super::*;
use crate::fixture::*;
use deve_model::wire::Node;

#[test]
fn picker_rechecks_focus_and_trash() {
    window(|s| {
        load(s, "abc");
        s.handle(0, Event::Invoke(MenuAction::Palette(false)));
        s.handle(0, Event::Insert("n03".into()));
        let id = Id([3; 32]);
        s.side.insert(&Node {
            id,
            parent: Id::TRASH,
            kind: NodeKind::Doc,
            name: "n03".into(),
        });
        s.handle(1, Event::Key(KeyPress::Enter));
        assert!(s.picker.is_some() && !s.tabs.waiting_for(id));
    });
    window(|s| {
        load(s, "abc");
        s.focus_control(Some(Action::Row(Id([3; 32]))));
        s.side.chosen = Some(Id([3; 32]));
        s.sync_ui();
        s.handle(0, Event::Invoke(MenuAction::Palette(true)));
        s.handle(0, Event::Insert("rename".into()));
        s.focus = Some(Action::Row(Id([1; 32])));
        s.handle(1, Event::Key(KeyPress::Enter));
        assert!(!s.naming() && s.picker.is_some());
    });
}
#[test]
fn picker_owns_menu_and_composition() {
    window(|s| {
        load(s, "abc");
        s.handle(0, Event::Invoke(MenuAction::Palette(false)));
        s.handle(0, Event::Insert("n03".into()));
        let i = MENU
            .iter()
            .position(|e| e.action == MenuAction::Edit(Command::SelectAll))
            .unwrap();
        assert!(matches!(
            s.menu(i),
            Some(Event::Command(Command::SelectAll))
        ));
        let id = s.target();
        s.input(1, id, Call::Mark("ni".into(), 2..2, None));
        s.handle(2, Event::Key(KeyPress::Enter));
        assert!(s.picker.is_some());
        s.handle(3, Event::Invoke(MenuAction::View(Mode::Source)));
        assert_eq!(s.take_discard(), Some(id));
    });
}
#[test]
fn command_delivery_rechecks_owner() {
    for naming in [true, false] {
        window(|s| {
            load(s, "abc");
            if naming {
                s.handle(0, Event::Invoke(MenuAction::New(NodeKind::Doc)));
                s.handle(0, Event::Insert("half".into()));
                assert!(s.naming());
            } else {
                s.tabs.quitting = Some(1000);
            }
            let action = MenuAction::View(Mode::Source);
            assert!(s.available(action).is_err());
            s.handle(1, Event::Invoke(action));
            assert_ne!(s.active.panel.mode, Mode::Source);
        });
    }
    {
        window(|s| {
            load(s, "abc");
            let row = Action::Row(Id([3; 32]));
            s.focus_control(Some(row));
            s.side.chosen = Some(Id([3; 32]));
            s.sync_ui();
            let delete = MenuAction::Key(KeyPress::Delete);
            assert!(s.available(delete).is_ok());
            s.side.visible = false;
            assert!(s.available(delete).is_err());
        });
    }
}
#[test]
fn vanished_tree_focus_returns() {
    window(|s| {
        let id = Id([3; 32]);
        s.side.chosen = Some(id);
        s.focus_control(Some(Action::Row(id)));
        s.sync_ui();
        assert_eq!(s.focus, Some(Action::Row(id)));
        s.news(deve_client::TreeEvent::Changed(vec![id]));
        s.sync_ui();
        assert_eq!(s.focus, None);
    });
}
#[test]
fn disappearing_control_does_not_deliver_same_turn_input() {
    window(|s| {
        fixture::load(s, "abc");
        s.focus_control(Some(Action::Row(Id([3; 32]))));
        s.sync_ui();
        s.news(deve_client::TreeEvent::Changed(vec![Id([3; 32])]));
        s.sync_ui();
        s.handle(0, Event::Command(Command::Enter));
        s.input(0, s.target(), Call::Insert("x".into(), None));
        assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
        s.handle(0, Event::Press(430., 120., 1, false));
        s.handle(0, Event::Release);
        s.input(0, s.target(), Call::Key);
        s.input(0, s.target(), Call::Insert("again".into(), None));
        assert!(
            s.active
                .editor
                .as_ref()
                .unwrap()
                .view()
                .to_string()
                .contains("again")
        );
        s.handle(1, Event::Insert("x".into()));
        assert!(
            s.active
                .editor
                .as_ref()
                .unwrap()
                .view()
                .to_string()
                .contains('x')
        );
    });
}
#[test]
fn a_deliberate_move_ends_the_guard_of_a_lost_control() {
    window(|s| {
        fixture::load(s, "abc");
        let id = Id([3; 32]);
        s.focus_control(Some(Action::Row(id)));
        s.sync_ui();
        s.news(deve_client::TreeEvent::Changed(vec![id]));
        s.sync_ui();
        assert!(!s.document_input(0));
        // As opening a document from the tree or the palette does.
        s.focus_control(None);
        s.sync_ui();
        s.handle(0, Event::Insert("x".into()));
        let text = s.active.editor.as_ref().unwrap().view().to_string();
        assert!(text.contains('x'), "{text}");
    });
}
#[test]
fn retry_focus_returns() {
    fixture::window(|s| {
        fixture::load(s, "abc");
        for prior in [Some(Action::Sidebar), None] {
            s.focus_control(prior);
            s.page.paused = Some("LocalIo".into());
            s.sync_ui();
            let r = s
                .active
                .panel
                .widgets
                .iter()
                .find(|w| w.action == Action::Retry)
                .unwrap()
                .rect;
            s.handle(0, Event::Press(r.x + 3., r.y + 3., 1, false));
            s.handle(0, Event::Release);
            s.page.paused = None;
            s.sync_ui();
            assert_eq!(s.focus, prior);
        }
        s.handle(1, Event::Insert("ok".into()));
        assert!(
            s.active
                .editor
                .as_ref()
                .unwrap()
                .view()
                .to_string()
                .contains("ok")
        );
    });
}
#[test]
fn outline_hover_and_focus() {
    window(|s| {
        load(s, "# h\n\ntext");
        let r = s.panels()[9].frame.unwrap();
        let (x, y) = (r.x + 5., r.y + 20.);
        s.handle(0, Event::Hover(x, y, false));
        assert!(s.outline.due.is_some());
        s.handle(100, Event::Hover(x + 400., y, false));
        assert!(s.outline.due.is_none());
        s.active
            .editor
            .as_mut()
            .unwrap()
            .select(0, deve_editor::Selection::caret(deve_editor::Pos(9)));
        let id = s.target();
        s.input(100, id, Call::Mark("zhong".into(), 5..5, None));
        s.handle(101, Event::Press(x, y, 1, false));
        assert!(!s.active.composing() && s.outline.focus);
    });
}
