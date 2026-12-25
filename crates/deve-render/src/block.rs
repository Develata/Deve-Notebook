//! A block to rows and frames.
//!
//! Places from left to right are `f32` and count from the left edge of the text
//! area. Heights are whole numbers of 1/64 of a logical unit and count from the
//! top of the block, so that a sum of them is the same in every order.

use std::{ops::Range, sync::Arc};

use crate::{
    fonts::{Fonts, Wanted, WantedId},
    geometry::Length,
    math::{Definitions, Engine, Request, Uses},
    numbers::{Numbers, Used},
    reveal::Reveal,
    settings::{Metrics, Mode, Settings, Type},
    shown::{Around, Base, Look, Object, Shown, Thing, is_silent},
    source::model::{Alert, Body, Kind, What, Within},
    text::{self, Cell, Extent, Row, Run, Sheet, Style},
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
    /// Of one em.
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
    /// Where the pieces of the formulas are, to the right of their [`Set::x`] and
    /// below the baseline, in em.
    pub places: Vec<[f32; 2]>,
    pub frames: Vec<Frame>,
    /// The number of an item or of a footnote, on the baseline of the first row.
    pub number: Sheet,
    pub height: Units,
    pub basis: Basis,
}

/// What a block was laid out with, beside its text, the settings and the width.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Basis {
    /// The formulas that depend on others of the document.
    pub used: Arc<[Used]>,
    pub reveal: Reveal,
}

/// What a view gives to a block, beside the settings and the width.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Given<'a> {
    pub numbers: Numbers<'a>,
    pub reveal: &'a Reveal,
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
            _ => Base::Code,
        };
        let line = self.type_of(base);
        let height = units(line.line);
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
    fonts: &mut Fonts,
    math: &mut Engine,
    area: &Area<'_>,
    given: &Given<'_>,
    source: &str,
    body: &Body,
) -> Laid {
    let settings = area.settings;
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
    let mut around = Around {
        mode: settings.mode,
        alerts: &settings.alerts,
        reveal: given.reveal,
        formula: &mut formula,
    };
    let shown = Shown::new(source, body, &mut around);
    let mut laid = Laid {
        shown,
        basis: Basis {
            used: used.into(),
            reveal: given.reveal.clone(),
        },
        ..Laid::default()
    };
    if laid.shown.units.is_empty() {
        if let Guess::Exact(height) = area.guess(source, body, given.reveal) {
            laid.height = height;
        }
        return laid;
    }
    let step = area.indent(body.path.len());
    let mut left = step * body.path.len() as f32;
    let mut width = area.width - left;
    let is_code = matches!(body.kind, Kind::Code { .. }) && settings.mode != Mode::Source;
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
    let mut setter = Setter {
        fonts,
        area,
        base: area.type_of(laid.shown.base).clone(),
        left,
        width,
        indent: left - beside,
        laid,
        runs: Vec::new(),
        extents: Vec::new(),
        sizes: Vec::new(),
        look: 0,
        object: 0,
    };
    for unit in 0..setter.laid.shown.units.len() {
        let unit = &setter.laid.shown.units[unit];
        match (unit.formula, unit.shown.clone()) {
            (Some(object), _) => setter.formula(object),
            (None, shown) => setter.text(shown, unit.hang),
        }
    }
    setter.laid.height += units(padding.get());
    if settings.mode != Mode::Source {
        setter.containers(body, step, !given.reveal.at(0).0);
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
        height: laid.height,
    }));
    laid
}

/// How much smaller something has to be to fit into `width`.
fn fit(width: f32, needs: f32) -> f32 {
    match needs > width {
        true => width / needs,
        false => 1.0,
    }
}

struct Setter<'a> {
    fonts: &'a mut Fonts,
    area: &'a Area<'a>,
    base: Type,
    /// Of the rows.
    left: f32,
    width: f32,
    /// The space at the left of the block, for what hangs in it.
    indent: f32,
    laid: Laid,
    /// For the unit that is being set.
    runs: Vec<Run>,
    extents: Vec<Extent>,
    /// The number of each of these in [`Shown::objects`], and its em.
    sizes: Vec<(u32, f32)>,
    /// The next ones of the block.
    look: usize,
    object: usize,
}

impl Setter<'_> {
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

    /// Sets the text of a unit. The first `hang` bytes of it hang.
    fn text(&mut self, range: Range<u32>, hang: u32) {
        self.runs.clear();
        self.extents.clear();
        self.sizes.clear();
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
            let at = object.shown.start - range.start;
            let run = self.runs.partition_point(|r| r.start <= at).max(1) - 1;
            let size = self.runs[run].size;
            let set = match &object.thing {
                Thing::Formula(formula) => {
                    let em = size * fit(self.width, formula.width * size);
                    Some((em, formula.width * em))
                }
                Thing::TaskBox { .. } => Some((size, TASK_BOX * size)),
                Thing::Footnote => None,
            };
            if let Some((em, width)) = set {
                self.extents.push(Extent { at, width });
                self.sizes.push((self.object as u32, em));
            }
            self.object += 1;
        }
        let first = self.laid.sheet.rows.len();
        let base = self.base.clone();
        let blank = {
            let wanted = self.wanted(&base, Style::default());
            self.fonts.blank(wanted)
        };
        let unit = text::Unit {
            text: &self.laid.shown.text[range.start as usize..range.end as usize],
            at: range.start,
            left: self.left,
            runs: &self.runs,
            objects: &self.extents,
            tab: 4.0 * blank.max(0.1) * base.size,
            hang,
            room: self.indent,
        };
        text::lay_out(self.fonts, &unit, self.width, &mut self.laid.sheet);
        for row in first..self.laid.sheet.rows.len() {
            let objects = self.laid.sheet.rows[row].objects.clone();
            let mut formulas = (0.0f32, 0.0f32);
            for placed in &mut self.laid.sheet.objects[objects.start as usize..objects.end as usize]
            {
                let (object, size) = self.sizes[placed.object as usize];
                placed.object = object;
                let places = &mut self.laid.places;
                let from = places.len() as u32;
                let thing = &self.laid.shown.objects[object as usize].thing;
                if let Thing::Formula(formula) = thing {
                    let down = formula.place(formula.width, places).down;
                    formulas.0 = formulas.0.max(formula.ascent * size);
                    formulas.1 = formulas.1.max((formula.descent + down) * size);
                }
                self.laid.sets.push(Set {
                    object,
                    row: row as u32,
                    x: placed.x,
                    size,
                    places: from..places.len() as u32,
                });
            }
            self.line(formulas);
        }
    }

    /// Sets the row of a display formula, which takes the whole line.
    fn formula(&mut self, object: u32) {
        self.object = object as usize + 1;
        let Object { shown, thing, .. } = &self.laid.shown.objects[object as usize];
        let Thing::Formula(formula) = thing else {
            return;
        };
        let (shown, formula) = (shown.clone(), formula.clone());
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
        let [left, right] = [extent.left, extent.right].map(|x| self.left + x * size);
        let sheet = &mut self.laid.sheet;
        let (cells, row) = (sheet.cells.len() as u32, sheet.rows.len() as u32);
        let (glyphs, objects) = (sheet.glyphs.len() as u32, sheet.objects.len() as u32);
        sheet.cells.push(Cell {
            start: shown.start,
            left,
            right,
            rtl: false,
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
            x: self.left,
            size,
            places,
        });
        let descent = formula.descent + extent.down;
        self.line((formula.ascent * size, descent * size));
    }

    /// Adds the place of the next row. `formulas` is how far its formulas reach
    /// above and below the baseline.
    fn line(&mut self, formulas: (f32, f32)) {
        let base = self.base.clone();
        let wanted = self.wanted(&base, Style::default());
        let (ascent, descent) = self.fonts.extent(wanted);
        let (ascent, descent) = (ascent * base.size, descent * base.size);
        // The text stands in the middle of its line.
        let line = units(base.line);
        let above = units(ascent + (base.line - ascent - descent) / 2.0);
        let below = line - above;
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
            at: 0,
            left: 0.0,
            runs: &[run],
            objects: &[],
            tab: text.size,
            hang: 0,
            room: 0.0,
        };
        text::lay_out(self.fonts, &unit, f32::INFINITY, sheet);
        let width = sheet.rows.last().map_or(0.0, |row| row.right);
        let x = right - self.fonts.blank(wanted) * text.size - width;
        for glyph in &mut sheet.glyphs[from..] {
            glyph.x += x;
        }
    }
}
