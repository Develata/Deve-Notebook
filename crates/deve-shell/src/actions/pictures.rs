//! Level 1. Supply a font file and an output directory to inspect the frames.
use super::*;
use deve_model::wire::Node;

fn bar(o: &mut Opening, a: &Actions) -> Vec<u8> {
    let mut list = Vec::new();
    status_widgets(&mut list, &o.panel, true, a.bar(o, None));
    o.panel.widgets(list, true, "Page".into());
    let r = o.panel.layers[PanelId::Status as usize].frame.unwrap();
    let mut pixels = vec![0; r.width as usize * r.height as usize * 4];
    o.panel
        .draw(PanelId::Status, &mut pixels, r.width as u32)
        .unwrap();
    assert!(pixels.chunks_exact(4).any(|p| p[0] < 150));
    pixels
}

#[test]
fn document_warnings_own_the_drawn_bar() {
    use deve_editor::{Access, Names, Revision, Start, Text};
    let resources = std::rc::Rc::new(std::cell::RefCell::new(
        Resources::new(vec![], Limits::default()).unwrap(),
    ));
    for locale in [Locale::En, Locale::ZhCn] {
        let l = Lang { locale, ..EN };
        let clear = Actions::default();
        let mut notice = Actions::default();
        notice.notice(None, m::key_changed(l).into());
        let mut open = Actions::default();
        open.pending.push_back((
            [1; 16],
            Pending {
                cmd: Cmd::Rename {
                    node: Id([1; 32]),
                    name: "Chapter".into(),
                },
                since: 0,
                durable: true,
                parent: None,
                abandoning: false,
                waived: false,
                delay: None,
            },
        ));
        let trash = Actions {
            trash: Some((Id([2; 32]), Id::ROOT)),
            ..Default::default()
        };
        for cause in ["undo", "lost", "refused", "disk"] {
            let mut o = Opening::new(None, resources.clone(), l);
            let mut e = Editor::open(
                Start::new(Revision(0), Text::default(), Names::default()),
                0,
            )
            .unwrap();
            e.take(0, HostEvent::Access(Access::ReadWrite));
            e.insert(0, "word").unwrap();
            e.end_step(0);
            assert!(e.undo(0).unwrap());
            o.editor = Some(e);
            o.handle(0, Event::Resize(1400., 640., 1.));
            let ordinary = bar(&mut o, &clear);
            match cause {
                "undo" => {
                    o.leave_by = Some(0);
                    o.try_close();
                    assert_eq!(o.effect.take(), Some(Effect::Stay));
                }
                "lost" => {
                    o.editor.as_mut().unwrap().take(
                        1,
                        HostEvent::Closed {
                            code: "Offline".into(),
                        },
                    );
                }
                "refused" => o.input.refused.push_back("word".into()),
                _ => o.retry = true,
            }
            o.say();
            let warning = bar(&mut o, &clear);
            assert!(warning != ordinary, "{locale:?} {cause}");
            for (cover, a) in [("notice", &notice), ("pending", &open), ("trash", &trash)] {
                assert!(
                    bar(&mut o, a) == warning,
                    "{locale:?} {cause} under {cover}"
                );
            }
            if cause == "undo" {
                assert!(o.editor.as_mut().unwrap().redo(1).unwrap());
                o.say();
                for a in [&notice, &open, &trash] {
                    // A queued redo does not supersede the unanswered undo.
                    assert!(bar(&mut o, a) == warning, "first warning was displaced");
                }
            }
        }
    }
}

#[test]
fn long_name_keeps_close_sentence() {
    crate::fixture::window(|s| {
        s.handle(0, Event::Resize(640., 640., 1.));
        for locale in [Locale::En, Locale::ZhCn] {
            let l = Lang { locale, ..EN };
            let o = &mut s.active;
            o.lang = l;
            o.panel.lang = l;
            let mut a = Actions::default();
            let name = if locale == Locale::En {
                "W".repeat(255)
            } else {
                "名".repeat(85)
            };
            a.loss([1; 16], m::uncertain(l, m::menu::create_folder(l), &name));
            let before = bar(o, &a);
            a.leave(l, &s.side, true);
            assert!(bar(o, &a) != before);
        }
    });
}
#[test]
fn quit_waits_for_disk_not_the_host() {
    let side = sidebar::Sidebar::new(str::cmp);
    for abandoning in [false, true] {
        let mut a = Actions::default();
        a.pending.push_back((
            [3; 16],
            Pending {
                cmd: Cmd::Rename {
                    node: Id([2; 32]),
                    name: "page".into(),
                },
                since: 0,
                durable: abandoning,
                parent: None,
                abandoning,
                waived: false,
                delay: None,
            },
        ));
        assert_eq!(a.leave(EN, &side, false), None);
        assert_eq!(a.leave(EN, &side, true), Some(Effect::Stay));
        let text = a.message(EN, 1000).unwrap().0;
        assert!(text.contains("may not be saved") && text.contains("page"));
        a.confirm_quit();
        assert!(a.writing());
        a.notices[0].presented = true;
        a.confirm_quit();
        assert_eq!(a.leave(EN, &side, false), Some(Effect::Quit));
        let p = &mut a.pending[0].1;
        p.waived = false;
        p.abandoning = false;
        p.durable = true;
        assert_eq!(a.leave(EN, &side, false), Some(Effect::Quit));
    }
}

#[test]
fn tree_and_tabs_in_both_languages() {
    let out = std::env::var_os("DEVE_SHELL_PICTURES").map(std::path::PathBuf::from);
    let fonts = std::env::var_os("DEVE_SHELL_FONT")
        .into_iter()
        .map(|path| Font {
            data: std::sync::Arc::new(std::fs::read(path).unwrap()),
            index: 0,
        })
        .collect();
    let mut panel = Panel::new(
        std::rc::Rc::new(std::cell::RefCell::new(
            Resources::new(fonts, Limits::default()).unwrap(),
        )),
        String::new(),
    );
    panel.resize(1224., 520., 1.);
    let mut side = sidebar::Sidebar::new(str::cmp);
    let mut tabs = tabs::Tabs::default();
    let mut parent = Id::ROOT;
    for i in 1..=14 {
        let folder = i <= 6;
        let id = Id([i; 32]);
        let title = match i {
            1..=6 => format!("Section {i}"),
            7 | 8 => "A very long chapter title · 同名笔记".into(),
            _ => format!("Note {i}"),
        };
        side.insert(&Node {
            id,
            parent,
            kind: if folder { NodeKind::Dir } else { NodeKind::Doc },
            name: title.into(),
        });
        if folder {
            side.expand(id);
            parent = id
        } else {
            tabs.order.push(id)
        }
    }
    let id = tabs.order[1];
    side.choose(id);
    let mut frames = std::collections::BTreeSet::new();
    for locale in [Locale::En, Locale::ZhCn] {
        let l = Lang { locale, ..EN };
        panel.lang = l;
        for case in [
            "sending",
            "abandon",
            "done",
            "refused",
            "unknown",
            "not-carried-out",
        ] {
            let mut a = Actions::default();
            match case {
                "sending" | "abandon" => a.pending.push_back((
                    [1; 16],
                    Pending {
                        cmd: Cmd::Rename {
                            node: id,
                            name: "Chapter".into(),
                        },
                        since: 0,
                        durable: true,
                        parent: Some(parent),
                        abandoning: false,
                        waived: false,
                        delay: None,
                    },
                )),
                "done" => {}
                "refused" => a.notice(None, refusal(l, "InvalidName")),
                "unknown" => a.notice(None, m::key_changed(l).into()),
                _ => a.notice(None, m::unknown(l).into()),
            }
            let mut list = vec![Widget::new(
                Action::Label,
                Role::Label,
                m::title(l),
                [8., 43., 100., 31.],
            )];
            list.extend(side.widgets(16));
            tabs.widgets(&mut list, &side, &panel, id);
            assert_eq!(list.iter().filter(|w| w.role == Role::Tab).count(), 8);
            assert_eq!(list[8].hint, "08080808");
            status_widgets(
                &mut list,
                &panel,
                true,
                a.message(l, if case == "abandon" { 10000 } else { 0 }),
            );
            panel.widgets(list, true, side.path(id));
            let mut rgb = vec![248u8; 1224 * 520 * 3];
            for layer in [PanelId::Sidebar, PanelId::Tabs, PanelId::Status] {
                let r = panel.layers[layer as usize].frame.unwrap();
                let w = r.width as usize;
                let mut bytes = vec![0; 4 * w * r.height as usize];
                panel.draw(layer, &mut bytes, w as u32).unwrap();
                assert!(bytes.chunks_exact(4).any(|p| p[0] < 150));
                for (j, p) in bytes.chunks_exact(4).enumerate() {
                    let k = 3 * ((r.y as usize + j / w) * 1224 + r.x as usize + j % w);
                    rgb[k..k + 3].copy_from_slice(&p[..3]);
                }
            }
            if let Some(dir) = &out {
                use std::io::Write;
                let mut f =
                    std::fs::File::create(dir.join(format!("shell-4-{locale:?}-{case}.ppm")))
                        .unwrap();
                f.write_all(b"P6\n1224 520\n255\n").unwrap();
                f.write_all(&rgb).unwrap();
            }
            assert!(frames.insert(rgb), "{locale:?} {case}");
        }
    }
}
#[test]
fn stay_preserves_every_tab_and_cancels_the_deadline() {
    use crate::fixture::*;
    for waiting in [false, true] {
        window(|s| {
            load(s, "abc");
            let id = s.doc;
            if waiting {
                let e = s.active.editor.as_mut().unwrap();
                e.insert(0, "letter").unwrap();
                e.end_step(0);
                let _ = e.requests();
            }
            s.open_tab(Id([3; 32]), true);
            s.actions.loss([2; 16], "given".into());
            s.handle(0, Event::Close);
            if waiting {
                assert!(s.tabs.background[0].1.waiting());
                assert_eq!(poll(s, 100), None);
            }
            assert_eq!(poll(s, 1000), Some(Effect::Stay));
            assert_eq!(s.tabs.background[0].0, id);
            for o in [&s.active, &s.tabs.background[0].1] {
                assert!(!o.leaving() && o.document.is_some());
            }
            present(s, PanelId::Status);
            s.actions.dismiss();
            poll(s, 2000);
            assert_eq!(s.tabs.background[0].0, id);
            assert!(!s.tabs.background[0].1.leaving());
        });
    }
}
#[test]
fn pending_row_is_busy() {
    crate::fixture::window(|s| {
        let node = Id([3; 32]);
        s.focus_control(Some(Action::Row(node)));
        s.actions.pending.push_back((
            [1; 16],
            Pending {
                cmd: Cmd::Rename {
                    node,
                    name: "Chapter".into(),
                },
                since: 0,
                durable: true,
                parent: None,
                abandoning: false,
                waived: false,
                delay: None,
            },
        ));
        assert!(s.available(MenuAction::Key(KeyPress::Delete)).is_err());
    });
}
#[test]
fn a_created_document_opens_once_the_tree_has_it() {
    crate::fixture::window(|s| {
        let (id, doc) = ([3; 16], Id([70; 32]));
        s.actions.loaded = true;
        s.actions.done.insert(
            id,
            (
                doc,
                Cmd::Create {
                    parent: Id::ROOT,
                    kind: NodeKind::Doc,
                    name: "new".into(),
                },
                Id::ROOT,
            ),
        );
        s.reconcile(true);
        assert!(s.actions.done.is_empty());
        s.open_created();
        assert_ne!(s.doc, doc, "a snapshot from before the receipt");
        s.side.insert(&deve_model::wire::Node {
            id: doc,
            parent: Id::ROOT,
            kind: NodeKind::Doc,
            name: "new".into(),
        });
        s.open_created();
        assert_eq!(s.doc, doc);
        assert!(s.actions.created.is_empty());
    });
}
