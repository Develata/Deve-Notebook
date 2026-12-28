mod controls;
mod icons;
pub(crate) mod images;
use crate::theme::Theme;
mod line;
use accesskit::{Node, NodeId, Role, TreeId, TreeInfo, TreeUpdate};
use deve_render::{
    raster::{self, Target},
    *,
};

pub(super) const WIDGET: u64 = 1 << 62;
// Each allocation is permanent for this process. The high bits classify
// action targets, never truncate an epoch or encode a list offset.
fn fresh(kind: u64) -> NodeId {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(3);
    NodeId(
        kind | NEXT
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < images::IMAGE - 1).then_some(n + 1)
            })
            .expect("accessibility IDs exhausted"),
    )
}
// Reconcile only the previous visible controls, never a historical cache.
// Each match consumes its ID once. The common unchanged-order case is linear.
fn reuse<T>(
    prior: &mut [Option<(T, NodeId)>],
    index: usize,
    kind: u64,
    same: impl Fn(&T) -> bool,
) -> NodeId {
    let matches = |entry: &Option<(T, NodeId)>| entry.as_ref().is_some_and(|(old, _)| same(old));
    let found = if prior.get(index).is_some_and(matches) {
        Some(index)
    } else {
        prior.iter().position(matches)
    };
    found.map_or_else(|| fresh(kind), |i| prior[i].take().unwrap().1)
}
const TOP: f32 = 38.;
const BAR: f32 = 30.;
fn style(mode: Mode, bar: bool, theme: Theme) -> Settings {
    let length = |x| Length::new(x).unwrap();
    let face = |size, line, weight| Type::new("System", size, line, weight).unwrap();
    let mut palette = theme.body;
    if bar {
        palette.paper = theme.bar;
    }
    Settings {
        flow: Flow::Scroll,
        mode,
        table: TableSource::Cell,
        palette,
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
            placeholder: Size::new(280., 56.).unwrap(),
            margin: length(if bar { 12. } else { 40. }),
            column: length(65536.),
        },
        macros: "".into(),
        alerts: ["Note", "Tip", "Important", "Warning", "Caution"].map(Into::into),
    }
}

/// Presentation of the document.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ModeChoice {
    /// Render except at the selection.
    #[default]
    Live,
    /// Markdown.
    Source,
    /// Read only.
    Preview,
    /// Source followed by a preview.
    Split,
}
/// Back to front. Disappearing layers are marked too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelId {
    /// Main document.
    Body,
    /// Right pane.
    Right,
    /// Status.
    Status,
    /// Insertion point.
    Caret,
    /// Input field.
    Field,
    /// Start page and recovery drawer.
    Recovery,
    /// Tab strip.
    Tabs,
    /// Visible tree.
    Sidebar,
    /// Document and command results.
    Picker,
    /// Heading marks, list or pinned column.
    Outline,
}
/// Placement in window points and outstanding damage.
#[derive(Clone, Copy)]
pub struct LayerInfo {
    /// Stable slot.
    pub id: PanelId,
    /// None releases the surfaces.
    pub frame: Option<Rect>,
    /// Needs a new presentation.
    pub dirty: bool,
    drawn: bool,
    generation: u64,
}
impl LayerInfo {
    fn new(id: PanelId) -> Self {
        Self {
            id,
            frame: None,
            dirty: false,
            drawn: false,
            generation: 0,
        }
    }
    fn mark(&mut self) {
        // A stale presentation can belong to a different opening.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.generation = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.dirty = true;
        self.drawn = false;
    }
    pub(crate) fn place(&mut self, frame: Option<Rect>) {
        if self.frame != frame {
            self.frame = frame;
            self.mark();
        }
    }
}

struct Page {
    view: View,
    report: Report,
    picture: DisplayList,
    highlight: Vec<Rect>,
}

// A stamp also changes when the renderer learns an offscreen height.
// Compare the instructions for both layers, including their backing arrays.
fn same_picture(a: &DisplayList, b: &DisplayList) -> bool {
    a.viewport() == b.viewport()
        && a.order(Layer::Background) == b.order(Layer::Background)
        && a.order(Layer::Content) == b.order(Layer::Content)
        && a.runs() == b.runs()
        && a.glyphs() == b.glyphs()
        && a.rectangles() == b.rectangles()
        && a.paths() == b.paths()
        && a.segments() == b.segments()
        && a.externals() == b.externals()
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

type SourceLinks = (Stamp, Vec<(std::ops::Range<usize>, TargetClass, String)>);
pub(super) struct Panel {
    pub(super) images: images::Images,
    pub resources: super::Shared,
    size: Size,
    scale: f32,
    pub mode: ModeChoice,
    pub headings: Vec<Heading>,
    pub current: Option<usize>,
    pub drawer: bool,
    pub pinned: bool,
    pub marks: Vec<usize>,
    mark_height: usize,
    #[cfg(test)]
    pub reads: usize,
    source_links: Option<SourceLinks>,
    identity: Option<(DocumentId, TextRevision)>,
    pub theme: Theme,
    styles: [Settings; 3],
    right: Option<Page>,
    line: Option<line::Line>,
    pub layers: [LayerInfo; 10],
    pub sidebar: bool,
    pub outside: bool,
    pub area: NodeId,
    widget_ids: Vec<NodeId>,
    runs: Vec<(usize, usize, NodeId)>,
    pub widgets: Vec<super::Widget>,
    pub selection: Option<Selection>,
    pub pointer_down: bool,
    pub in_right: bool,
    // An inactive insertion point is a painted place, never a second
    // editable selection. Map it from the last source stamp.
    source_head: Option<Pos>,
    pub caret: Option<Rect>,
    pub writable: bool,
    body: Option<Page>,
    pub(super) lang: super::Lang,
    pub(super) status: String,
    pub(super) path: String,
    position: String,
    location: Option<(u64, deve_editor::Pos)>,
}

fn update(
    view: &mut View,
    doc: &Document,
    res: &mut Resources,
    settings: &Settings,
    viewport: Size,
    input: (u64, Scroll, Option<Selection>, bool),
) -> Report {
    let (now, scroll, selection, pointer_down) = input;
    view.update(
        doc,
        res,
        &Input {
            now: Millis(now),
            revision: doc.revision(),
            settings,
            viewport,
            scroll,
            selections: selection.as_slice(),
            pointer_down,
            reveal: &[],
        },
    )
    .expect("current document revision and finite sizes")
}

fn caption(text: &str, width: f32, res: &mut Resources) -> Label {
    weighted(text, width, res, 400)
}
fn weighted(text: &str, width: f32, res: &mut Resources, weight: u16) -> Label {
    let font = Type::new("System", 13., 18., weight).unwrap();
    Label::new(
        &text[..text.floor_char_boundary(8192.min(text.len()))],
        &font,
        Length::new(width).unwrap(),
        res,
    )
    .expect("bounded label")
}
fn label(theme: Theme, text: String, width: f32, res: &mut Resources) -> (Document, Page) {
    let doc = Document::new(text, TextRevision(0)).expect("short status");
    let mut view = View::new(&doc);
    let report = update(
        &mut view,
        &doc,
        res,
        &style(Mode::Source, true, theme),
        Size::new(width, BAR).unwrap(),
        (0, Scroll::Keep, None, false),
    );
    let mut picture = DisplayList::default();
    view.layout(&doc, &report.stamp)
        .unwrap()
        .paint(&mut picture);
    (
        doc,
        Page {
            view,
            report,
            picture,
            highlight: vec![],
        },
    )
}

impl Panel {
    pub fn new(resources: super::Shared, initial: String) -> Self {
        let size = Size::new(960., 640.).unwrap();

        let theme = Theme::new(false, false);
        let mut panel = Self {
            theme,
            resources,
            size,
            scale: 1.,
            mode: ModeChoice::Live,
            headings: vec![],
            current: None,
            drawer: false,
            pinned: false,
            marks: vec![],
            mark_height: 0,
            #[cfg(test)]
            reads: 0,
            source_links: None,
            images: Default::default(),
            identity: None,
            styles: [Mode::Live, Mode::Source, Mode::Preview].map(|m| style(m, false, theme)),
            right: None,
            line: None,
            sidebar: false,
            outside: false,
            area: fresh(0),
            widget_ids: vec![],
            runs: vec![],
            widgets: vec![],
            layers: [
                PanelId::Body,
                PanelId::Right,
                PanelId::Status,
                PanelId::Caret,
                PanelId::Field,
                PanelId::Recovery,
                PanelId::Tabs,
                PanelId::Sidebar,
                PanelId::Picker,
                PanelId::Outline,
            ]
            .map(LayerInfo::new),
            selection: None,
            pointer_down: false,
            in_right: false,
            source_head: None,
            caret: None,
            writable: false,
            body: None,
            status: initial,
            lang: super::EN,
            path: String::new(),
            position: String::new(),
            location: None,
        };
        panel.place();
        panel
    }
    pub fn width(&self) -> f32 {
        self.size.width()
    }
    pub fn dimensions(&self) -> (f32, f32, f32) {
        (self.width(), self.height(), self.scale)
    }
    pub(super) fn link<'a>(
        &'a mut self,
        doc: &'a Document,
        x: f32,
        y: f32,
    ) -> Option<(bool, Link<'a>)> {
        for (i, page) in [&self.body, &self.right].into_iter().enumerate() {
            let Some(r) = self.layers[i].frame else {
                continue;
            };
            if x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height {
                let layout = page.as_ref()?.layout(doc);
                let point = Point::new(x - r.x, y - r.y)?;
                let hit = layout.hit(point);
                if let Some(link) = hit.link {
                    return Some((i == 1, link));
                }
                if i != 0 || !matches!(self.mode, ModeChoice::Source | ModeChoice::Split) {
                    return None;
                }
                // Literal source has no link cells. Ask the same renderer for
                // targets, then intersect those source ranges with actual ink.
                let stamp = &page.as_ref()?.report.stamp;
                if self
                    .source_links
                    .as_ref()
                    .is_none_or(|(old, _)| old != stamp)
                {
                    let mut view = View::new(doc);
                    let at = Pos {
                        offset: layout.lines().next()?.range.start,
                        affinity: Affinity::After,
                    };
                    let report = update(
                        &mut view,
                        doc,
                        &mut self.resources.borrow_mut(),
                        &self.styles[2],
                        self.viewport(),
                        (
                            0,
                            Scroll::To {
                                at,
                                align: Align::Start,
                            },
                            None,
                            false,
                        ),
                    );
                    let targets = view
                        .layout(doc, &report.stamp)
                        .ok()?
                        .links()
                        .map(|l| (l.range, l.class, l.target.to_owned()))
                        .collect();
                    self.source_links = Some((stamp.clone(), targets))
                }
                let targets = &self.source_links.as_ref()?.1;
                let mut rects = vec![];
                for (range, class, target) in targets {
                    if !range.contains(&hit.at.offset) && hit.at.offset != range.end {
                        continue;
                    }
                    rects.clear();
                    if layout.rects(range.clone(), &mut rects).is_err() {
                        continue;
                    }
                    if let Some(&rect) = rects.iter().find(|r| {
                        point.x() >= r.x
                            && point.x() < r.x + r.width
                            && point.y() >= r.y
                            && point.y() < r.y + r.height
                    }) {
                        if targets
                            .iter()
                            .any(|(other, _, url)| other == range && url != target)
                        {
                            return None;
                        }
                        return Some((
                            false,
                            Link {
                                range: range.clone(),
                                class: *class,
                                target,
                                rect,
                            },
                        ));
                    }
                }
                return None;
            }
        }
        None
    }
    #[cfg(test)]
    pub fn visible_layouts(&self, doc: &Document) -> Vec<(usize, Vec<Rect>)> {
        self.body
            .iter()
            .chain(&self.right)
            .map(|page| {
                (
                    page.report.remaining,
                    page.layout(doc).lines().map(|line| line.rect).collect(),
                )
            })
            .collect()
    }
    pub fn top(&self, d: &Document) -> Option<usize> {
        Some(self.body.as_ref()?.layout(d).lines().next()?.range.start)
    }
    pub fn recolor(&mut self, theme: Theme) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme;
        for style in &mut self.styles {
            style.palette = theme.body;
        }
        self.invalidate();
        true
    }
    pub fn invalidate(&mut self) {
        for layer in &mut self.layers {
            layer.mark()
        }
    }
    pub fn resize(&mut self, width: f32, height: f32, scale: f32) {
        if let Some(size) = Size::new(width.max(640.), height.max(400.))
            && scale.is_finite()
            && scale > 0.
        {
            self.size = size;
            self.scale = scale;
            // The platform also resizes on return from occlusion, after
            // dropping the surfaces, even when no point has moved.
            for p in &mut self.layers {
                if p.frame.is_some() {
                    p.mark();
                }
            }
            self.place();
        }
    }
    fn place(&mut self) {
        let v = self.viewport();
        self.layers[6].place(Some(Rect {
            x: 0.,
            y: 0.,
            width: self.size.width(),
            height: TOP,
        }));
        self.layers[7].place(self.sidebar.then_some(Rect {
            x: 0.,
            y: TOP,
            width: 264.,
            height: self.size.height() - TOP - if self.width() < 900. { BAR } else { 0. },
        }));
        let left = self.left();
        let body = Rect {
            x: left,
            y: TOP,
            width: v.width(),
            height: v.height(),
        };
        self.layers[0].place(Some(body));
        self.layers[1].place((self.mode == ModeChoice::Split).then_some(Rect {
            x: left + v.width(),
            ..body
        }));
        let left = self.sidebar_width();
        self.layers[2].place(Some(Rect {
            x: left,
            y: self.size.height() - BAR,
            width: self.size.width() - left,
            height: BAR,
        }));
    }
    pub fn damage(&mut self, id: PanelId) {
        self.layers[id as usize].mark()
    }
    // A generation identifies the drawing, not how much of it the host
    // managed to present. A clipped receipt cannot authorize a question.
    fn matches_picture(&self, picture: LayerInfo) -> bool {
        let current = self.layers[picture.id as usize];
        picture.generation == current.generation && picture.frame == current.frame
    }
    pub fn accepted(&self, picture: LayerInfo) -> bool {
        let current = self.layers[picture.id as usize];
        current.drawn && self.matches_picture(picture)
    }
    pub fn presented(&mut self, picture: LayerInfo) {
        if !self.matches_picture(picture) {
            return;
        }
        let layer = &mut self.layers[picture.id as usize];
        if layer.drawn || layer.frame.is_none() {
            layer.dirty = false;
            layer.drawn = false;
        }
    }
    pub(super) fn status_width(&self, space: f32) -> f32 {
        (caption(&self.status, space, &mut self.resources.borrow_mut()).width() + 16.).min(space)
    }
    pub fn say(&mut self, s: String) {
        if self.status != s {
            self.status = s;
            self.layers[2].mark()
        }
    }
    pub fn position(&mut self, e: &deve_editor::Editor) {
        let at = e.selection().head;
        if self.location == Some((e.version(), at)) {
            return;
        }
        self.location = Some((e.version(), at));
        let (mut line, mut col) = (1usize, 1usize);
        for chunk in e.view().chunks(deve_editor::Pos(0)..at).unwrap() {
            line += chunk.matches('\n').count();
            col = chunk.rsplit_once('\n').map_or_else(
                || col + chunk.chars().count(),
                |(_, tail)| 1 + tail.chars().count(),
            );
        }
        self.position =
            super::msg::status::position(self.lang, &col.to_string(), &line.to_string());
        self.layers[2].mark()
    }
    pub fn offset(&self) -> Option<(f32, f32)> {
        let scroll = &self.body.as_ref()?.report.scroll;
        Some((
            scroll.offset.y(),
            (scroll.content.height() - self.viewport().height()).max(0.),
        ))
    }
    fn viewport(&self) -> Size {
        Size::new(
            (self.size.width()
                - self.left()
                - if self.drawer && self.width() >= 900. {
                    320.
                } else {
                    0.
                })
                / if self.mode == ModeChoice::Split {
                    2.
                } else {
                    1.
                },
            self.size.height() - TOP - BAR,
        )
        .unwrap()
    }
    pub fn refresh(&mut self, doc: Option<&Document>, now: u64, scroll: Scroll, advance: bool) {
        self.place();
        self.caret = None;
        let Some(doc) = doc else {
            if self.body.take().is_some() {
                self.layers[0].mark();
            }
            if self.right.take().is_some() {
                self.layers[1].mark();
            }
            return;
        };
        let key = (doc.id().clone(), doc.revision());
        if self.identity.as_ref() != Some(&key) {
            self.headings = doc.outline().collect();
            #[cfg(test)]
            {
                self.reads += 1;
            }
            self.mark_height = 0;
            self.place();
            self.identity = Some(key);
        }
        let size = self.viewport();
        let mode = match self.mode {
            ModeChoice::Live => Mode::Live,
            ModeChoice::Source | ModeChoice::Split => Mode::Source,
            ModeChoice::Preview => Mode::Preview,
        };
        self.source_head = if self.in_right {
            self.body
                .as_ref()
                .and_then(|p| doc.map(p.report.stamp.revision(), self.source_head?))
        } else {
            self.selection.map(|s| s.head)
        };
        let source = if self.in_right {
            self.source_head
                .map(|head| Selection { anchor: head, head })
        } else {
            self.selection
        };
        let mut show = |slot: &mut Option<Page>, mode, scroll, right: bool| {
            let highlight = self
                .selection
                .filter(|s| right == self.in_right && s.anchor.offset != s.head.offset);
            let (mut view, old) = match slot.take() {
                Some(page) if page.report.stamp.document() == doc.id() => (
                    page.view,
                    Some((page.report.stamp, page.picture, page.highlight)),
                ),
                _ => (View::new(doc), None),
            };
            if advance
                && old
                    .as_ref()
                    .is_some_and(|(s, ..)| s.revision() == doc.revision())
            {
                view.advance(doc, &mut self.resources.borrow_mut(), 32)
                    .expect("same revision");
            }
            let mut layout_page = |scroll| {
                update(
                    &mut view,
                    doc,
                    &mut self.resources.borrow_mut(),
                    &self.styles[match mode {
                        Mode::Live => 0,
                        Mode::Source => 1,
                        Mode::Preview => 2,
                    }],
                    size,
                    (
                        now,
                        scroll,
                        if right { self.selection } else { source },
                        self.pointer_down && self.in_right == right,
                    ),
                )
            };
            let mut report = layout_page(scroll);
            if images::Images::enable(&mut self.resources.borrow_mut(), doc) {
                report = layout_page(Scroll::Keep);
            }
            let layout = view.layout(doc, &report.stamp).expect("just updated");
            let mut rects = vec![];
            if let Some(sel) = highlight {
                let (a, b) = (sel.anchor.offset, sel.head.offset);
                if layout.rects(a.min(b)..a.max(b), &mut rects).is_err() {
                    rects.clear();
                }
            }
            let layer = &mut self.layers[usize::from(right)];
            let picture = match old {
                Some((stamp, picture, previous)) if stamp == report.stamp => {
                    if previous != rects {
                        layer.mark();
                    }
                    picture
                }
                _ => {
                    let mut picture = DisplayList::default();
                    layout.paint(&mut picture);
                    if old.is_none_or(|(_, prev, h)| h != rects || !same_picture(&prev, &picture)) {
                        layer.mark();
                    }
                    picture
                }
            };
            *slot = Some(Page {
                view,
                report,
                picture,
                highlight: rects,
            });
        };
        show(
            &mut self.body,
            mode,
            if self.in_right { Scroll::Keep } else { scroll },
            false,
        );
        if self.mode == ModeChoice::Split {
            // The public correspondence is a source place, even when
            // two blocks have different heights or hide their markers.
            let follow = self
                .body
                .as_ref()
                .and_then(|p| p.layout(doc).lines().next())
                .map_or(Scroll::Keep, |l| Scroll::To {
                    at: Pos {
                        offset: l.range.start,
                        affinity: Affinity::After,
                    },
                    align: Align::Start,
                });
            show(
                &mut self.right,
                Mode::Preview,
                if self.in_right { scroll } else { follow },
                true,
            );
        } else {
            self.right = None;
        }
        self.current = self
            .body
            .as_ref()
            .and_then(|p| {
                p.layout(doc)
                    .lines()
                    .find(|l| l.rect.y >= 0. && l.rect.y + l.rect.height <= size.height())
            })
            .and_then(|line| {
                self.headings
                    .partition_point(|h| h.range.start <= line.range.start)
                    .checked_sub(1)
            });
        let capacity = (size.height() / 6.) as usize;
        if self.mark_height != capacity {
            self.mark_height = capacity;
            self.marks = crate::outline::marks(&self.headings, capacity);
        }
        if let (Some(p), Some(sel)) = (&self.body, source)
            && let Ok(c) = p.layout(doc).caret(sel.head)
        {
            let r = c.rect;
            let y = r.y.max(0.);
            let height = (r.y + r.height).min(size.height()) - y;
            if height >= 1. && r.x >= 0. && r.x < size.width() {
                self.caret = Some(Rect {
                    x: self.left() + r.x.min(size.width() - 1.),
                    y: y + TOP,
                    width: 1.,
                    height,
                });
            }
        }
    }
    pub fn blink(&mut self, on: bool) {
        self.layers[3].place(self.caret.filter(|_| on));
    }
    pub fn visual(
        &mut self,
        editor: &mut deve_editor::Editor,
        now: u64,
        mut command: impl FnMut(
            &mut deve_editor::Editor,
            &View,
            &Stamp,
        ) -> Result<(), deve_editor::VisualError>,
    ) -> Result<(), deve_editor::VisualError> {
        use deve_editor::VisualError;
        let mut stale = None;
        // Word motion may cross several blocks without a stop.
        for _ in 0..256 {
            let page = if self.in_right {
                self.right.as_mut()
            } else {
                self.body.as_mut()
            }
            .ok_or(QueryError::NoSuchPlace)?;
            match command(editor, &page.view, &page.report.stamp) {
                Err(VisualError::Query(QueryError::NotLaidOut(need))) => {
                    let f = editor.frame().map_err(|_| QueryError::NoSuchPlace)?;
                    page.view
                        .prepare(f.document, &mut self.resources.borrow_mut(), &need)?;
                }
                Err(VisualError::Stale(_)) if stale.as_ref() != Some(&page.report.stamp) => {
                    stale = Some(page.report.stamp.clone());
                    let f = editor.frame().map_err(|_| QueryError::NoSuchPlace)?;
                    self.selection = Some(f.selection);
                    self.refresh(Some(f.document), now, Scroll::Keep, false);
                }
                result => return result,
            }
        }
        Err(QueryError::NoSuchPlace.into())
    }
    pub fn due(&self, now: u64) -> Option<u64> {
        self.body
            .iter()
            .chain(&self.right)
            .filter_map(|p| {
                if p.work() {
                    Some(now)
                } else {
                    p.report.next_update.map(|t| t.0)
                }
            })
            .min()
    }

    pub fn tree(&mut self, doc: Option<&Document>) -> TreeUpdate {
        let mut window = Node::new(Role::Window);
        let mut run_count = 0;
        let left = self.left();
        window.set_children(vec![self.area, NodeId(2)]);
        let mut area = Node::new(Role::MultilineTextInput);
        area.set_label(super::msg::status::document(self.lang));
        if !self.writable {
            area.set_read_only();
        }
        let mut status = Node::new(Role::Status);
        status.set_live(accesskit::Live::Polite);
        status.set_label(self.status.as_str());
        status.set_description(self.path.as_str());
        let mut nodes = vec![(NodeId(0), window), (NodeId(2), status)];
        if let (Some(doc), Some(page)) = (doc, &self.body) {
            let layout = page.layout(doc);
            let mut ends = [None, None];
            let mut covered = 0;
            let mut complete = true;
            for line in layout.lines() {
                complete &= line.range.start >= covered
                    && doc
                        .text()
                        .get(covered..line.range.start)
                        .is_some_and(|s| s.chars().all(|c| c == '\n'))
                    && doc.text().get(line.range.clone()) == Some(line.text);
                covered = line.range.end;
                let mut offset = 0;
                let passage = layout
                    .passage(Pos {
                        offset: line.range.start,
                        affinity: Affinity::After,
                    })
                    .ok();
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
                        px(left + r.x),
                        px(TOP + r.y),
                        px(left + r.x + r.width),
                        px(TOP + r.y + r.height),
                    ));
                    if self
                        .runs
                        .get(run_count)
                        .is_none_or(|&(start, at, _)| (start, at) != (line.range.start, offset))
                    {
                        self.runs.truncate(run_count);
                        self.runs.push((line.range.start, offset, fresh(0)));
                    }
                    let id = self.runs[run_count].2;
                    run_count += 1;
                    if let (Some(selection), Some(p)) = (self.selection, &passage) {
                        for (end, pos) in ends.iter_mut().zip([selection.anchor, selection.head]) {
                            if line.range.contains(&pos.offset) || pos.offset == line.range.end {
                                let at = layout.passage(pos).map_or(p.at, |q| q.at);
                                if let Some(i) = at.checked_sub(p.at + offset)
                                    && let Some(prefix) = text.get(..i)
                                {
                                    *end = Some(accesskit::TextPosition {
                                        node: id,
                                        character_index: prefix.chars().count(),
                                    });
                                }
                            }
                        }
                    }
                    offset += text.len();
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
            if let [Some(anchor), Some(focus)] = ends {
                area.set_text_selection(accesskit::TextSelection { anchor, focus });
            }
            // SetValue replaces the whole source. Never infer offscreen or
            // hidden Markdown from the text of a few displayed lines.
            if self.writable && complete && covered == doc.text().len() {
                area.add_action(accesskit::Action::SetValue);
            }
        }
        self.runs.truncate(run_count);
        nodes.push((self.area, area));
        let mut tree = TreeUpdate {
            nodes,
            tree: Some(TreeInfo::new(NodeId(0))),
            tree_id: TreeId::ROOT,
            focus: self.area,
        };
        self.controls(&mut tree);
        self.image_nodes(&mut tree);
        tree
    }

    pub fn lines<'a>(&'a self, doc: Option<&'a Document>) -> impl Iterator<Item = &'a str> {
        self.body
            .iter()
            .chain(&self.right)
            .filter_map(move |page| doc.map(|d| (d, page)))
            .flat_map(|(doc, page)| page.layout(doc).lines().map(|line| line.text))
            .chain(
                self.widgets
                    .iter()
                    .flat_map(|w| [w.name.as_str(), w.hint.as_str()]),
            )
            .chain(self.line.iter().map(|l| l.doc.text()))
            .chain([
                self.status.as_str(),
                self.path.as_str(),
                self.position.as_str(),
            ])
    }

    pub fn set_fonts(&mut self, fonts: Vec<Font>) -> Result<(), FontError> {
        for p in &mut self.layers {
            if p.frame.is_some() {
                p.mark();
            }
        }
        self.images = Default::default();
        *self.resources.borrow_mut() = Resources::new(fonts, Limits::default())?;
        Ok(())
    }

    #[cfg(feature = "testkit")]
    pub fn glyphs(&self) -> usize {
        // Missing characters are drawn as rectangles.
        self.body.as_ref().map_or(0, |p| p.picture.glyphs().len())
    }

    pub fn draw(
        &mut self,
        id: PanelId,
        pixels: &mut [u8],
        width: u32,
    ) -> Result<(), raster::Error> {
        let scale = self.scale;
        let layer = &mut self.layers[id as usize];
        let frame = layer.frame.ok_or(raster::Error::Surface)?;
        let height = (frame.height * scale).round() as u32;
        let stride = width as usize * 4;
        if width < (frame.width * scale).round() as u32
            || stride.checked_mul(height as usize) != Some(pixels.len())
            || height == 0
        {
            return Err(raster::Error::Surface);
        }
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(if id == PanelId::Caret {
                &self.theme.body.accent
            } else if matches!(id, PanelId::Status | PanelId::Tabs) {
                &self.theme.bar
            } else {
                &self.theme.body.paper
            });
        }
        let paint = |page: &Page, pixels: &mut [u8]| {
            for layer in [Layer::Background, Layer::Content] {
                if layer == Layer::Content {
                    for r in &page.highlight {
                        let x = |v: f32| ((v * scale).round() as usize).min(width as usize);
                        let y = |v: f32| ((v * scale).round() as usize).min(height as usize);
                        for row in y(r.y)..y(r.y + r.height) {
                            let start = row * stride;
                            for pixel in pixels[start + x(r.x) * 4..start + x(r.x + r.width) * 4]
                                .chunks_exact_mut(4)
                            {
                                pixel.copy_from_slice(&self.theme.selection);
                            }
                        }
                    }
                }
                raster::draw(
                    &page.picture,
                    &mut self.resources.borrow_mut(),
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
        match id {
            PanelId::Status if self.widgets.iter().any(|w| w.status) => controls::paint(
                self.theme,
                &self.widgets,
                id,
                frame,
                &mut self.resources.borrow_mut(),
                Target {
                    width,
                    height,
                    scale,
                    pixels,
                    layer: Layer::Content,
                },
            )?,
            PanelId::Tabs
            | PanelId::Sidebar
            | PanelId::Picker
            | PanelId::Outline
            | PanelId::Recovery => controls::paint(
                self.theme,
                &self.widgets,
                id,
                frame,
                &mut self.resources.borrow_mut(),
                Target {
                    width,
                    height,
                    scale,
                    pixels,
                    layer: Layer::Content,
                },
            )?,
            PanelId::Caret => {}
            PanelId::Field => {
                let line = self.line.as_ref().unwrap();
                paint(&line.page, pixels)?;
                for r in &line.ink {
                    let left = ((r.x * scale).round() as usize).min(width as usize);
                    let right = (((r.x + r.width) * scale).round() as usize).min(width as usize);
                    for row in (r.y * scale).round() as usize
                        ..(((r.y + r.height) * scale).round() as usize).min(height as usize)
                    {
                        for p in pixels[row * stride + left * 4..row * stride + right * 4]
                            .chunks_exact_mut(4)
                        {
                            p.copy_from_slice(&self.theme.body.accent);
                        }
                    }
                }
            }
            PanelId::Status => {
                let mut right = frame.width - 12.;
                let state = caption(&self.status, right - 12., &mut self.resources.borrow_mut());
                raster::label(
                    &state,
                    Point::new(12., 6.).unwrap(),
                    self.theme.body.faint,
                    &mut self.resources.borrow_mut(),
                    Target {
                        width,
                        height,
                        scale,
                        pixels,
                        layer: Layer::Content,
                    },
                )?;
                let left = state.width() + 30.;
                for text in [&self.position, "main"] {
                    if right <= left {
                        break;
                    }
                    let label = caption(text, right - left, &mut self.resources.borrow_mut());
                    right -= label.width();
                    raster::label(
                        &label,
                        Point::new(right, 6.).unwrap(),
                        self.theme.body.faint,
                        &mut self.resources.borrow_mut(),
                        Target {
                            width,
                            height,
                            scale,
                            pixels,
                            layer: Layer::Content,
                        },
                    )?;
                    right -= 18.;
                }
                if right > left {
                    let path = caption(&self.path, right - left, &mut self.resources.borrow_mut());
                    raster::label(
                        &path,
                        Point::new(left, 6.).unwrap(),
                        self.theme.body.faint,
                        &mut self.resources.borrow_mut(),
                        Target {
                            width,
                            height,
                            scale,
                            pixels,
                            layer: Layer::Content,
                        },
                    )?;
                }
            }
            _ => {
                let page = if id == PanelId::Body {
                    &self.body
                } else {
                    &self.right
                };
                if let Some(page) = page {
                    paint(page, pixels)?;
                    self.images.paint(
                        &page.picture,
                        *layer,
                        self.lang,
                        &mut self.resources.borrow_mut(),
                        self.theme,
                        Target {
                            width,
                            height,
                            scale,
                            pixels,
                            layer: Layer::Content,
                        },
                    )?;
                }
            }
        }
        layer.drawn = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel() -> Panel {
        Panel::new(
            std::rc::Rc::new(std::cell::RefCell::new(
                Resources::new(vec![], Limits::default()).unwrap(),
            )),
            "Read only".into(),
        )
    }

    #[test]
    fn heading_at_top_is_rendered_without_a_source_marker() {
        let mut p = panel();
        let doc = Document::new("# Heading".into(), TextRevision(1)).unwrap();
        p.refresh(Some(&doc), 0, Scroll::Keep, false);
        let tree = p.tree(Some(&doc));
        let runs: Vec<_> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::TextRun)
            .map(|(_, n)| n.value().unwrap())
            .collect();
        assert_eq!(runs, ["Heading"]);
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
        let mut pixels = vec![0; 960 * 30 * 4];
        p.draw(PanelId::Status, &mut pixels, 960).unwrap();
        p.presented(p.layers[0]);
        assert!(p.layers[2].dirty);
        p.say("Loading…".into());
        p.presented(p.layers[2]);
        assert!(p.layers[2].dirty);
        p.draw(PanelId::Status, &mut pixels, 960).unwrap();
        p.presented(p.layers[2]);
        assert!(!p.layers[2].dirty);
        assert!(p.layers[0].dirty);
    }

    #[test]
    fn advance_to_idle_at_a_hundred_thousand_characters() {
        let mut panel = panel();
        let doc = Document::new("line of text here!\n\n".repeat(5000), TextRevision(1)).unwrap();
        assert_eq!(doc.text().len(), 100_000);
        panel.refresh(Some(&doc), 0, Scroll::Keep, false);
        assert_eq!(panel.due(0), Some(0));
        let marks = panel.layers[0].generation;
        for n in 1..200 {
            if panel.due(n).is_none() {
                break;
            }
            panel.refresh(Some(&doc), n, Scroll::Keep, true);
        }
        assert_eq!(panel.due(201), None);
        assert_eq!(panel.layers[0].generation, marks);
        panel.refresh(
            Some(&doc),
            201,
            Scroll::By(Delta::new(0., -200.).unwrap()),
            false,
        );
        assert_eq!(panel.layers[0].generation, marks);
        panel.refresh(
            Some(&doc),
            202,
            Scroll::By(Delta::new(0., 200.).unwrap()),
            false,
        );
        assert!(panel.layers[0].generation > marks);
    }
}
