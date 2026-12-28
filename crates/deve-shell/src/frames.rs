//! Offscreen window composites. Set DEVE_WINDOW_PICTURES to export RGB frames.
use super::*;
use std::io::Write;
const W: usize = 1140;
const H: usize = 660;
fn picture(s: &mut Shell) -> Vec<u8> {
    let mut rgb = vec![0; W * H * 3];
    for i in [0, 1, 2, 3, 5, 6, 7, 9, 8, 4] {
        let layer = s.panels()[i];
        let Some(r) = layer.frame else { continue };
        let w = r.width.round() as usize;
        let mut buf = vec![0; 4 * w * r.height.round() as usize];
        s.draw(layer.id, &mut buf, w as u32).unwrap();
        for (j, p) in buf.chunks_exact(4).enumerate() {
            let k = 3 * ((r.y.round() as usize + j / w) * W + r.x.round() as usize + j % w);
            rgb[k..k + 3].copy_from_slice(&p[..3])
        }
        s.presented(layer)
    }
    assert!(
        rgb.chunks_exact(3).all(|p| p.iter().any(|c| *c != 0)),
        "unpainted window region"
    );
    rgb
}
#[test]
fn window_frames() {
    let out = std::env::var_os("DEVE_WINDOW_PICTURES").map(std::path::PathBuf::from);
    let fonts: Vec<_> = std::env::var_os("DEVE_SHELL_FONT")
        .into_iter()
        .chain(std::env::var_os("DEVE_SYMBOL_FONT"))
        .map(|p| Font {
            data: std::sync::Arc::new(std::fs::read(p).unwrap()),
            index: 0,
        })
        .collect();
    for (locale, lang) in [(Locale::En, "en"), (Locale::ZhCn, "zh")] {
        for (dark, theme) in [(false, "light"), (true, "dark")] {
            fixture::window(|s| {
                s.active.lang = Lang { locale, ..EN };
                s.active.panel.lang = s.active.lang;
                s.side = sidebar::Sidebar::new(str::cmp);
                let (folder, names, text) = if locale == Locale::En {
                    (
                        "Fieldwork",
                        [
                            "Shorebirds",
                            "Tide chart",
                            "Migration",
                            "Observations",
                            "Reading notes",
                        ],
                        "# Shorebirds\n\nThe first flock arrived just before sunrise.\n\n## North inlet\n\nThree curlews fed along the waterline.\n\n### Low tide\n\nCompare the [tide chart](Tide%20chart) with yesterday’s notes.\n\n## Salt marsh\n\nThe reeds sheltered a pair of herons.\n\n## Next visit\n\nBring a longer lens.",
                    )
                } else {
                    (
                        "野外记录",
                        ["滨鸟观察", "潮汐表", "迁徙路线", "观测数据", "阅读笔记"],
                        "# 滨鸟观察\n\n日出前，第一群鸟飞到了河口。\n\n## 北岸\n\n三只杓鹬沿着水边觅食。\n\n### 退潮\n\n对照[潮汐表](潮汐表)和昨天的笔记。\n\n## 盐沼\n\n芦苇丛里藏着两只苍鹭。\n\n## 下次考察\n\n带上长焦镜头。",
                    )
                };
                let dir = Id([10; 32]);
                s.side.insert(&deve_model::wire::Node {
                    id: dir,
                    parent: Id::ROOT,
                    kind: NodeKind::Dir,
                    name: folder.into(),
                });
                for (i, name) in names.into_iter().enumerate() {
                    s.side.insert(&deve_model::wire::Node {
                        id: Id([i as u8 + 1; 32]),
                        parent: dir,
                        kind: NodeKind::Doc,
                        name: name.into(),
                    });
                }
                s.side.arrange();
                s.side.expand(dir);
                s.side.chosen = Some(s.doc);
                s.tabs.order.extend([Id([2; 32]), Id([3; 32])]);
                s.recent = vec![s.doc, Id([2; 32])];
                s.active.editor = Some(Editor::open(fixture::start(text), 0).unwrap());
                s.handle(0, Event::Resize(W as f32, H as f32, 1.));
                s.set_fonts(fonts.clone()).unwrap();
                s.handle(0, Event::Appearance(dark, false));
                s.handle(0, Event::Mode(Mode::Preview));
                let mut previous = None;
                for (name, event) in [
                    ("marks", Event::Wake),
                    ("list", Event::Invoke(MenuAction::Outline)),
                    ("pinned", Event::Invoke(MenuAction::Pin)),
                    ("documents", Event::Invoke(MenuAction::Palette(false))),
                    ("commands", Event::Invoke(MenuAction::Palette(true))),
                ] {
                    s.handle(1, event);
                    if name == "commands" {
                        s.handle(2, Event::Insert("view".into()))
                    }
                    let pixels = picture(s);
                    assert!(previous.as_ref() != Some(&pixels), "{name}");
                    if let Some(dir) = &out {
                        let mut f =
                            std::fs::File::create(dir.join(format!("{lang}-{theme}-{name}.ppm")))
                                .unwrap();
                        write!(f, "P6\n{W} {H}\n255\n").unwrap();
                        f.write_all(&pixels).unwrap();
                    }
                    previous = Some(pixels);
                }
            })
        }
    }
}
