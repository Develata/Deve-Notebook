//! A view of an editor's document, with the renderer's own fonts.

use deve_editor::Editor;
use deve_render::{
    Input, Length, Limits, Metrics, Millis, Mode, Palette, Resources, Scroll, Settings, Size,
    Stamp, TableSource, TextRevision, Type, View,
};

fn settings(mode: Mode) -> Settings {
    let length = |n| Length::new(n).unwrap();
    let t = Type::new("Text", 12.0, 20.0, 400).unwrap();
    let ink = [0, 0, 0, 255];
    Settings {
        flow: deve_render::Flow::Scroll,
        palette: Palette {
            paper: [255; 4],
            text: ink,
            faint: ink,
            link: ink,
            code: ink,
            panel: ink,
            rule: ink,
            error: ink,
            accent: ink,
            alerts: [ink; 5],
            placeholder: ink,
            floating: ink,
            dimmed: 120,
        },
        mode,
        table: TableSource::Cell,
        metrics: Metrics {
            text: t.clone(),
            code: t.clone(),
            headings: std::array::from_fn(|_| t.clone()),
            placeholder: Size::new(50.0, 30.0).unwrap(),
            gap: length(12.0),
            indent: length(20.0),
            padding: length(4.0),
            space: length(2.0),
            margin: length(10.0),
            column: length(400.0),
        },
        macros: "".into(),
        alerts: std::array::from_fn(|_| "Title".into()),
    }
}

pub struct Pane {
    pub view: View,
    pub resources: Resources,
    pub settings: Settings,
    now: u64,
}

impl Pane {
    pub fn new(editor: &mut Editor, mode: Mode) -> Self {
        Self {
            view: View::new(editor.frame().unwrap().document),
            resources: Resources::new(Vec::new(), Limits::default()).unwrap(),
            settings: settings(mode),
            now: 0,
        }
    }

    pub fn update(&mut self, editor: &mut Editor) -> Stamp {
        self.now += 1;
        let version = editor.version();
        let text = editor.view().to_string();
        let frame = editor.frame().unwrap();
        assert_eq!(frame.document.revision(), TextRevision(version));
        assert_eq!(frame.document.text(), text);
        self.view
            .update(
                frame.document,
                &mut self.resources,
                &Input {
                    now: Millis(self.now),
                    revision: TextRevision(version),
                    settings: &self.settings,
                    viewport: Size::new(420.0, 180.0).unwrap(),
                    scroll: Scroll::Keep,
                    selections: &[frame.selection],
                    pointer_down: frame.pointer_down,
                    reveal: &[],
                },
            )
            .unwrap()
            .stamp
    }
}
