use super::*;
use crate::fixture::*;
use deve_editor::{Pos, Selection};

#[test]
fn limit_and_saved_mode() {
    window(|s| {
        let id = Id([5; 32]);
        s.tabs.pending = Some(id);
        s.tabs.asleep.insert(id, Place::default());
        s.tabs.asleep.get_mut(&id).unwrap().mode = Mode::Split;
        for i in [2, 3] {
            s.tabs.background.push((Id([i; 32]), other(s)));
        }
        s.try_open();
        assert_eq!(s.tabs.pending, Some(id));
        assert!(s.tabs.asleep.contains_key(&Id([2; 32])));
        s.tabs.background.remove(0);
        s.try_open();
        assert_eq!(s.active.panel.mode, Mode::Split);
    });
}
#[test]
fn holds() {
    window(|s| {
        let o = &mut s.active;
        assert!(!o.pinned());
        o.failed = true;
        assert!(o.pinned());
        o.failed = false;
        o.retry = true;
        assert!(o.pinned());
        o.retry = false;
        o.clipboard = Some((
            Ticket(Default::default()),
            Command::Paste,
            0,
            Selection::caret(Pos(0)),
        ));
        assert!(o.pinned());
        o.clipboard = None;
        let mut c = Control::new("");
        c.input(Call::Mark("ni".into(), 0..0, None), 10);
        o.input.composing = Some(c.field);
        assert!(o.pinned());
        o.input.composing = None;
        o.input.refused.push_back("word".into());
        assert!(o.pinned());
        let mut a = start("abc");
        o.input.include(&mut a.earlier);
        o.input.refused.clear();
        o.editor = Some(Editor::open(a, 0).unwrap());
        assert!(o.pinned());
        o.editor = Some(Editor::open(start("abc"), 0).unwrap());
        let e = o.editor.as_mut().unwrap();
        e.insert(0, "x").unwrap();
        e.end_step(0);
        assert!(o.pinned());
    });
}
#[test]
fn places() {
    window(|s| {
        for (a, b) in [(2, 1), (0, 3), (3, 3)] {
            let sel = Selection {
                anchor: Pos(a),
                head: Pos(b),
            };
            s.active.editor.as_mut().unwrap().select(0, sel);
            let place = Place::save(&mut s.active);
            let mut e = Editor::open(start("abc"), 0).unwrap();
            place.restore(&mut e, 0);
            assert_eq!(e.selection(), sel);
        }
    });
}
fn other(s: &Shell) -> Opening {
    let mut o = Opening::new(None, s.active.panel.resources.clone(), EN);
    o.editor = Some(Editor::open(start("xyz"), 0).unwrap());
    o
}
#[test]
fn cancelled_vote_forgets_layout() {
    window(|s| {
        let id = Id([3; 32]);
        s.tabs.order.push(id);
        s.tabs.asleep.insert(id, Place::default());
        s.prepare_quit(0);
        s.resolve_quit(false);
        s.close_tab(id);
        assert!(!s.tabs.order.contains(&id));
        s.active.effect = Some(Effect::Stay);
        assert_eq!(poll(s, 1), Some(Effect::Stay));
        assert!(!s.tabs.order.contains(&id));
    })
}
#[test]
fn refusal_stops_quit() {
    window(|s| {
        let id = Id([2; 32]);
        let mut o = other(s);
        o.effect = Some(Effect::Stay);
        s.tabs.asleep.insert(id, Place::default());
        s.tabs.background.push((id, o));
        s.tabs.quitting = Some(10);
        s.tabs.pending = Some(Id([5; 32]));
        s.tabs.replacing = true;
        assert_eq!(poll(s, 1), Some(Effect::Stay));
        assert_eq!(s.doc, id);
        assert!(s.tabs.available());
        assert!(!s.tabs.asleep.contains_key(&id));
        assert!(!s.tabs.replacing);
    });
}
#[test]
fn background() {
    window(|s| {
        let id = Id([2; 32]);
        let mut o = other(s);
        o.idle_at = Some(3);
        o.effect = Some(Effect::Read(Ticket(Default::default())));
        s.tabs.background.push((id, o));
        assert_eq!(s.tabs.wake(), Some(3));
        assert!(matches!(poll(s, 1), Some(Effect::Read(_))));
        s.tabs.background[0].1.document = Some(
            s.client
                .as_ref()
                .unwrap()
                .open(
                    Address {
                        branch: s.branch,
                        doc: id,
                    },
                    true,
                )
                .unwrap(),
        );
        s.quit(2);
        assert!(s.tabs.background[0].1.leaving());
        s.doc = Id::ROOT;
        assert_ne!(poll(s, 2), Some(Effect::Quit));
    });
}
#[test]
fn late_answer() {
    window(|s| {
        let id = Id([3; 32]);
        let old = s.target();
        s.active.handle(0, Event::Command(Command::Paste));
        let Some(Effect::Read(t)) = s.active.effect.take() else {
            panic!()
        };
        s.switch(id, other(s));
        assert!(s.live_target(old));
        s.handle(0, Event::Pasted(t, Some("!".into())));
        assert_eq!(s.active.editor.as_ref().unwrap().view().to_string(), "xyz");
        assert_eq!(
            s.tabs.background[0]
                .1
                .editor
                .as_ref()
                .unwrap()
                .view()
                .to_string(),
            "!abc"
        );
    });
}
#[test]
fn switch_ends_input() {
    window(|s| {
        let old = s.target();
        let mut c = Control::new("");
        c.input(Call::Mark("ni".into(), 0..0, None), 10);
        s.active.input.composing = Some(c.field);
        s.active.front = true;
        s.switch(Id([3; 32]), other(s));
        assert_eq!(s.take_discard(), Some(old));
        let o = &s.tabs.background[0].1;
        assert!(!o.front && !o.composing());
    });
}
#[test]
fn tab_order() {
    window(|s| {
        let id = Id([3; 32]);
        s.tabs.order.push(id);
        s.tabs.asleep.insert(id, Place::default());
        s.sync_ui();
        s.handle(0, Event::Middle(480., 14.));
        assert_eq!(s.tabs.order, [s.doc]);
        s.tabs.order.push(id);
        s.tabs.pending = Some(Id([4; 32]));
        s.tabs.replacing = true;
        s.active.effect = Some(Effect::Quit);
        poll(s, 0);
        assert_eq!(s.tabs.order, [Id([4; 32]), id]);
    });
}
#[test]
fn switch_resets_outline_and_carries_theme() {
    window(|s| {
        crate::fixture::load(s, "# A");
        s.handle(0, Event::Appearance(true, false));
        s.handle(0, Event::Invoke(MenuAction::Outline));
        assert!(s.outline.focus);
        let theme = s.active.panel.theme;
        let mut next = other(s);
        next.editor = Some(Editor::open(start("# B"), 0).unwrap());
        s.switch(Id([3; 32]), next);
        s.sync_ui();
        assert!(!s.outline.focus);
        assert!(s.active.panel.theme == theme);
    });
}
#[test]
fn late_tab_renews_palette() {
    window(|s| {
        load(s, "abc");
        s.handle(0, Event::Invoke(MenuAction::Palette(false)));
        s.handle(0, Event::Insert("n05".into()));
        s.switch(Id([3; 32]), other(s));
        s.sync_ui();
        assert!(
            s.active
                .panel
                .widgets
                .iter()
                .any(|w| matches!(w.action, Action::Result(_)) && !w.disabled)
        );
        s.handle(1, Event::Key(KeyPress::Enter));
        assert!(s.picker.is_none());
    });
}
