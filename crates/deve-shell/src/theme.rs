use deve_render::{Color, Palette};
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Theme {
    pub body: Palette,
    pub bar: Color,
    pub chosen: Color,
    pub selection: Color,
}
fn rgb(x: u32) -> Color {
    let [_, r, g, b] = x.to_be_bytes();
    [r, g, b, 255]
}
impl Theme {
    pub fn new(dark: bool, high: bool) -> Self {
        let pair = |day, night| rgb(if dark { night } else { day });
        let paper = pair(0xfcfaf6, 0x232321);
        let text = pair(0x2d2a25, 0xe2dfd6);
        let faint = if high { text } else { pair(0x555149, 0xc5c1b8) };
        let link = pair(0x244e79, 0x9dccff);
        let error = pair(0x922c21, 0xffa392);
        let rule = if high { text } else { pair(0xd7d3cc, 0x565550) };
        let good = pair(0x265932, 0x97d9a3);
        let warning = pair(0x734400, 0xf0c276);
        let body = Palette {
            paper,
            text,
            faint,
            link,
            code: text,
            panel: pair(0xf2efe9, 0x30302d),
            rule,
            error,
            accent: link,
            alerts: [link, good, link, warning, error],
            placeholder: faint,
            floating: paper,
            dimmed: 255,
        };
        Self {
            body,
            bar: pair(0xf4f1eb, 0x2a2a28),
            chosen: pair(0xe5e0d6, 0x3b3a36),
            selection: pair(0xcce0ef, 0x334256),
        }
    }
}
#[test]
fn contrast() {
    fn light(c: Color) -> f64 {
        let linear = |x: u8| {
            let v = f64::from(x) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
    }
    for dark in [false, true] {
        for high in [false, true] {
            let Theme {
                body,
                bar,
                chosen,
                selection,
            } = Theme::new(dark, high);
            let Palette {
                paper,
                panel,
                floating,
                text,
                faint,
                link,
                code,
                rule,
                error,
                accent,
                alerts,
                placeholder,
                dimmed: _,
            } = body;
            for bg in [paper, panel, floating, bar, chosen, selection] {
                for fg in [text, faint, link, code, error, accent, placeholder]
                    .into_iter()
                    .chain(alerts)
                    .chain(high.then_some(rule))
                {
                    let (x, y) = (light(fg), light(bg));
                    let ratio = (x.max(y) + 0.05) / (x.min(y) + 0.05);
                    assert!(
                        ratio
                            >= if high && (fg == faint || fg == rule) {
                                7.
                            } else {
                                4.5
                            },
                        "{fg:?} {bg:?} {ratio}"
                    );
                }
            }
        }
    }
}
#[test]
fn paints_only_from_theme() {
    for source in [
        include_str!("panel.rs"),
        include_str!("panel/controls.rs"),
        include_str!("panel/icons.rs"),
        include_str!("panel/line.rs"),
    ] {
        for s in source.split('[').skip(1) {
            let fields = s
                .split(']')
                .next()
                .unwrap()
                .split(',')
                .map(|n| n.trim().parse::<u8>())
                .collect::<Result<Vec<_>, _>>();
            assert!(!fields.is_ok_and(|f| f.len() == 4));
        }
    }
}
#[test]
fn repaint() {
    crate::fixture::window(|s| {
        let layout = |s: &mut crate::Shell| {
            s.active
                .panel
                .visible_layouts(crate::frame(&mut s.active.editor).unwrap())
        };
        s.handle(0, crate::Event::Mode(crate::Mode::Split));
        let before_layout = layout(s);
        assert_eq!(before_layout.len(), 2);
        let version = s.active.editor.as_ref().unwrap().version();
        let offset = s.offset();
        for dark in [true, false, true] {
            let before = s.panels().to_vec();
            s.handle(0, crate::Event::Appearance(dark, dark));
            for p in before {
                s.presented(p)
            }
            assert!(s.panels().iter().all(|p| p.dirty));
            assert_eq!(offset, s.offset());
            assert_eq!(before_layout, layout(s));
            let e = s.active.editor.as_ref().unwrap();
            assert_eq!(e.version(), version);
            assert_eq!(e.view().to_string(), "abc");
        }
    });
}
