use super::*;
use crate::fixture::*;

#[test]
fn focus_and_identity() {
    window(|s| {
        s.active.document = Some(
            s.client
                .as_ref()
                .unwrap()
                .open(
                    Address {
                        doc: s.doc,
                        branch: s.branch,
                    },
                    true,
                )
                .unwrap(),
        );
        let target = s.target();
        let row = Action::Row(s.doc);
        s.focus_control(Some(row));
        assert_eq!(s.input(0, target, Call::Key), Answer::None);
        assert_eq!(s.input(0, target, Call::Selected), Answer::None);
        s.handle(0, Event::Command(Command::SelectAll));
        assert!(s.active.editor.as_ref().unwrap().selection().is_empty());
        for now in [0, 100, 601] {
            s.handle(now, Event::Insert("x".into()));
            assert_eq!(
                poll(s, now),
                if now == 100 { None } else { Some(Effect::Beep) }
            );
        }
        assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "abc");
        s.handle(0, Event::Key(KeyPress::Escape));
        assert_eq!(s.focus, None);
        s.begin_name(Some(NodeKind::Doc));
        s.actions.created.push_back(([2; 16], Id([3; 32])));
        s.open_created();
        assert_eq!(s.actions.created.len(), 1);
        assert_eq!(
            s.input(0, target, Call::Insert("late".into(), None)),
            Answer::None
        );
        assert_eq!(s.actions.edit.as_ref().unwrap().entry.field.text(), "");
        s.handle(0, Event::Key(KeyPress::Escape));
        assert_eq!(s.focus, None);
        s.focus_control(Some(Action::Dismiss));
        s.sync_ui();
        assert_eq!(s.focus, None);
    });
}
#[test]
fn drag_deadlines() {
    window(|s| {
        let folder = Id([2; 32]);
        for event in [Event::Key(KeyPress::Escape), Event::Front(false)] {
            s.handle(0, Event::Press(50., 120., 1, false));
            s.handle(0, Event::Drag(50., 94.));
            assert!(s.actions.drag.is_some());
            s.handle(20, event);
            assert!(s.actions.drag.is_none() && s.held.is_none());
        }
        s.drag_tree(s.doc, 50., 105.);
        s.drag_tick(619);
        assert!(s.side.collapsed(folder));
        s.drag_tick(620);
        assert!(!s.side.collapsed(folder));
        let first = |s: &Shell| {
            s.active
                .panel
                .widgets
                .iter()
                .find(|w| w.role == Role::TreeItem)
                .unwrap()
                .action
        };
        let was = first(s);
        s.drag_tree(s.doc, 50., 630.);
        s.drag_tick(700);
        assert_ne!(first(s), was);
    });
}
#[test]
fn current_tree() {
    window(|s| {
        assert!(!s.send_tree(Cmd::Delete { node: Id([66; 32]) }));
        assert!(s.tree.as_mut().unwrap().try_next().is_none());
        s.active.trashed = true;
        s.check_trash();
        assert!(!s.active.trashed);
        s.side.scroll(26., 1);
        s.side.update(s.tree.as_ref().unwrap(), Some(&[s.doc]));
        assert!(s.side.widgets(4).all(|w| w.action != Action::Row(s.doc)));
    });
}
#[test]
fn offer_ids_follow_the_subject() {
    window(|s| {
        let ids = |s: &mut Shell| {
            s.sync_ui();
            present(s, PanelId::Status);
            s.accessibility()
                .nodes
                .into_iter()
                .filter_map(|(id, n)| {
                    matches!(n.label(), Some("Put Back" | "Dismiss")).then_some(id)
                })
                .collect::<Vec<_>>()
        };
        s.actions.trash = Some((Id([3; 32]), Id::ROOT));
        let first = ids(s);
        assert_eq!(first.len(), 2);
        assert_eq!(first, ids(s));
        s.actions.trash = Some((Id([4; 32]), Id::ROOT));
        let second = ids(s);
        assert!(second.iter().all(|id| !first.contains(id)));
        for id in first {
            s.accessible_action(
                1,
                accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_node: id,
                    target_tree: accesskit::TreeId::ROOT,
                    data: None,
                },
            );
        }
        assert_eq!(s.actions.trash, Some((Id([4; 32]), Id::ROOT)));
        assert!(s.actions.pending.is_empty());
    });
}
#[test]
fn dismiss_does_not_follow_the_next_notice() {
    for replace in [false, true] {
        window(|s| {
            let show = |s: &mut Shell| {
                s.sync_ui();
                present(s, PanelId::Status);
                s.accessibility()
                    .nodes
                    .into_iter()
                    .find(|(_, n)| n.label() == Some("Dismiss"))
                    .unwrap()
                    .0
            };
            s.actions.notice(None, "same".into());
            s.actions.notice(None, "same".into());
            let old = show(s);
            let r = s.active.panel.widget(old.0).unwrap().rect;
            s.handle(0, Event::Press(r.x + 5., r.y + 5., 1, false));
            if replace {
                s.actions.dismiss();
            }
            let next = show(s);
            s.handle(1, Event::Release);
            assert_eq!(s.actions.notices.len(), 1);
            assert_eq!(old != next, replace);
            show(s);
            s.accessible_action(
                2,
                accesskit::ActionRequest {
                    action: accesskit::Action::Click,
                    target_node: old,
                    target_tree: accesskit::TreeId::ROOT,
                    data: None,
                },
            );
            assert_eq!(s.actions.notices.len(), 1);
        })
    }
}
#[test]
fn receipts() {
    window(|s| {
        let id = [3; 16];
        s.actions.loaded = true;
        s.actions
            .done
            .insert(id, (s.doc, Cmd::Delete { node: s.doc }, Id::ROOT));
        s.reconcile(false);
        assert!(s.actions.ready.is_empty());
        assert!(s.actions.trash.is_none(), "the tree does not show it yet");
        s.actions.notice(None, "problem".into());
        s.sync_ui();
        let p = s.panels()[PanelId::Status as usize];
        s.presented(p);
        assert!(!s.actions.notices[0].presented);
        s.action(Action::Dismiss);
        assert_eq!(s.actions.notices.len(), 1);
        s.actions.notices[0].restore = Some(s.doc);
        s.handle(0, Event::Key(KeyPress::Escape));
        s.actions.dismiss();
        assert!(s.actions.destination.is_none());
        s.actions.pending.push_back((
            id,
            Pending {
                cmd: Cmd::Delete { node: s.doc },
                since: 0,
                durable: false,
                parent: None,
                abandoning: false,
                waived: false,
                delay: None,
            },
        ));
        s.actions.offline = true;
        s.sync_ui();
        assert!(s.active.panel.widgets.iter().any(|w| w.name == "… n01"));
        assert!(!matches!(
            s.actions.message(EN, 20000).unwrap().1,
            Action::Abandon(_)
        ));
        assert!(!s.send_tree(Cmd::Delete { node: s.doc }));
        assert!(s.actions.local.is_none());
        assert!(!s.send_tree(Cmd::Move {
            node: s.doc,
            dst: s.doc
        }));
        assert_eq!(s.actions.local.as_deref(), Some(msg::problem::cycle(EN)));
        s.actions.local = None;
        assert!(!s.send_tree(Cmd::Delete { node: Id([60; 32]) }));
        assert_eq!(
            s.actions.local.as_deref(),
            Some(msg::problem::item_missing(EN))
        );
        assert!(!s.send_tree(Cmd::Create {
            kind: NodeKind::Doc,
            parent: Id([60; 32]),
            name: "x".into()
        }));
        assert_eq!(
            s.actions.local.as_deref(),
            Some(msg::problem::item_missing(EN))
        );
    });
}
#[test]
fn cancelled_click_and_drag() {
    window(|s| {
        s.held = Some(Action::Row(Id([60; 32])));
        s.actions.local = Some("old".into());
        s.actions.destination = Some(s.doc);
        s.handle(0, Event::Release);
        assert_eq!(s.actions.destination, Some(s.doc));
        s.actions.drag = Some(Drag {
            node: s.doc,
            x: 0.,
            y: 0.,
            over: Some(s.doc),
            edge: None,
            expand: None,
        });
        s.handle(0, Event::Release);
        assert_eq!(s.actions.local.as_deref(), Some("old"));
        s.actions.edit = Some(Edit {
            entry: Entry::new(Control::new("n01")),
            node: s.doc,
            create: None,
            original: "n01".into(),
        });
        assert!(s.finish_name(false));
        assert!(s.actions.pending.is_empty());
    });
}
