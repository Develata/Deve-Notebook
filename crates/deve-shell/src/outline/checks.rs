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
