use super::*;
use crate::fixture::*;
fn load(s: &mut Shell, text: &str) {
    s.active.editor = Some(Editor::open(start(text), 0).unwrap());
    s.active.refresh(Scroll::Keep, false);
    s.sync_ui();
}
#[test]
fn hover_sleeps() {
    window(|s| {
        assert!(s.panels()[9].frame.is_none());
        load(s, "# First\n\n## Second");
        s.handle(0, Event::Hover(276., 66., false));
        assert_eq!(s.next_wake(), Some(300));
        s.handle(220, Event::Hover(276., 69., false));
        poll(s, 299);
        assert!(!s.outline.open);
        poll(s, 300);
        assert!(s.outline.open);
        assert!(s.outline.due.is_none());
        s.handle(305, Event::Hover(701., 45., false));
        assert_eq!(s.outline.due, Some(805));
        poll(s, 804);
        assert!(s.outline.open);
        poll(s, 805);
        assert!(!s.outline.open);
        assert!(s.outline.due.is_none());
        s.handle(900, Event::Press(276., 50., 1, false));
        assert!(s.outline.open);
        s.handle(901, Event::Key(K::Escape));
        assert!(!s.outline.open);
    })
}
#[test]
fn outline_once() {
    window(|s| {
        let large = (0..5000)
            .map(|i| format!("{} H{i}\n\n", if i % 100 == 0 { "#" } else { "###" }))
            .collect::<String>();
        load(s, &large);
        let reads = s.active.panel.reads;
        for t in 0..10 {
            s.handle(t, Event::Scroll(0., 5.));
        }
        assert_eq!(s.active.panel.reads, reads);
        assert_eq!(s.active.panel.headings.len(), 5000);
        assert_eq!(s.active.panel.marks.len(), 50);
        s.handle(12, Event::Invoke(MenuAction::Outline));
        s.handle(13, Event::Wheel(300., 100., 1000.));
        assert!(s.outline.first > 0);
        assert!(s.active.panel.widgets.len() < 100);
    })
}
#[test]
fn pin_and_jump() {
    window(|s| {
        let text = format!("Start\n\n# One\n\n## Two\n\n{}", "abc\n\n".repeat(80));
        load(s, &text);
        assert_eq!(s.active.panel.current, None);
        s.handle(0, s.binding("⇧⌘O", false).unwrap());
        assert!(s.outline.focus);
        s.handle(1, s.binding("↓", false).unwrap());
        s.handle(2, s.binding("↵", false).unwrap());
        assert_eq!(
            s.active.editor.as_ref().unwrap().selection().head.0,
            text.find("##").unwrap() as u32
        );
        assert_eq!(s.active.panel.current, Some(1));
        assert!(!s.outline.open);
        s.handle(3, Event::Invoke(MenuAction::Pin));
        for (w, pinned) in [(900., true), (899., false), (1100., true)] {
            s.handle(4, Event::Resize(w, 640., 1.));
            assert_eq!(s.active.panel.column(), pinned);
            assert!(s.panels()[0].frame.unwrap().width >= 400.);
        }
    })
}
#[test]
fn focus_blocks_document_commands() {
    use deve_editor::{Pos, Selection};
    window(|s| {
        crate::fixture::load(s, "# One\n\nword\n\n# Two");
        let sel = Selection {
            anchor: Pos(7),
            head: Pos(11),
        };
        s.active.editor.as_mut().unwrap().select(0, sel);
        s.active.refresh(Scroll::Keep, false);
        s.handle(0, Event::Invoke(MenuAction::Outline));
        for cmd in [
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::SelectAll,
        ] {
            assert!(s.outline.focus);
            assert!(s.available(MenuAction::Edit(cmd)).is_err());
            s.handle(1, Event::Invoke(MenuAction::Edit(cmd)));
            s.handle(1, Event::Command(cmd));
            assert!(s.active.effect.is_none() && s.active.clipboard.is_none());
            assert_eq!(s.active.editor.as_ref().unwrap().selection(), sel);
        }
    });
}
#[test]
fn choice_tracks_the_heading() {
    use deve_editor::{Pos, Revision};
    for (at, len, expected) in [(0, 0, "Two"), (0, 7, "Two"), (7, 7, "Three")] {
        window(|s| {
            load(s, "# One\n\n# Two\n\n# Three\n\nend");
            s.handle(0, Event::Invoke(MenuAction::Outline));
            s.handle(1, Event::Key(K::Down));
            present(s, PanelId::Outline);
            let prior = s.accessibility().focus;
            let e = s.active.editor.as_mut().unwrap();
            let mut b = deve_editor::Builder::new(e.view().len());
            if len == 0 {
                b.insert(
                    Pos(at),
                    "# Zero\n\n",
                    deve_editor::Name {
                        run: deve_editor::RunId([7; 32]),
                        offset: 0,
                    },
                )
                .unwrap();
            } else {
                b.delete(Pos(at), len).unwrap();
            }
            e.take(
                2,
                HostEvent::Changed {
                    from: Revision(0),
                    to: Revision(1),
                    changes: b.finish().unwrap(),
                    answer: None,
                },
            );
            s.active.refresh(Scroll::Keep, false);
            s.sync_ui();
            assert!(
                s.active
                    .panel
                    .widgets
                    .iter()
                    .any(|w| w.focus && w.name == expected)
            );
            assert_eq!(s.accessibility().focus == prior, at != 7);
            if at == 7 {
                s.handle(3, Event::Key(K::Enter));
                assert!(s.outline.focus);
            }
            present(s, PanelId::Outline);
            s.handle(4, Event::Key(K::Enter));
            let e = s.active.editor.as_ref().unwrap();
            assert!(
                e.view().to_string()[e.selection().head.0 as usize..]
                    .starts_with(&format!("# {expected}"))
            );
        });
    }
}
