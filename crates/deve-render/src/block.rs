//! A block to rows and frames.
//!
//! Places from left to right are `f32` and count from the left edge of the text
//! area. Heights are whole numbers of 1/64 of a logical unit and count from the
//! top of the block, so that a sum of them is the same in every order.

use std::{collections::HashMap, ops::Range, sync::Arc};

use crate::{
    changes::Affinity,
    document::DocumentId,
    externals::{ExternalId, Look as State, Of, Seen},
    fonts::{Fonts, Wanted, WantedId},
    geometry::{Length, Size},
    math::{Definitions, Request, Uses},
    numbers::{Numbers, Used},
    preview::Subject,
    resources::Resources,
    reveal::Reveal,
    settings::{Metrics, Mode, Settings, Type},
    shown::{Around, Base, Cells, Look, Shown, Thing, Unit, is_silent},
    source::model::{Alert, Align, Body, Kind, What, Within},
    table::{self, Grid},
    text::{self, Cell, Extent, Needs, Row, Run, Shaped, Sheet, Space, Style},
};

/// 1/64 of a logical unit.
pub(crate) type Units = i64;

/// A length beyond this one is cut, so that a few of them can be added.
const LONGEST: f32 = (1_i64 << 52) as f32;

pub(crate) fn units(length: f32) -> Units {
    (length * 64.0).round().clamp(-LONGEST, LONGEST) as Units
}

pub(crate) fn length(units: Units) -> f32 {
    units as f32 / 64.0
}

/// Of a small number above the line, against the text around it: TeX's script
/// size, and its height above the line for a superscript.
const RAISED: (f32, f32) = (0.7, 0.413);

/// The box of a task with the blank after it, in em.
const TASK_BOX: f32 = 1.25;

/// From here on a text is bold.
const BOLD: u16 = 700;

/// Indentation leaves this much for the text, in em, where there is as much.
const LEAST_TEXT: f32 = 10.0;

/// Where a row is, and the text of its type in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Line {
    pub top: Units,
    pub height: Units,
    pub baseline: Units,
    /// Above and below the baseline: the height of a caret.
    pub ascent: Units,
    pub descent: Units,
}

/// Where an object is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Set {
    /// Its number in [`Shown::objects`].
    pub object: u32,
    pub row: u32,
    pub x: f32,
    /// Of one em; of an image or a diagram, how many times as large as it is.
    pub size: f32,
    /// Those of the pieces of a formula in [`Laid::places`].
    pub places: Range<u32>,
}

/// What is drawn beside the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drawn {
    /// The space at the left of a quote.
    Quote(Option<Alert>),
    Code,
    Rule,
    /// The space at the left of the first row of an item.
    Bullet,
}

/// A place for something beside the text. The painter decides how much of it is
/// filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub drawn: Drawn,
    pub x: f32,
    pub width: f32,
    pub top: Units,
    pub height: Units,
}

/// A block as it is set in a text area of a certain width.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Laid {
    pub shown: Shown,
    /// Its offsets are those of [`Shown::text`].
    pub sheet: Sheet,
    /// One for each row.
    pub lines: Vec<Line>,
    pub sets: Vec<Set>,
    /// The numbers of the sets whose ink can leave their line: their formula has a
    /// `\smash`. Ascending.
    pub smashed: Box<[u32]>,
    /// Where the pieces of the formulas are, to the right of their [`Set::x`] and
    /// below the baseline, in em.
    pub places: Vec<[f32; 2]>,
    pub frames: Vec<Frame>,
    /// The number of an item or of a footnote, on the baseline of the first row.
    pub number: Sheet,
    pub height: Units,
    /// Of a table that is not shown as source.
    pub grid: Option<Grid>,
    /// The upper edge of its [`Room`].
    pub room: Units,
    pub basis: Basis,
}

/// What a block was laid out with, beside its text, the settings and the width.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Basis {
    /// The formulas that depend on others of the document.
    pub used: Arc<[Used]>,
    pub reveal: Reveal,
    /// Its images, or its diagram.
    pub externals: Arc<[Seen]>,
    pub room: Option<Room>,
}

/// The space for a preview, below the row that shows the end of its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Room {
    /// The end of the source, in the block.
    pub after: u32,
    pub height: Units,
    /// The preview can still get another height by itself.
    pub is_waiting: bool,
}

impl Basis {
    /// Whether the size of something is not known yet.
    pub fn is_waiting(&self) -> bool {
        self.externals.iter().any(|seen| seen.look == State::Open)
            || self.room.is_some_and(|room| room.is_waiting)
    }
}

/// What a view gives to a block, beside the settings and the width.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Given<'a> {
    pub document: &'a DocumentId,
    pub numbers: Numbers<'a>,
    pub reveal: &'a Reveal,
    pub room: Option<Room>,
    /// How images and diagrams look that are not to look as they do now.
    pub looks: Option<&'a HashMap<ExternalId, State>>,
    /// Lays out this part by itself, as a preview of it.
    pub only: Option<&'a Subject>,
}

/// What all blocks of a view are set with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Area<'a> {
    pub settings: &'a Settings,
    pub definitions: &'a Definitions,
    /// Of the text area.
    pub width: f32,
}

/// The height of a block that is not laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Guess {
    /// It is right.
    Exact(Units),
    /// Greater than 0.
    About(Units),
}

impl Area<'_> {
    fn metrics(&self) -> &Metrics {
        &self.settings.metrics
    }

    fn type_of(&self, base: Base) -> &Type {
        let metrics = self.metrics();
        match base {
            Base::Text => &metrics.text,
            Base::Code => &metrics.code,
            Base::Heading(level) => &metrics.headings[usize::from(level.clamp(1, 6)) - 1],
        }
    }

    /// The left edge and the width of a block in `depth` containers.
    pub fn column(&self, depth: usize) -> (f32, f32) {
        let left = self.indent(depth) * depth as f32;
        (left, self.width - left)
    }

    /// The indentation for each container, for `depth` of them.
    fn indent(&self, depth: usize) -> f32 {
        if depth == 0 || self.settings.mode == Mode::Source {
            return 0.0;
        }
        let least = LEAST_TEXT * self.metrics().text.size;
        let most = (self.width - least).max(0.0);
        self.metrics().indent.get().min(most / depth as f32)
    }

    /// The height of a block, without a layout. O(spans).
    pub fn guess(&self, source: &str, body: &Body, reveal: &Reveal) -> Guess {
        let mode = self.settings.mode;
        let gap = units(self.metrics().gap.get());
        let base = match body.kind {
            _ if mode == Mode::Source => Base::Code,
            Kind::Heading { level } => Base::Heading(level),
            Kind::Blank { .. } | Kind::Paragraph | Kind::Math | Kind::Rule | Kind::AlertMarker => {
                Base::Text
            }
            Kind::Table { .. } if *reveal != Reveal::All => Base::Text,
            _ => Base::Code,
        };
        let line = self.type_of(base);
        let height = units(line.line);
        if base == Base::Text && matches!(body.kind, Kind::Table { .. }) {
            // Every cell in one row, and no row for the delimiters.
            let rows = source.lines().count().saturating_sub(1).max(1);
            let height = height + 2 * units(self.metrics().padding.get() / 2.0);
            return Guess::About(rows as Units * height);
        }
        match body.kind {
            Kind::Blank { .. } if mode == Mode::Preview => return Guess::Exact(gap),
            // One that is source can show blanks and the syntax of a container.
            Kind::Blank { lines }
                if (mode == Mode::Live && *reveal == Reveal::Nothing) || body.path.is_empty() =>
            {
                return Guess::Exact(height * Units::from(lines));
            }
            _ if is_silent(body, mode, reveal) => return Guess::Exact(0),
            _ => {}
        }
        let breaks = match (mode, body.kind) {
            (Mode::Source, _) | (_, Kind::Table { .. } | Kind::Source) => {
                source.bytes().filter(|b| *b == b'\n').count()
            }
            (Mode::Preview, Kind::Paragraph) => 0,
            _ => {
                let breaks = body.spans.iter();
                breaks.filter(|s| matches!(s.what, What::Break(_))).count()
            }
        };
        // A byte is about 0.45 em wide, in Latin as well as in Chinese.
        let width = self.width - self.indent(body.path.len()) * body.path.len() as f32;
        let row = (width / (0.45 * line.size)).max(1.0);
        let long = (body.len as f32 / row) as Units;
        let rows = (breaks as Units).max(long).max(1);
        Guess::About(rows * height)
    }
}

/// Sets a block. `source` is its text. O(its size), beside its formulas.
pub(crate) fn lay_out(
    res: &mut Resources,
    area: &Area<'_>,
    given: &Given<'_>,
    source: &str,
    body: &Body,
) -> Laid {
    let settings = area.settings;
    let Resources {
        fonts,
        math,
        externals,
        ..
    } = res;
    let host = &*fonts;
    let (mut used, nothing) = (Vec::new(), Uses::default());
    let mut formula = |at, tex: &str, display| {
        let census = math.census(area.definitions, tex, display);
        let own = census.map(|census| given.numbers.used(at, census));
        let request = Request {
            definitions: area.definitions,
            source: tex,
            display,
            uses: own.as_ref().map_or(&nothing, Used::uses),
        };
        let formula = math.formula(request, &|c| host.host_glyph(c));
        used.extend(own.filter(Used::is_open));
        formula
    };
    let mut external = |of: Of<'_>| {
        let mut seen = externals.find(given.document, of);
        if let Some(look) = given.looks.and_then(|looks| looks.get(&seen.id)) {
            seen.look = *look;
        }
        seen
    };
    let mut around = Around {
        mode: settings.mode,
        alerts: &settings.alerts,
        reveal: given.reveal,
        only: given
            .only
            .filter(|only| only.is_inline(body))
            .map(|only| only.range.clone()),
        formula: &mut formula,
        external: &mut external,
    };
    let shown = Shown::new(source, body, &mut around);
    let seen = shown.objects.iter().filter_map(|o| o.thing.external());
    let externals = seen.cloned().collect();
    let mut laid = Laid {
        shown,
        basis: Basis {
            used: used.into(),
            reveal: given.reveal.clone(),
            externals,
            room: given.room,
        },
        ..Laid::default()
    };
    if laid.shown.units.is_empty() {
        if let Guess::Exact(height) = area.guess(source, body, given.reveal) {
            laid.height = height;
        }
        return laid;
    }
    let (mut left, mut width) = area.column(body.path.len());
    // A diagram that is drawn has no panel.
    let is_code = matches!(body.kind, Kind::Code { .. })
        && settings.mode != Mode::Source
        && laid.shown.base == Base::Code;
    let padding = match is_code {
        true => settings.metrics.padding,
        false => Length::ZERO,
    };
    let text_left = left;
    let text_width = width;
    let beside = padding.get().min(width / 2.0);
    left += beside;
    width -= 2.0 * beside;
    laid.height = units(padding.get());
    // The unit with the end of what the room is for.
    let last = laid.shown.units.len() - 1;
    let above = given.room.map(|room| {
        let end = laid.shown.place(room.after, Affinity::Before);
        let units = &laid.shown.units;
        units.partition_point(|unit| unit.shown.end < end).min(last)
    });
    let mut setter = Setter {
        fonts,
        area,
        base: area.type_of(laid.shown.base).clone(),
        left,
        width,
        beside: text_left,
        behind: 0.0,
        laid,
        runs: Vec::new(),
        extents: Vec::new(),
        look: 0,
        object: 0,
    };
    let table = std::mem::take(&mut setter.laid.shown.table);
    if table.columns > 0 {
        setter.table(&table);
    } else {
        for number in 0..=last {
            let unit = setter.laid.shown.units[number].clone();
            match unit.alone {
                Some(object) => setter.alone(object),
                None => {
                    let cut = setter.shape(unit.shown.clone());
                    setter.text(cut, &unit, Align::None);
                }
            }
            if above == Some(number) && number < last {
                setter.room(given.room);
            }
        }
    }
    setter.laid.shown.table = table;
    setter.laid.height += units(padding.get());
    let panel = setter.laid.height;
    if above == Some(last) {
        setter.room(given.room);
    }
    if settings.mode != Mode::Source && given.only.is_none() {
        setter.containers(body, area.indent(body.path.len()), !given.reveal.at(0).0);
    }
    let mut laid = setter.laid;
    let drawn = match body.kind {
        _ if is_code => Some(Drawn::Code),
        Kind::Rule if settings.mode != Mode::Source && !given.reveal.at(0).0 => Some(Drawn::Rule),
        _ => None,
    };
    laid.frames.extend(drawn.map(|drawn| Frame {
        drawn,
        x: text_left,
        width: text_width,
        top: 0,
        height: panel,
    }));
    let is_smashed = |set: &Set| match &laid.shown.objects[set.object as usize].thing {
        Thing::Formula(formula) => formula.smashed,
        _ => false,
    };
    let sets = laid.sets.iter().zip(0..);
    laid.smashed = sets
        .filter_map(|(set, i)| is_smashed(set).then_some(i))
        .collect();
    laid
}

/// How much smaller something has to be to fit into `width`.
fn fit(width: f32, needs: f32) -> f32 {
    match needs > width {
        true => width / needs,
        false => 1.0,
    }
}

/// The text of a unit whose parts have a width.
struct Cut {
    shaped: Shaped,
    /// The number of each of its objects in [`Shown::objects`], and its em.
    sizes: Vec<(u32, f32)>,
}

/// The distance of the tab stops: four blanks.
pub(crate) fn tab(fonts: &Fonts, wanted: WantedId, font: &Type) -> f32 {
    4.0 * fonts.blank(wanted).max(0.1) * font.size
}

/// The baseline of a line of text alone, from the upper edge of the line, and how
/// far the text reaches above and below it. The text stands in the middle.
pub(crate) fn baseline(fonts: &Fonts, wanted: WantedId, font: &Type) -> (Units, [f32; 2]) {
    let (ascent, descent) = fonts.extent(wanted);
    let (ascent, descent) = (ascent * font.size, descent * font.size);
    let above = units(ascent + (font.line - ascent - descent) / 2.0);
    (above, [ascent, descent])
}

struct Setter<'a> {
    fonts: &'a mut Fonts,
    area: &'a Area<'a>,
    base: Type,
    /// Of the rows.
    left: f32,
    width: f32,
    /// The space at the left of them, for what hangs in it.
    beside: f32,
    /// That at the right of them, for blanks at the end of a row.
    behind: f32,
    laid: Laid,
    /// For the unit that is being set.
    runs: Vec<Run>,
    extents: Vec<Extent>,
    /// The next ones of the block.
    look: usize,
    object: usize,
}

impl Setter<'_> {
    /// Leaves the space for a preview.
    fn room(&mut self, room: Option<Room>) {
        self.laid.room = self.laid.height;
        self.laid.height += room.map_or(0, |room| room.height);
    }

    fn wanted(&mut self, family: &Type, style: Style) -> WantedId {
        self.fonts.wanted(&Wanted {
            family: family.family.clone(),
            weight: match style.has(Style::STRONG) {
                true => family.weight.max(BOLD),
                false => family.weight,
            },
            slanted: style.has(Style::SLANTED),
        })
    }

    fn run(&mut self, look: Look, start: u32) -> Run {
        let metrics = self.area.metrics();
        let base = self.base.clone();
        let style = look.style;
        let is_code = style.has(Style::CODE) && self.laid.shown.base != Base::Code;
        let wanted = match is_code {
            true => self.wanted(&metrics.code, style),
            false => self.wanted(&base, style),
        };
        let mut size = base.size;
        if is_code {
            size *= metrics.code.size / metrics.text.size;
        }
        let mut raise = 0.0;
        if style.has(Style::RAISED) {
            raise = RAISED.1 * size;
            size *= RAISED.0;
        }
        Run {
            start,
            wanted,
            size,
            raise,
            style,
        }
    }

    /// Sets the cells of a table.
    fn table(&mut self, table: &Cells) {
        let (left, width, columns) = (self.left, self.width, table.columns);
        // At least half of the width is for the text.
        let padding = self.area.metrics().padding.get();
        let padding = padding.min(width / (4 * columns) as f32);
        let above = units(self.area.metrics().padding.get() / 2.0);

        // Every cell is shaped once. What it needs says how wide its column is.
        let mut needs = vec![Needs::default(); columns];
        let mut cuts = Vec::with_capacity(self.laid.shown.units.len());
        let tab = self.tab();
        for (i, cell) in table.cells.iter().enumerate() {
            for unit in cell.units.clone() {
                let unit = self.laid.shown.units[unit].clone();
                let cut = unit.alone.is_none().then(|| self.shape(unit.shown));
                let own = match (&cut, unit.alone) {
                    (Some(cut), _) => cut.shaped.needs(unit.hang, tab),
                    (None, Some(object)) => self.needs(object),
                    (None, None) => Needs::default(),
                };
                let needs = &mut needs[i % columns];
                needs.least = needs.least.max(own.least);
                needs.most = needs.most.max(own.most);
                cuts.push(cut);
            }
        }
        let room = width - 2.0 * padding * columns as f32;
        let widths = table::columns(&needs, room);
        let mut grid = Grid::default();
        grid.edges.push(left);
        for width in &widths {
            let last = grid.edges[grid.edges.len() - 1];
            grid.edges.push(last + width + 2.0 * padding);
        }

        (self.beside, self.behind) = (padding, padding);
        for band in table.cells.chunks(columns) {
            let top = self.laid.height;
            let first = grid.cells.len();
            for (column, cell) in band.iter().enumerate() {
                (self.left, self.width) = (grid.edges[column] + padding, widths[column]);
                self.laid.height = top + above;
                let from = self.laid.lines.len() as u32;
                for unit in cell.units.clone() {
                    let cut = cuts[unit].take();
                    let unit = self.laid.shown.units[unit].clone();
                    match (cut, unit.alone) {
                        (Some(cut), _) => self.text(cut, &unit, cell.align),
                        (None, Some(object)) => self.alone(object),
                        (None, None) => {}
                    }
                }
                grid.cells.push(from..self.laid.lines.len() as u32);
            }
            let bottom = self.level(top + above, &grid.cells[first..]);
            self.laid.height = bottom + above;
            grid.bands.push(top..self.laid.height);
        }
        (self.left, self.width) = (left, width);
        self.laid.grid = Some(grid);
    }

    /// Brings the first rows of `cells`, which begin at `top`, on one baseline.
    /// Where the lowest one ends.
    fn level(&mut self, top: Units, cells: &[Range<u32>]) -> Units {
        let cells = cells.iter().filter(|rows| !rows.is_empty());
        let cells = cells.map(|rows| rows.start as usize..rows.end as usize);
        let lines = &mut self.laid.lines;
        let first = cells.clone().map(|rows| lines[rows.start].baseline).max();
        let mut bottom = top;
        for rows in cells {
            let down = first.unwrap_or(top) - lines[rows.start].baseline;
            for line in &mut lines[rows] {
                line.top += down;
                line.baseline += down;
                bottom = bottom.max(line.top + line.height);
            }
        }
        bottom
    }

    /// The width of a formula or a diagram that stands alone.
    fn needs(&mut self, object: u32) -> Needs {
        self.object = object as usize + 1;
        let size = self.base.size;
        let (em, width) = self.wide(object, size).unwrap_or_default();
        let width = em * width;
        Needs {
            least: width,
            most: width,
        }
    }

    /// Gives the text of a unit its widths. The units come in their order.
    fn shape(&mut self, range: Range<u32>) -> Cut {
        self.runs.clear();
        self.extents.clear();
        let mut sizes = Vec::new();
        while let Some(look) = self.laid.shown.looks.get(self.look).copied()
            && look.start < range.end
        {
            let start = look.start.max(range.start) - range.start;
            let run = self.run(look, start);
            self.runs.push(run);
            self.look += 1;
        }
        // The last one can go on in the next unit.
        self.look = self.look.saturating_sub(1);
        if self.runs.is_empty() {
            let look = Look {
                start: 0,
                style: Style::default(),
            };
            let run = self.run(look, 0);
            self.runs.push(run);
        }
        while let Some(object) = self.laid.shown.objects.get(self.object)
            && object.shown.start < range.end
        {
            // Only a text can begin before the unit.
            let at = object.shown.start.saturating_sub(range.start);
            let run = self.runs.partition_point(|r| r.start <= at).max(1) - 1;
            let size = self.runs[run].size;
            if let Some((em, width)) = self.wide(self.object as u32, size) {
                let width = width * em;
                self.extents.push(Extent { at, width });
                sizes.push((self.object as u32, em));
            }
            self.object += 1;
        }
        let unit = text::Unit {
            text: &self.laid.shown.text[range.start as usize..range.end as usize],
            runs: &self.runs,
            objects: &self.extents,
        };
        Cut {
            shaped: text::shape(self.fonts, &unit),
            sizes,
        }
    }

    fn thing(&self, object: u32) -> &Thing {
        &self.laid.shown.objects[object as usize].thing
    }

    /// One em of an object in a text of `size`, and its width in em. For a picture
    /// this is 1, and it has a size of its own. `None` if it is text.
    fn wide(&self, object: u32, size: f32) -> Option<(f32, f32)> {
        match self.thing(object) {
            Thing::Formula(formula) => Some((size, formula.width)),
            Thing::TaskBox { .. } => Some((size, TASK_BOX)),
            Thing::Footnote => None,
            Thing::Image(seen) | Thing::Diagram(seen) => Some((1.0, self.picture(seen)?.width())),
        }
    }

    /// How large an image or a diagram is drawn, if it is drawn.
    fn picture(&self, seen: &Seen) -> Option<Size> {
        match seen.look {
            State::Open => Some(self.area.metrics().placeholder),
            State::Ready(size) => Some(size),
            State::Failed | State::Blocked => None,
        }
    }

    fn tab(&mut self) -> f32 {
        let base = self.base.clone();
        let wanted = self.wanted(&base, Style::default());
        tab(self.fonts, wanted, &base)
    }

    /// Sets the text of a unit.
    fn text(&mut self, cut: Cut, unit: &Unit, align: Align) {
        let Cut {
            mut shaped,
            mut sizes,
        } = cut;
        for (number, (object, em)) in (0..).zip(&mut sizes) {
            let Some((_, width)) = self.wide(*object, *em) else {
                continue;
            };
            let is_box = matches!(self.thing(*object), Thing::TaskBox { .. });
            let part = fit(self.width, width * *em);
            if part < 1.0 && !is_box {
                *em *= part;
                shaped.resize(number, width * *em);
            }
        }
        let first = self.laid.sheet.rows.len();
        let room = Space {
            at: unit.shown.start,
            left: f64::from(self.left),
            width: self.width,
            align,
            tab: self.tab(),
            hang: unit.hang,
            beside: self.beside,
            behind: self.behind,
        };
        shaped.place(&room, &mut self.laid.sheet);
        for row in first..self.laid.sheet.rows.len() {
            let objects = self.laid.sheet.rows[row].objects.clone();
            let mut formulas = (0.0f32, 0.0f32);
            for placed in objects.start as usize..objects.end as usize {
                let placed = &mut self.laid.sheet.objects[placed];
                let (object, size) = sizes[placed.object as usize];
                placed.object = object;
                let x = placed.x;
                let from = self.laid.places.len() as u32;
                match &self.laid.shown.objects[object as usize].thing {
                    Thing::Formula(formula) => {
                        let down = formula.place(formula.width, &mut self.laid.places).down;
                        formulas.0 = formulas.0.max(formula.ascent * size);
                        formulas.1 = formulas.1.max((formula.descent + down) * size);
                    }
                    Thing::Image(seen) | Thing::Diagram(seen) => {
                        let picture = self.picture(seen).unwrap_or_default();
                        formulas.0 = formulas.0.max(picture.height() * size);
                    }
                    Thing::TaskBox { .. } | Thing::Footnote => {}
                }
                self.laid.sets.push(Set {
                    object,
                    row: row as u32,
                    x,
                    size,
                    places: from..self.laid.places.len() as u32,
                });
            }
            self.line(formulas);
        }
    }

    /// Sets the row of a display formula or of a diagram, which takes the whole
    /// line.
    fn alone(&mut self, object: u32) {
        self.object = object as usize + 1;
        let formula = match self.thing(object) {
            Thing::Formula(formula) => formula.clone(),
            Thing::Image(seen) | Thing::Diagram(seen) => {
                let picture = self.picture(seen).unwrap_or_default();
                let size = fit(self.width, picture.width());
                let width = picture.width() * size;
                let left = self.left + (self.width - width) / 2.0;
                self.row(object, left, [left, left + width], size, 0..0);
                return self.line((picture.height() * size, 0.0));
            }
            Thing::TaskBox { .. } | Thing::Footnote => return,
        };
        let size = self.base.size;
        let needs = formula.width * size;
        // What is made smaller stands as in the narrowest line that has room for
        // it. Its size can be 0, so that line is not `width / size`.
        let (size, line) = match needs > self.width {
            true => (size * fit(self.width, needs), formula.width),
            false => (size, self.width / size),
        };
        let places = &mut self.laid.places;
        let from = places.len() as u32;
        let extent = formula.place(line, places);
        let places = from..places.len() as u32;
        let ends = [extent.left, extent.right].map(|x| self.left + x * size);
        self.row(object, self.left, ends, size, places);
        let descent = formula.descent + extent.down;
        self.line((formula.ascent * size, descent * size));
    }

    /// Adds the row of an object that stands alone, from `left` to `right`. It
    /// begins at `x`, which for a formula is the start of the line.
    fn row(&mut self, object: u32, x: f32, ends: [f32; 2], size: f32, places: Range<u32>) {
        let [left, right] = ends;
        let shown = self.laid.shown.objects[object as usize].shown.clone();
        let sheet = &mut self.laid.sheet;
        let (cells, row) = (sheet.cells.len() as u32, sheet.rows.len() as u32);
        let (glyphs, objects) = (sheet.glyphs.len() as u32, sheet.objects.len() as u32);
        sheet.cells.push(Cell {
            start: shown.start,
            left,
            right,
            level: 0,
        });
        sheet.objects.push(text::Placed { object, x: left });
        sheet.rows.push(Row {
            text: shown,
            cells: cells..cells + 1,
            glyphs: glyphs..glyphs,
            objects: objects..objects + 1,
            left,
            right,
            rtl: false,
            soft: false,
        });
        self.laid.sets.push(Set {
            object,
            row,
            x,
            size,
            places,
        });
    }

    /// Adds the place of the next row. `formulas` is how far its formulas reach
    /// above and below the baseline.
    fn line(&mut self, formulas: (f32, f32)) {
        let base = self.base.clone();
        let wanted = self.wanted(&base, Style::default());
        let (above, [ascent, descent]) = baseline(self.fonts, wanted, &base);
        let below = units(base.line) - above;
        let space = self.area.metrics().space.get();
        let reach = |formula: f32| match formula > 0.0 {
            true => units(formula + space),
            false => Units::MIN,
        };
        let (above, below) = (above.max(reach(formulas.0)), below.max(reach(formulas.1)));
        let top = self.laid.height;
        self.laid.lines.push(Line {
            top,
            height: above + below,
            baseline: top + above,
            ascent: units(ascent),
            descent: units(descent),
        });
        self.laid.height += above + below;
    }

    /// What the containers around the block draw at its left. `begins` says that
    /// their markers are not shown as source.
    fn containers(&mut self, body: &Body, step: f32, begins: bool) {
        let height = self.laid.height;
        let first = self.laid.lines[0];
        for (depth, container) in body.path.iter().enumerate() {
            let x = step * depth as f32;
            let frame = |drawn, top, height| Frame {
                drawn,
                x,
                width: step,
                top,
                height,
            };
            let number = match container.kind {
                Within::Quote { alert } => {
                    self.laid.frames.push(frame(Drawn::Quote(alert), 0, height));
                    continue;
                }
                _ if !container.opens || !begins => continue,
                // The box is in the text.
                Within::Item { task: Some(_), .. } => continue,
                Within::Item { number: None, .. } => {
                    let bullet = frame(Drawn::Bullet, first.top, first.height);
                    self.laid.frames.push(bullet);
                    continue;
                }
                Within::Item {
                    number: Some((number, after)),
                    ..
                } => format!("{number}{}", char::from(after)),
                Within::Footnote { number, .. } => match number {
                    Some(number) => format!("{number}."),
                    None => continue,
                },
            };
            self.number(&number, x + step);
        }
    }

    /// Sets `number` so that it ends a blank before `right`.
    fn number(&mut self, number: &str, right: f32) {
        let text = self.area.metrics().text.clone();
        let wanted = self.wanted(&text, Style::default());
        let run = Run {
            start: 0,
            wanted,
            size: text.size,
            raise: 0.0,
            style: Style::default(),
        };
        let sheet = &mut self.laid.number;
        let from = sheet.glyphs.len();
        let unit = text::Unit {
            text: number,
            runs: &[run],
            objects: &[],
        };
        let room = Space {
            at: 0,
            left: 0.0,
            width: f32::INFINITY,
            align: Align::Left,
            tab: text.size,
            hang: 0,
            beside: 0.0,
            behind: 0.0,
        };
        text::shape(self.fonts, &unit).place(&room, sheet);
        let width = sheet.rows.last().map_or(0.0, |row| row.right);
        let x = right - self.fonts.blank(wanted) * text.size - width;
        for glyph in &mut sheet.glyphs[from..] {
            glyph.x += x;
        }
    }
}
