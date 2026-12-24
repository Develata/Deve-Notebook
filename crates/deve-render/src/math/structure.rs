//! The groups of a formula, found without reading it, and the repairs made in
//! them.

use std::{borrow::Cow, cmp::Reverse, collections::HashMap, ops::Range};

use ratex_lexer::Lexer;

use super::macros::red;

/// RaTeX reads 32 levels.
const MOST_LEVELS: usize = 64;

/// How far a `[` looks for its `]`.
const BRACKET: usize = 64;

/// A stretch of the source that can be given up as a whole: a sign, a command
/// with the groups after it, a group, `\left…\right`, an environment.
struct Unit {
    range: Range<usize>,
    /// The next unit around it, which comes before it in the list.
    parent: Option<usize>,
    kind: Kind,
    /// Whether it was given up.
    marked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sign,
    /// A sign that ends the arguments before it: `&`, `\\`.
    Stop,
    /// A command, `^` or `_`, with this many groups after it.
    Call(usize),
    Group,
    Environment,
}

/// A repair: `text` stands for the source at `at`, which is empty for an
/// insertion.
pub(crate) struct Edit {
    pub at: Range<usize>,
    pub text: Cow<'static, str>,
    /// The unit it belongs to. It goes when that unit is given up.
    pub unit: Option<usize>,
    pub role: Role,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// The end of something open.
    Close,
    /// An argument or a delimiter that is missing.
    Fill,
    /// The source of a unit, in the colour of errors.
    Mark,
}

/// **Invariant:** `edits` are ascending and do not overlap. Those at one place
/// are in the order in which they stand there.
pub(crate) struct Structure<'a> {
    source: &'a str,
    units: Vec<Unit>,
    edits: Vec<Edit>,
}

/// What ends an open group.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End<'a> {
    Brace,
    Dollar,
    Right,
    Environment(&'a str),
}

struct Open<'a> {
    unit: usize,
    end: End<'a>,
    /// The first `&` or `\\` directly in the group. If the group has no end,
    /// it ends here: one cell must not swallow the next.
    stop: Option<usize>,
    /// The command whose groups may follow.
    call: Option<usize>,
}

impl<'a> Structure<'a> {
    /// `None` if the groups are nested too deeply. Takes O(source · levels).
    pub(crate) fn of(source: &'a str) -> Option<Self> {
        let mut tokens = Vec::new();
        let mut lexer = Lexer::new(source);
        loop {
            let token = lexer.next_span();
            if token.is_eof {
                break;
            }
            tokens.push((token.text, token.loc.start..token.loc.end));
        }
        // What is closed at the end must not stand in a comment.
        let last = tokens.last().map_or(0, |(_, range)| range.end);
        let comment = source[last..].contains('%');
        let mut scan = Scan {
            structure: Self {
                source,
                units: Vec::new(),
                edits: Vec::new(),
            },
            tokens,
            next: 0,
            open: Vec::new(),
            call: None,
            comment,
        };
        scan.run()?;
        let mut structure = scan.structure;
        // Stable, so that inner groups keep closing first.
        structure.edits.sort_by_key(|edit| edit.at.start);
        debug_assert!(structure.is_sound(), "{source}");
        Some(structure)
    }

    pub(crate) fn source(&self) -> &'a str {
        self.source
    }

    pub(crate) fn edits(&self) -> &[Edit] {
        &self.edits
    }

    /// The edits of the units that start before `end`.
    pub(crate) fn edits_before(&self, end: usize) -> impl Iterator<Item = &Edit> {
        self.edits.iter().filter(move |edit| {
            let unit = edit.unit.map_or(0, |unit| self.units[unit].range.start);
            edit.at.end <= end && unit < end.max(1)
        })
    }

    /// Whether nothing was repaired.
    pub(crate) fn is_whole(&self) -> bool {
        self.edits.is_empty()
    }

    pub(crate) fn range(&self, unit: usize) -> Range<usize> {
        self.units[unit].range.clone()
    }

    /// The units that lie in no other, in order.
    pub(crate) fn top(&self) -> Vec<usize> {
        let top = |unit: &usize| self.units[*unit].parent.is_none();
        let mut top: Vec<_> = (0..self.units.len()).filter(top).collect();
        top.sort_by_key(|&unit| self.units[unit].range.start);
        top
    }

    /// The commands of the source, each as often as it stands there.
    pub(crate) fn commands(&self) -> impl Iterator<Item = &'a str> {
        let source = self.source;
        let calls = self.units.iter();
        let calls = calls.filter(|unit| matches!(unit.kind, Kind::Call(_)));
        calls.filter_map(move |unit| command(&source[unit.range.start..]))
    }

    /// The smallest unit at `at`, or the last one before it.
    pub(crate) fn smallest(&self, at: usize) -> Option<usize> {
        let units = 0..self.units.len();
        let around = units
            .clone()
            .filter(|&unit| self.units[unit].range.contains(&at));
        let before = units.filter(|&unit| self.units[unit].range.end <= at);
        around
            .min_by_key(|&unit| self.units[unit].range.len())
            .or_else(|| before.max_by_key(|&unit| self.units[unit].range.end))
    }

    /// Whether the last unit before `at` in the same group is a command, which
    /// may lack an argument.
    pub(crate) fn follows_call(&self, at: usize) -> bool {
        let here = self.units.iter().rposition(|unit| unit.range.start == at);
        let parent = here.and_then(|here| self.units[here].parent);
        let units = self.units.iter().enumerate();
        let before = units.filter(|(_, unit)| unit.range.end <= at);
        let before = before.filter(|(_, unit)| here.is_none() || unit.parent == parent);
        // Of those that end together, the outermost, which comes first.
        let last = before.max_by_key(|(index, unit)| (unit.range.end, Reverse(*index)));
        last.is_some_and(|(_, unit)| matches!(unit.kind, Kind::Call(_)))
    }

    /// The first environment `name` that is not marked.
    pub(crate) fn environment(&self, name: &str) -> Option<usize> {
        let begin = format!(r"\begin{{{name}}}");
        (0..self.units.len()).find(|&unit| {
            self.units[unit].kind == Kind::Environment
                && !self.is_marked(unit)
                && self.source[self.range(unit)].starts_with(&begin)
        })
    }

    /// Where the arguments after `name` end, for the call that has the fewest,
    /// and the place there among the edits.
    pub(crate) fn stop_after(&self, name: &str) -> Option<(usize, usize)> {
        // For every group, what follows the unit at hand up to the next stop:
        // how many units, and where they end.
        let mut after: HashMap<Option<usize>, (usize, usize)> = HashMap::new();
        let mut found: Option<(usize, usize, usize)> = None;
        for (index, unit) in self.units.iter().enumerate().rev() {
            if unit.kind == Kind::Stop {
                after.remove(&unit.parent);
                continue;
            }
            let (count, end) = after.entry(unit.parent).or_insert((0, unit.range.end));
            if let Kind::Call(groups) = unit.kind
                && !self.is_marked(index)
                && command(&self.source[unit.range.start..]) == Some(name)
            {
                let fills = |edit: &&Edit| edit.role == Role::Fill && edit.at.start == *end;
                let fills = self.edits.iter().filter(fills).count();
                let call = (groups + *count + fills, *end, index);
                found = Some(found.map_or(call, |best| best.min(call)));
            }
            *count += 1;
        }
        let (_, end, call) = found?;
        let around = self.units[call].parent;
        // After what ends inside of the arguments, before what ends around
        // them.
        let place = self.edits.iter().position(|edit| {
            let inside = edit.unit != around
                && around.is_none_or(|around| {
                    edit.unit.is_some_and(|unit| self.is_within(unit, around))
                });
            edit.at.start > end || (edit.at.start == end && (edit.role == Role::Mark || !inside))
        });
        Some((end, place.unwrap_or(self.edits.len())))
    }

    /// The place of `at` among the edits, after everything that ends there.
    pub(crate) fn after_ends(&self, at: usize) -> usize {
        self.edits.partition_point(|edit| {
            edit.at.start < at || (edit.at.start == at && edit.role != Role::Mark)
        })
    }

    /// Inserts `text` at `at` before the edit `place`, three times at most, and
    /// not inside of what was given up.
    pub(crate) fn fill(&mut self, (at, place): (usize, usize), text: &'static str) -> bool {
        let same = |edit: &&Edit| edit.role == Role::Fill && edit.at.start == at;
        let is_given_up = |edit: &Edit| edit.at.start < at && at < edit.at.end;
        if self.edits.iter().filter(same).count() == 3 || self.edits.iter().any(is_given_up) {
            return false;
        }
        let unit = (0..self.units.len())
            .filter(|&unit| self.units[unit].range.start < at && at <= self.units[unit].range.end)
            .filter(|&unit| matches!(self.units[unit].kind, Kind::Group | Kind::Environment))
            .min_by_key(|&unit| self.units[unit].range.len());
        let edit = Edit {
            at: at..at,
            text: Cow::Borrowed(text),
            unit,
            role: Role::Fill,
        };
        self.edits.insert(place, edit);
        debug_assert!(self.is_sound(), "{}", self.source);
        true
    }

    /// Inserts an empty argument at the end of every cell whose last unit is a
    /// command. Whether there is one.
    pub(crate) fn fill_cells(&mut self) -> bool {
        let stops = self.units.iter().filter(|unit| unit.kind == Kind::Stop);
        let stops: Vec<_> = stops.map(|unit| unit.range.start).collect();
        let stops = stops.into_iter().filter(|&at| {
            let is_open = self.follows_call(at);
            is_open && self.fill((at, self.after_ends(at)), "{}")
        });
        stops.count() > 0
    }

    /// Gives up `unit`: its source is shown in the colour of errors. Whether it
    /// was not given up before.
    pub(crate) fn mark(&mut self, unit: usize) -> bool {
        if self.is_marked(unit) {
            return false;
        }
        self.units[unit].marked = true;
        let at = self.range(unit);
        let mut edits = std::mem::take(&mut self.edits);
        edits.retain(|edit| {
            let is_inside = at.start < edit.at.start && edit.at.end < at.end;
            !is_inside && !edit.unit.is_some_and(|inner| self.is_within(inner, unit))
        });
        self.edits = edits;
        let place = self.edits.partition_point(|edit| edit.at.start <= at.start);
        let edit = Edit {
            text: Cow::Owned(red(&self.source[at.clone()])),
            at,
            unit: Some(unit),
            role: Role::Mark,
        };
        self.edits.insert(place, edit);
        debug_assert!(self.is_sound(), "{}", self.source);
        true
    }

    /// Whether the invariant holds.
    fn is_sound(&self) -> bool {
        let mut pairs = self.edits.windows(2);
        pairs.all(|pair| pair[0].at.end <= pair[1].at.start)
    }

    /// A unit around `unit` and what may have made it unreadable: the unit
    /// before it, or else the next one around it.
    pub(crate) fn wider(&mut self, unit: usize) -> Option<usize> {
        let Unit { range, parent, .. } = &self.units[unit];
        let (range, parent) = (range.clone(), *parent);
        let before = (0..self.units.len())
            .filter(|&other| self.units[other].parent == parent)
            .filter(|&other| self.units[other].range.end <= range.start && other != unit)
            .max_by_key(|&other| self.units[other].range.end)
            .filter(|&other| matches!(self.units[other].kind, Kind::Call(_)));
        let Some(before) = before else {
            return parent;
        };
        let joined = self.units.len();
        self.units.push(Unit {
            range: self.units[before].range.start..range.end,
            parent,
            kind: Kind::Sign,
            marked: false,
        });
        self.units[before].parent = Some(joined);
        self.units[unit].parent = Some(joined);
        Some(joined)
    }

    /// Whether `unit` or something around it was given up.
    fn is_marked(&self, unit: usize) -> bool {
        self.around(unit).any(|unit| self.units[unit].marked)
    }

    fn around(&self, unit: usize) -> impl Iterator<Item = usize> {
        std::iter::successors(Some(unit), |unit| self.units[*unit].parent)
    }

    fn is_within(&self, unit: usize, outer: usize) -> bool {
        self.around(unit).any(|unit| unit == outer)
    }
}

/// The command at the start of `source`.
fn command(source: &str) -> Option<&str> {
    let name = source.strip_prefix('\\')?;
    let len = name
        .bytes()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'@');
    match len.count() {
        0 => None,
        len => Some(&source[..=len]),
    }
}

struct Scan<'a> {
    structure: Structure<'a>,
    tokens: Vec<(&'a str, Range<usize>)>,
    next: usize,
    open: Vec<Open<'a>>,
    /// As [`Open::call`], outside of every group.
    call: Option<usize>,
    /// Whether the source ends in a comment.
    comment: bool,
}

impl<'a> Scan<'a> {
    fn run(&mut self) -> Option<()> {
        while let Some((text, range)) = self.tokens.get(self.next).cloned() {
            self.next += 1;
            let start = range.start;
            match text {
                " " => {}
                "{" => self.begin(range, End::Brace, Kind::Group)?,
                "}" => {
                    self.end(End::Brace, range);
                }
                r"\left" => {
                    let delimiter = self.skip_delimiter();
                    let end = range.end;
                    self.begin(range, End::Right, Kind::Group)?;
                    if delimiter.is_none() {
                        self.no_delimiter(self.structure.units.len() - 1, end);
                    }
                }
                r"\right" => {
                    let delimiter = self.skip_delimiter();
                    let end = delimiter.unwrap_or(range.end);
                    let group = self.end(End::Right, start..end);
                    if let (Some(group), None) = (group, delimiter) {
                        self.no_delimiter(group, end);
                    }
                }
                r"\begin" => match self.name() {
                    Some((name, _)) => {
                        self.begin(range, End::Environment(name), Kind::Environment)?;
                    }
                    None => self.stray_name(range),
                },
                r"\end" => match self.name() {
                    Some((name, end)) => {
                        self.end(End::Environment(name), start..end);
                    }
                    None => self.stray_name(range),
                },
                "$" => {
                    let in_group = self.open.iter().rev();
                    let mut in_group = in_group.map(|open| open.end);
                    match in_group.find(|end| matches!(end, End::Dollar | End::Brace)) {
                        Some(End::Dollar) => {
                            self.end(End::Dollar, range);
                        }
                        Some(_) => self.begin(range, End::Dollar, Kind::Group)?,
                        None => self.sign(range, Kind::Sign),
                    }
                }
                "&" | r"\\" | r"\cr" => {
                    if let Some(open) = self.open.last_mut() {
                        open.stop.get_or_insert(start);
                    }
                    self.sign(range, Kind::Stop);
                }
                "[" if self.call().is_some() => match self.bracket() {
                    Some(end) => self.argument(end),
                    None => self.sign(range, Kind::Sign),
                },
                // At the very end: what is inserted after it would join it.
                r"\" => self.stray(range),
                _ if text.starts_with(r"\verb") && !is_closed_verb(text) => self.stray(range),
                "^" | "_" => self.sign(range, Kind::Call(0)),
                _ if command(text).is_some() && !text.starts_with(r"\verb") => {
                    self.sign(range, Kind::Call(0));
                }
                _ => self.sign(range, Kind::Sign),
            }
        }
        let end = self.structure.source.len();
        while let Some(open) = self.open.pop() {
            self.close(&open, end);
        }
        Some(())
    }

    fn call(&mut self) -> &mut Option<usize> {
        match self.open.last_mut() {
            Some(open) => &mut open.call,
            None => &mut self.call,
        }
    }

    fn unit(&mut self, range: Range<usize>, parent: Option<usize>, kind: Kind) -> usize {
        let units = &mut self.structure.units;
        units.push(Unit {
            range,
            parent,
            kind,
            marked: false,
        });
        units.len() - 1
    }

    fn sign(&mut self, range: Range<usize>, kind: Kind) {
        let parent = self.open.last().map(|open| open.unit);
        let unit = self.unit(range, parent, kind);
        *self.call() = matches!(kind, Kind::Call(_)).then_some(unit);
    }

    /// A sign that cannot stand where it stands.
    fn stray(&mut self, range: Range<usize>) {
        self.sign(range.clone(), Kind::Sign);
        if let Some(unit) = self.structure.units.last_mut() {
            unit.marked = true;
        }
        self.structure.edits.push(Edit {
            text: Cow::Owned(red(&self.structure.source[range.clone()])),
            at: range,
            unit: Some(self.structure.units.len() - 1),
            role: Role::Mark,
        });
    }

    /// A `\begin` or `\end` without a whole name after it, as while it is typed.
    fn stray_name(&mut self, mut range: Range<usize>) {
        let is_name = |text: &str| text == "*" || text.bytes().all(|b| b.is_ascii_alphanumeric());
        if self
            .tokens
            .get(self.next)
            .is_some_and(|(text, _)| *text == "{")
        {
            let name = self.tokens[self.next + 1..].iter();
            let len = 1 + name.take_while(|(text, _)| is_name(text)).count();
            self.next += len;
            range.end = self.tokens[self.next - 1].1.end;
        }
        self.stray(range);
    }

    /// One more argument of the open call, which now reaches to `end`.
    fn argument(&mut self, end: usize) {
        if let Some(call) = *self.call() {
            let unit = &mut self.structure.units[call];
            unit.range.end = end;
            if let Kind::Call(groups) = &mut unit.kind {
                *groups += 1;
            }
        }
    }

    fn begin(&mut self, range: Range<usize>, end: End<'a>, kind: Kind) -> Option<()> {
        if self.open.len() == MOST_LEVELS {
            return None;
        }
        if end != End::Brace {
            *self.call() = None;
        }
        let around = self.open.last().map(|open| open.unit);
        let parent = (*self.call()).or(around);
        let unit = self.unit(range, parent, kind);
        self.open.push(Open {
            unit,
            end,
            stop: None,
            call: None,
        });
        Some(())
    }

    /// `range` ends the innermost group with this `end`, and what is open
    /// inside of it. The unit of that group, if there is one.
    fn end(&mut self, end: End<'a>, range: Range<usize>) -> Option<usize> {
        let Some(level) = self.open.iter().rposition(|open| open.end == end) else {
            self.stray(range);
            return None;
        };
        while self.open.len() > level + 1 {
            if let Some(open) = self.open.pop() {
                self.close(&open, range.start);
            }
        }
        let open = self.open.pop()?;
        self.structure.units[open.unit].range.end = range.end;
        self.argument(range.end);
        Some(open.unit)
    }

    /// The `\left` or `\right` of `group` that ends at `at` has no delimiter.
    fn no_delimiter(&mut self, group: usize, at: usize) {
        self.structure.edits.push(Edit {
            at: at..at,
            text: Cow::Borrowed("."),
            unit: Some(group),
            role: Role::Fill,
        });
    }

    /// Closes a group that has no end, at `at` or at the end of its cell.
    fn close(&mut self, open: &Open<'a>, at: usize) {
        let is_cell = !matches!(open.end, End::Environment(_));
        let stop = open.stop.filter(|_| is_cell);
        let end = stop.unwrap_or(at);
        let units = &mut self.structure.units;
        units[open.unit].range.end = end;
        let around = self.open.last().map(|open| open.unit);
        if let Some(stop) = stop {
            // What comes after the stop belongs to the group around.
            for unit in &mut units[open.unit + 1..] {
                if unit.parent == Some(open.unit) && unit.range.start >= stop {
                    unit.parent = around;
                }
            }
            if let Some(outer) = self.open.last_mut() {
                outer.stop = Some(outer.stop.map_or(stop, |other| other.min(stop)));
            }
        }
        let text = match open.end {
            End::Brace => Cow::Borrowed("}"),
            End::Dollar => Cow::Borrowed("$"),
            End::Right => Cow::Borrowed(r"\right."),
            End::Environment(name) => Cow::Owned(format!(r"\end{{{name}}}")),
        };
        let text = match self.comment && end == self.structure.source.len() {
            true => Cow::Owned(format!("\n{text}")),
            false => text,
        };
        self.structure.edits.push(Edit {
            at: end..end,
            text,
            unit: Some(open.unit),
            role: Role::Close,
        });
        self.argument(end);
    }

    /// Passes the delimiter after `\left` or `\right`. Where it ends.
    fn skip_delimiter(&mut self) -> Option<usize> {
        const NOT: [&str; 9] = [
            "{", "}", "&", "$", r"\\", r"\left", r"\right", r"\begin", r"\end",
        ];
        let mut next = self.next;
        if self.tokens.get(next)?.0 == " " {
            next += 1;
        }
        let (text, range) = self.tokens.get(next)?;
        let is_delimiter = !NOT.contains(text) && *text != r"\";
        is_delimiter.then(|| {
            self.next = next + 1;
            range.end
        })
    }

    /// Passes `{name}`. The name, and where the group ends.
    fn name(&mut self) -> Option<(&'a str, usize)> {
        const LONGEST: usize = 40;
        let (open, start) = self.tokens.get(self.next)?;
        if *open != "{" {
            return None;
        }
        let rest = &self.tokens[self.next..];
        let len = rest
            .iter()
            .take(LONGEST)
            .position(|(text, _)| *text == "}")?;
        let end = rest[len].1.clone();
        let name = &self.structure.source[start.end..end.start];
        self.next += len + 1;
        Some((name, end.end))
    }

    /// Passes `…]` after a `[`. Where it ends.
    fn bracket(&mut self) -> Option<usize> {
        let mut level = 0;
        for (index, (text, range)) in self.tokens[self.next..].iter().enumerate().take(BRACKET) {
            match *text {
                "{" => level += 1,
                "}" if level == 0 => return None,
                "}" => level -= 1,
                "]" if level == 0 => {
                    let end = range.end;
                    self.next += index + 1;
                    return Some(end);
                }
                _ => {}
            }
        }
        None
    }
}

/// Whether `\verb|…|` has its second bar.
fn is_closed_verb(text: &str) -> bool {
    let body = text.trim_start_matches(r"\verb");
    let body = body.strip_prefix('*').unwrap_or(body);
    let mut chars = body.chars();
    chars.next().is_some() && chars.next_back() == body.chars().next()
}
