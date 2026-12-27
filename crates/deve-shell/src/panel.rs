use accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
use deve_render::{
    raster::{self, Target},
    *,
};

const TOP: f32 = 38.;
const BAR: f32 = 30.;
const PAPER: Color = [252, 250, 246, 255];
const SECONDARY: Color = [104, 99, 90, 255];

fn style(mode: Mode) -> Settings {
    let bar = mode == Mode::Source;
    let length = |x| Length::new(x).unwrap();
    let face = |size, line, weight| Type::new("System", size, line, weight).unwrap();
    let link = [45, 91, 122, 255];
    let ink = if bar { SECONDARY } else { [45, 42, 37, 255] };
    Settings {
        flow: Flow::Scroll,
        mode,
        table: TableSource::Cell,
        palette: Palette {
            paper: if bar { [244, 241, 235, 255] } else { PAPER },
            text: ink,
            faint: SECONDARY,
            link,
            code: ink,
            panel: [242, 239, 233, 255],
            rule: [215, 211, 204, 255],
            error: [166, 58, 40, 255],
            accent: link,
            alerts: [
                link,
                [52, 107, 68, 255],
                link,
                [138, 90, 16, 255],
                [166, 58, 40, 255],
            ],
            placeholder: SECONDARY,
            floating: PAPER,
            dimmed: 120,
        },
        metrics: Metrics {
            text: face(16., 26., 400),
            code: if bar {
                face(13., 18., 400)
            } else {
                Type::new("Menlo", 14., 24., 400).unwrap()
            },
            headings: [
                (26., 36.),
                (20., 30.),
                (17., 27.),
                (16., 26.),
                (16., 26.),
                (16., 26.),
            ]
            .map(|(size, line)| face(size, line, 700)),
            gap: length(12.),
            indent: length(24.),
            padding: length(6.),
            space: length(2.),
            placeholder: Size::new(96., 64.).unwrap(),
            margin: length(if bar { 12. } else { 40. }),
            column: length(65536.),
        },
        macros: "".into(),
        alerts: ["Note", "Tip", "Important", "Warning", "Caution"].map(Into::into),
    }
}

struct Page {
    view: View,
    report: Report,
}

impl Page {
    fn work(&self) -> bool {
        self.report.remaining != 0 || self.report.unread != 0
    }
    fn layout<'a>(&'a self, doc: &'a Document) -> Layout<'a> {
        self.view
            .layout(doc, &self.report.stamp)
            .expect("updated together")
    }
}

pub(super) struct Panel {
    resources: Resources,
    size: Size,
    scale: f32,
    style: Settings,
    body: Option<Page>,
    status: Document,
    bar: Page,
    dirty: bool,
    drawn: bool,
}

fn update(
    view: &mut View,
    doc: &Document,
    res: &mut Resources,
    settings: &Settings,
    viewport: Size,
    now: u64,
    scroll: Scroll,
) -> Report {
    view.update(
        doc,
        res,
        &Input {
            now: Millis(now),
            revision: doc.revision(),
            settings,
            viewport,
            scroll,
            selections: &[],
            pointer_down: false,
            reveal: &[],
        },
    )
    .expect("current document revision and finite sizes")
}

fn label(text: String, width: f32, res: &mut Resources) -> (Document, Page) {
    let doc = Document::new(text, TextRevision(0)).expect("short status");
    let mut view = View::new(&doc);
    let report = update(
        &mut view,
        &doc,
        res,
        &style(Mode::Source),
        Size::new(width, BAR).unwrap(),
        0,
        Scroll::Keep,
    );
    (doc, Page { view, report })
}

impl Panel {
    pub fn new(mut resources: Resources, initial: String) -> Self {
        let size = Size::new(960., 640.).unwrap();
        let (status, bar) = label(initial, size.width(), &mut resources);
        Self {
            resources,
            size,
            scale: 1.,
            style: style(Mode::Live),
            body: None,
            status,
            bar,
            dirty: true,
            drawn: false,
        }
    }
    pub fn resize(&mut self, width: f32, height: f32, scale: f32) {
        if let Some(size) = Size::new(width.max(640.), height.max(400.))
            && scale.is_finite()
            && scale > 0.
        {
            self.size = size;
            self.scale = scale;
            (self.status, self.bar) = label(
                self.status.text().to_owned(),
                size.width(),
                &mut self.resources,
            );
            self.mark();
        }
    }
    pub fn mark(&mut self) {
        self.dirty = true;
        self.drawn = false;
    }
    pub fn dirty(&self) -> bool {
        self.dirty
    }
    pub fn presented(&mut self) {
        if self.drawn {
            self.dirty = false;
            self.drawn = false;
        }
    }
    pub fn say(&mut self, s: String) {
        if self.status.text() != s {
            self.resources.forget(self.status.id());
            (self.status, self.bar) = label(s, self.size.width(), &mut self.resources);
            self.mark();
        }
    }
    pub fn offset(&self) -> Option<(f32, f32)> {
        let scroll = &self.body.as_ref()?.report.scroll;
        Some((
            scroll.offset.y(),
            (scroll.content.height() - self.viewport().height()).max(0.),
        ))
    }
    fn viewport(&self) -> Size {
        Size::new(self.size.width(), self.size.height() - TOP - BAR).unwrap()
    }
    pub fn refresh(&mut self, doc: Option<&Document>, now: u64, scroll: Scroll, advance: bool) {
        self.mark();
        let Some(doc) = doc else {
            self.body = None;
            return;
        };
        let mut view = match self.body.take() {
            Some(page) if page.report.stamp.document() == doc.id() => {
                let mut view = page.view;
                if advance && page.report.stamp.revision() == doc.revision() {
                    view.advance(doc, &mut self.resources, 32)
                        .expect("same revision");
                }
                view
            }
            _ => View::new(doc),
        };
        let size = self.viewport();
        let report = update(
            &mut view,
            doc,
            &mut self.resources,
            &self.style,
            size,
            now,
            scroll,
        );
        self.body = Some(Page { view, report });
    }
    pub fn due(&self, now: u64) -> Option<u64> {
        let page = self.body.as_ref()?;
        if page.work() {
            Some(now)
        } else {
            page.report.next_update.map(|t| t.0)
        }
    }

    pub fn tree(&self, doc: Option<&Document>) -> TreeUpdate {
        let mut window = Node::new(Role::Window);
        window.set_children(vec![NodeId(1), NodeId(2)]);
        let mut area = Node::new(Role::MultilineTextInput);
        area.set_label("Document");
        area.set_read_only();
        let mut status = Node::new(Role::Status);
        status.set_label(self.status.text());
        let mut nodes = vec![(NodeId(0), window), (NodeId(2), status)];
        if let (Some(doc), Some(page)) = (doc, &self.body) {
            let layout = page.layout(doc);
            for line in layout.lines() {
                let mut append = |text: &str, source: Option<&str>| {
                    let mut run = Node::new(Role::TextRun);
                    run.set_value(text);
                    if let Some(tex) = source {
                        run.set_label(tex);
                    }
                    run.set_character_lengths(
                        text.chars().map(|c| c.len_utf8() as u8).collect::<Vec<_>>(),
                    );
                    let r = line.rect;
                    let px = |v: f32| f64::from(v * self.scale);
                    run.set_bounds(accesskit::Rect::new(
                        px(r.x),
                        px(TOP + r.y),
                        px(r.x + r.width),
                        px(TOP + r.y + r.height),
                    ));
                    let id = NodeId(nodes.len() as u64 + 1);
                    area.push_child(id);
                    nodes.push((id, run));
                };
                // A typed object character, a task and an image are not
                // formulas. Ask the renderer for the source at each object.
                let mut start = 0;
                if line.text.contains('\u{fffc}')
                    && let Ok(passage) = layout.passage(Pos {
                        offset: line.range.start,
                        affinity: Affinity::After,
                    })
                {
                    for (i, ch) in line.text.match_indices('\u{fffc}') {
                        let offset = passage.at + i;
                        let [at, _] = passage.places(offset..offset + ch.len());
                        if let Ok(Some(Object {
                            kind: ObjectKind::Formula,
                            range,
                        })) = layout.beside(at, Affinity::After)
                        {
                            if start < i {
                                append(&line.text[start..i], None);
                            }
                            append(ch, doc.text().get(range));
                            start = i + ch.len();
                        }
                    }
                }
                if start == 0 || start < line.text.len() {
                    append(&line.text[start..], None);
                }
            }
        }
        nodes.push((NodeId(1), area));
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: NodeId(1),
        }
    }

    pub fn lines<'a>(&'a self, doc: Option<&'a Document>) -> impl Iterator<Item = &'a str> {
        doc.zip(self.body.as_ref())
            .into_iter()
            .flat_map(|(doc, page)| page.layout(doc).lines().map(|line| line.text))
    }

    pub fn set_fonts(&mut self, fonts: Vec<Font>) -> Result<(), FontError> {
        self.resources = Resources::new(fonts, Limits::default())?;
        (self.status, self.bar) = label(
            self.status.text().to_owned(),
            self.size.width(),
            &mut self.resources,
        );
        Ok(())
    }

    pub fn glyphs(&self, doc: Option<&Document>) -> usize {
        let mut list = DisplayList::default();
        if let (Some(doc), Some(page)) = (doc, &self.body) {
            page.layout(doc).paint(&mut list);
        }
        // Missing characters are drawn as rectangles, not glyphs.
        list.glyphs().len()
    }

    pub fn draw(
        &mut self,
        doc: Option<&Document>,
        pixels: &mut [u8],
        width: u32,
    ) -> Result<(), raster::Error> {
        let scale = self.scale;
        let height = (self.size.height() * scale).round() as u32;
        let stride = width as usize * 4;
        if width < (self.size.width() * scale).round() as u32
            || stride.checked_mul(height as usize) != Some(pixels.len())
            || height < 3
        {
            return Err(raster::Error::Surface);
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&PAPER);
        }
        let top = (TOP * scale).round() as usize * stride;
        let bar = (BAR * scale).round() as usize * stride;
        let (body, status) = pixels.split_at_mut(pixels.len() - bar);
        let mut paint = |layout: Layout<'_>, pixels: &mut [u8]| {
            let mut list = DisplayList::default();
            layout.paint(&mut list);
            for layer in [Layer::Background, Layer::Content] {
                raster::draw(
                    &list,
                    &mut self.resources,
                    Target {
                        width,
                        height: (pixels.len() / stride) as u32,
                        scale,
                        pixels,
                        layer,
                    },
                )?;
            }
            Ok::<_, raster::Error>(())
        };
        if let (Some(doc), Some(page)) = (doc, &self.body) {
            paint(page.layout(doc), &mut body[top..])?;
        }
        paint(self.bar.layout(&self.status), status)?;
        self.drawn = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel::new(
            Resources::new(vec![], Limits::default()).unwrap(),
            "Read only".into(),
        )
    }

    #[test]
    fn a_formula_run_names_its_source() {
        let mut p = panel();
        let doc = Document::new("Here is $x^2$.".into(), TextRevision(1)).unwrap();
        p.refresh(Some(&doc), 0, Scroll::Keep, false);
        assert!(
            p.tree(Some(&doc))
                .nodes
                .iter()
                .any(|(_, node)| node.role() == Role::TextRun && node.label() == Some("$x^2$"))
        );
    }

    #[test]
    fn only_presenting_the_current_frame_clears_damage() {
        let mut p = panel();
        let mut pixels = vec![0; 960 * 640 * 4];
        p.draw(None, &mut pixels, 960).unwrap();
        assert!(p.dirty());
        p.say("Loading…".into());
        p.presented();
        assert!(p.dirty());
        p.draw(None, &mut pixels, 960).unwrap();
        assert!(pixels.chunks_exact(4).any(|c| c != PAPER));
        p.presented();
        assert!(!p.dirty());
    }

    #[test]
    fn advance_to_idle_at_a_hundred_thousand_characters() {
        let mut panel = panel();
        let doc = Document::new("line of text here!\n\n".repeat(5000), TextRevision(1)).unwrap();
        assert_eq!(doc.text().len(), 100_000);
        panel.refresh(Some(&doc), 0, Scroll::Keep, false);
        assert_eq!(panel.due(0), Some(0));
        for n in 1..200 {
            if panel.due(n).is_none() {
                break;
            }
            panel.refresh(Some(&doc), n, Scroll::Keep, true);
        }
        assert_eq!(panel.due(201), None);
    }
}
