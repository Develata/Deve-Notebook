//! Reads a formula, or as much of it as can be read (D84).
//!
//! RaTeX stops at the first error. So a formula with an error is read again
//! with one repair more, each time: what is open is closed, an unknown command
//! draws its own name, a missing argument is empty, and what still cannot be
//! read stands there as its source, in the colour of errors. The number of
//! readings is bounded by [`MOST_PARSES`]. The text of the document is never
//! changed; the repairs live in a copy.

use std::collections::BTreeSet;

use ratex_parser::{ParseError, ParseNode, Parser};

use super::{
    macros,
    structure::{Edit, Role, Structure},
    tree,
};

/// How often one formula is parsed at most.
pub(crate) const MOST_PARSES: u32 = 16;

/// RaTeX says nothing if the end of a cell was read as an argument.
const SWALLOWED: &str = "The end of a cell is no argument";

/// Blanks before the text. A macro of RaTeX is shorter, and what this crate
/// makes itself stands at 0, so an error at a place below comes from the body of
/// a macro and says nothing about the source.
const PAD: usize = 4096;

pub(crate) struct Reading {
    pub nodes: Vec<ParseNode>,
    /// Whether something had to be repaired, or is only near to what LaTeX
    /// draws.
    pub marked: bool,
    /// How many equation numbers were taken.
    pub counted: u32,
}

/// What a reading took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Effort {
    pub parses: u32,
    /// See [`Structure::looks`].
    pub looks: u64,
}

/// Reads `source` after `definitions`, with equation numbers after `taken`.
///
/// Returns nothing if nothing of the formula can be read.
pub(crate) fn read(definitions: &str, source: &str, taken: u32) -> (Option<Reading>, Effort) {
    let mut reader = Reader {
        definitions,
        source,
        taken,
        unknown: BTreeSet::new(),
        effort: Effort::default(),
    };
    // RaTeX draws nothing for a `\verb` without its end, and reports nothing.
    if !source.contains(r"\verb") {
        match reader.parse(source) {
            Ok(reading) => return (Some(reading), reader.effort),
            Err(Trouble { fatal: true, .. }) => return (None, reader.effort),
            Err(_) => {}
        }
    }
    let reading = reader.repair();
    (reading, reader.effort)
}

/// Whether `definitions` define things and leave a formula after them as it is.
///
/// A command that draws a sign stands behind them. One that is not finished,
/// such as `\let\a=`, takes it, and others draw something or change it.
pub(crate) fn check(definitions: &str) -> Result<(), String> {
    let mut reader = Reader {
        definitions,
        source: "",
        taken: 0,
        unknown: BTreeSet::new(),
        effort: Effort::default(),
    };
    let Reading { nodes, marked, .. } = reader
        .parse(macros::PROBE)
        .map_err(|trouble| trouble.message)?;
    match nodes.as_slice() {
        [ParseNode::MathOrd { text, .. }] if text == "x" && !marked => Ok(()),
        _ => Err("the definitions are not finished, or contain text".to_owned()),
    }
}

struct Reader<'a> {
    definitions: &'a str,
    source: &'a str,
    taken: u32,
    /// Commands that draw their own name.
    unknown: BTreeSet<String>,
    effort: Effort,
}

struct Trouble {
    message: String,
    /// Where in the text that was parsed.
    at: Option<usize>,
    /// Repairs do not help.
    fatal: bool,
}

impl Trouble {
    fn new(error: ParseError, before: usize) -> Self {
        let limit = ["Recursion limit", "Too many expansions", "resource limit"];
        Self {
            fatal: limit.iter().any(|limit| error.message.contains(limit)),
            at: error.loc.and_then(|loc| loc.start.checked_sub(before)),
            message: error.message,
        }
    }
}

impl Reader<'_> {
    fn parse(&mut self, text: &str) -> Result<Reading, Trouble> {
        self.effort.parses += 1;
        let mut input = String::with_capacity(PAD + self.definitions.len() + 1 + text.len());
        input.extend(std::iter::repeat_n(' ', PAD));
        input += self.definitions;
        if !self.definitions.is_empty() {
            input.push('\n');
        }
        let before = input.len();
        input += text;
        let mut parser = Parser::new(&input);
        macros::install(&mut parser.gullet);
        for name in &self.unknown {
            macros::unknown(&mut parser.gullet, name);
        }
        let taken = self.taken as usize;
        parser.equation_counter = taken;
        // Macros of the formula are local to it, so the mark is read from
        // outside of its group.
        let mut nodes = parser
            .parse()
            .map_err(|error| Trouble::new(error, before))?;
        if tree::swallows_cell(&mut nodes) {
            return Err(Trouble {
                message: SWALLOWED.to_owned(),
                at: None,
                fatal: false,
            });
        }
        Ok(Reading {
            nodes,
            marked: macros::marked(&parser.gullet),
            counted: u32::try_from(parser.equation_counter.saturating_sub(taken)).unwrap_or(0),
        })
    }

    fn repair(&mut self) -> Option<Reading> {
        let mut structure = Structure::of(self.source)?;
        let reading = self.repaired(&mut structure);
        self.effort.looks += structure.looks();
        reading
    }

    fn repaired(&mut self, structure: &mut Structure<'_>) -> Option<Reading> {
        let source = self.source;
        while self.effort.parses < MOST_PARSES {
            let text = structure.text(source.len());
            let trouble = match self.parse(&text) {
                Ok(mut reading) => {
                    reading.marked |= !structure.is_whole() || !self.unknown.is_empty();
                    return Some(reading);
                }
                Err(trouble) => trouble,
            };
            if trouble.fatal || !self.step(structure, &trouble) {
                return None;
            }
        }
        None
    }

    /// Makes one repair. Whether it could.
    ///
    /// Every step adds a name to `unknown`, adds one of at most three fillers
    /// of a place, or marks a unit that was not marked, so none is repeated.
    fn step(&mut self, structure: &mut Structure<'_>, trouble: &Trouble) -> bool {
        let message = trouble.message.as_str();
        if let Some(name) = message.strip_prefix("Undefined control sequence: ") {
            return self.add_unknown(structure, name);
        }
        if message == SWALLOWED && structure.fill_cells() {
            return true;
        }
        let place = trouble.at.map(|at| structure.place(at));
        // A place that is none would be a fault of this crate or of RaTeX, and
        // no reason to stop.
        let place = place.filter(|(at, _)| structure.source().is_char_boundary(*at));
        let here = place.map(|(at, edit)| (at, edit.unwrap_or_else(|| structure.after_ends(at))));
        // What stands where an argument is missing: the end of a cell or a group.
        let is_missing = message.starts_with("Got function")
            || (message.starts_with("Expected 'EOF'")
                && place.is_some_and(|(at, edit)| edit.is_none() && structure.follows_call(at)));
        // Its place is the end of the text, whatever the cause.
        let is_at_end = message == "Unexpected end of input in a macro argument";
        let filler = match message {
            _ if message.starts_with("Expected group as argument to '") => {
                let command = message.split('\'').nth(1).unwrap_or_default();
                structure.stop_after(command).map(|here| (here, "{}"))
            }
            _ if is_missing || is_at_end || message == "Extra }" => here.map(|here| (here, "{}")),
            _ if message.starts_with("Expected delimiter")
                || message.starts_with("Invalid delimiter") =>
            {
                here.map(|here| (here, "."))
            }
            _ => None,
        };
        if let Some((here, text)) = filler
            && structure.fill(here, text)
        {
            return true;
        }
        let unit = match place.filter(|_| !is_at_end) {
            Some((at, Some(edit))) => structure.beyond(edit).or_else(|| structure.smallest(at)),
            Some((at, None)) => structure.smallest(at),
            None => match message.strip_prefix("No such environment: ") {
                Some(name) => structure.environment(name),
                None => None,
            }
            .or_else(|| self.culprit(structure, message)),
        };
        let Some(unit) = unit else {
            return false;
        };
        structure.mark(unit)
            || structure
                .wider(unit)
                .is_some_and(|unit| structure.mark(unit))
    }

    /// Marks `name`, and with it every command of the source that RaTeX does
    /// not know, which saves a reading for each.
    fn add_unknown(&mut self, structure: &Structure<'_>, name: &str) -> bool {
        let mut known = Parser::new("");
        macros::install(&mut known.gullet);
        let names = structure.commands().filter(|name| {
            // Known inside of an environment only.
            *name != r"\cr" && !known.gullet.is_defined(name)
        });
        let before = self.unknown.len();
        self.unknown.extend(names.chain([name]).map(str::to_owned));
        self.unknown.len() > before
    }

    /// The unit at the top level that causes `message`, which came without a
    /// place: the last one of the shortest beginning that fails in the same
    /// way.
    fn culprit(&mut self, structure: &Structure<'_>, message: &str) -> Option<usize> {
        let top = structure.top();
        // The first `fails` units fail with the message, the first `reads` do
        // not.
        let (mut reads, mut fails) = (0, top.len());
        while reads + 1 < fails && self.effort.parses < MOST_PARSES {
            let middle = usize::midpoint(reads, fails);
            let text = structure.text(structure.range(top[middle - 1]).end);
            match self.parse(&text) {
                Err(trouble) if trouble.message == message => fails = middle,
                _ => reads = middle,
            }
        }
        top.get(fails.checked_sub(1)?).copied()
    }
}

impl<'a> Structure<'a> {
    /// The source up to `end`, with the repairs that belong to it.
    fn text(&self, end: usize) -> String {
        let mut text = String::with_capacity(end + 64);
        let mut from = 0;
        for edit in self.edits_before(end) {
            text += &self.source()[from..edit.at.start];
            text += &edit.text;
            from = edit.at.end;
        }
        text += &self.source()[from..end];
        text
    }

    /// The place in the source of a place in the whole text, and the repair
    /// that stands there.
    fn place(&self, at: usize) -> (usize, Option<usize>) {
        let (mut text, mut from) = (0, 0);
        self.look(self.edits().len());
        for (index, edit) in self.edits().iter().enumerate() {
            let kept = edit.at.start - from;
            if at < text + kept {
                break;
            }
            text += kept;
            from = edit.at.start;
            if at < text + edit.text.len() {
                return (from, Some(index));
            }
            text += edit.text.len();
            from = edit.at.end;
        }
        (
            (from + at.saturating_sub(text)).min(self.source().len()),
            None,
        )
    }

    /// The unit to give up when the repair `edit` did not help.
    fn beyond(&mut self, edit: usize) -> Option<usize> {
        let Edit { unit, role, .. } = self.edits()[edit];
        match role {
            Role::Mark => self.wider(unit?),
            Role::Close | Role::Fill => unit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No text is known that leads to a wrong place. If there is one, the
    /// formula has a wrong repair and nothing worse.
    #[test]
    fn a_wrong_place_does_no_harm() {
        let source = r"中{\sqrt 中\left";
        for message in [
            "Extra }",
            "Got function",
            "Expected 'EOF'",
            "Expected delimiter",
            "Anything else",
        ] {
            for at in 0..100 {
                let mut reader = Reader {
                    definitions: "",
                    source,
                    taken: 0,
                    unknown: BTreeSet::new(),
                    effort: Effort::default(),
                };
                let mut structure = Structure::of(source).unwrap();
                let trouble = Trouble {
                    message: message.to_owned(),
                    at: Some(at),
                    fatal: false,
                };
                while reader.step(&mut structure, &trouble) {
                    structure.text(source.len());
                }
            }
        }
    }
}
