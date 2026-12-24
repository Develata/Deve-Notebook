//! Reads the inlines of a paragraph, a heading or a cell by the rules of the
//! dialect.
//!
//! **Why there is one.** comrak accepts two things that ADR 0022 §4 refuses,
//! and misses the end of a comment, and it cannot be told. What follows then
//! reads differently, up to the end of the block. No copy of the text can be
//! shown to comrak that leads to the right reading and changes nothing else:
//! every byte may also be a part of a label, a target, code or TeX. So where
//! one of these is met ([`dialect`](super::dialect)), the block is read here
//! instead, from left to right, by the rules of the ADR. Everywhere else
//! comrak's reading stands.
//!
//! **Why it can be trusted.** With [`Rules::Comrak`] it must read every text as
//! comrak does, except for the ends that comrak misses; those are held against
//! a direct search. With [`Rules::Dialect`] it must differ from comrak only
//! where comrak is overruled. These are properties in `tests/readers.rs` and
//! `tests/dialect.rs`.
//!
//! **Origin.** The algorithm is the one of the CommonMark appendix, with the
//! limits and choices of comrak 1.4.0 (`src/parser/inlines.rs`,
//! `src/parser/autolink.rs`; BSD-2-Clause, `licenses/LICENSE-comrak`),
//! restricted to the constructs of the dialect. It keeps ranges instead of a
//! tree.
//!
//! **Cost.** O(n) steps for a content of n bytes, and O(m log m) for its m
//! marks. `steps` counts the bytes that scans look at. Not in it is what
//! [`Tables`] asks comrak: once for a new entity or a new character beside a
//! delimiter, about at most 40 bytes each time.
//!
//! **One difference that stays.** Both readers may expand references to as many
//! bytes as the document has, each on its own account. So a document whose
//! definitions are used that much can show links in a block read here that
//! comrak would not have expanded any more.

use std::{collections::HashMap, ops::Range};

use comrak::{Node, nodes::NodeValue};

use super::{
    content::Content,
    entity::{self, Tables},
    model::Break,
    scan::{self, End, Scan},
};

/// Longer runs of backticks open no code.
const LONGEST_TICKS: usize = 80;
/// Longer labels in brackets are no labels.
const LONGEST_LABEL: usize = 1000;
/// References are expanded to as many bytes as the document has, and to these
/// at least.
const REFERENCES: usize = 100_000;

/// Whose rules decide where a formula and an extended autolink may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Rules {
    Dialect,
    #[cfg(test)]
    Comrak,
}

/// What labels stand for.
#[derive(Debug, Default)]
pub(crate) struct References {
    /// Target and title of a link, by its folded label.
    links: HashMap<String, (String, String)>,
    /// Footnotes by their folded label: the label with single spaces.
    notes: HashMap<String, String>,
    /// Bytes of targets and titles that may still be expanded.
    left: usize,
}

impl References {
    /// The definitions of a document of `len` bytes. The first one of a label
    /// counts.
    pub fn of(root: Node<'_>, len: usize) -> Self {
        let mut found = Self {
            left: len.max(REFERENCES),
            ..Self::default()
        };
        for node in root.descendants() {
            match &node.data().value {
                NodeValue::LinkReferenceDefinition(link) => {
                    (found.links)
                        .entry(link.normalized_label.clone())
                        .or_insert_with(|| (link.url.clone(), link.title.clone()));
                }
                NodeValue::FootnoteDefinition(note) => {
                    let (label, folded) = entity::label(&note.name);
                    found.notes.entry(folded).or_insert(label);
                }
                _ => {}
            }
        }
        found
    }

    fn link(&mut self, label: &str) -> Option<(String, String)> {
        let (url, title) = self.links.get(&entity::label(label).1)?;
        self.left = self.left.checked_sub(url.len() + title.len())?;
        Some((url.clone(), title.clone()))
    }
}

/// What a stretch of content is. Ranges are bytes of the content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Piece {
    /// Displayed as it is.
    Text,
    /// The character after a backslash.
    Escaped,
    /// Displayed as what it stands for.
    Entity,
    /// The text of an extended autolink, displayed as it is.
    Address,
    Break(Break),
    /// Code between so many backticks.
    Code(usize),
    /// A formula between delimiters of so many bytes. `code` if they have
    /// backticks.
    Math {
        display: bool,
        delimiter: usize,
        code: bool,
    },
    Html,
    /// `[^label]`.
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Token {
    pub start: usize,
    pub end: usize,
    pub piece: Piece,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Construct {
    Emph,
    Strong,
    Strike,
    Code,
    Html,
    Link { url: String, title: String },
    Image { url: String, title: String },
}

/// A construct from its first byte to its last one.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub start: usize,
    pub end: usize,
    pub construct: Construct,
}

/// What a content says. What is in no token is syntax.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    /// In order. A token without bytes has been used up.
    pub tokens: Vec<Token>,
    /// They nest; an outer one comes before those in it.
    pub marks: Vec<Mark>,
    /// The folded labels of the footnotes it refers to, in order.
    pub notes: Vec<String>,
    pub steps: usize,
}

/// Reads `content`.
pub(crate) fn read(
    content: &Content,
    references: &mut References,
    tables: &mut Tables,
    rules: Rules,
) -> Reading {
    let mut reader = Reader {
        text: &content.text,
        references,
        tables,
        rules,
        at: 0,
        out: Reading::default(),
        brackets: Vec::new(),
        dead: 0,
        runs: Vec::new(),
        last: None,
        ticks: [0; LONGEST_TICKS + 1],
        ticks_known: false,
        missing: [usize::MAX; 6],
        address: 0..0,
    };
    while reader.at < content.text.len() {
        reader.next();
    }
    reader.pair(0);
    reader.out.marks.sort_by_key(outer_first);
    reader.mail();
    let mut out = reader.out;
    for token in &out.tokens {
        if token.piece == Piece::Note {
            let label = &content.text[token.start + 2..token.end - 1];
            out.notes.push(entity::label(label).1);
        }
    }
    out
}

fn outer_first(mark: &Mark) -> (usize, std::cmp::Reverse<usize>) {
    (mark.start, std::cmp::Reverse(mark.end))
}

/// The label of a footnote reference: folded, and as its definition has it.
pub(crate) fn note<'a>(references: &'a References, reference: &str) -> Option<(&'a str, &'a str)> {
    let folded = entity::label(reference).1;
    let (folded, label) = references.notes.get_key_value(&folded)?;
    Some((folded, label))
}

/// A `[` or `![` that may still open a link.
struct Bracket {
    token: usize,
    /// Where the text after it starts.
    inner: usize,
    image: bool,
    /// Another one was opened after it.
    followed: bool,
    /// Marks that were there before it.
    marks: usize,
}

/// A run of `*`, `_` or `~`. The runs form a list, from which one can be taken
/// at any place.
struct Run {
    token: usize,
    /// Its end when it was read.
    end: usize,
    length: usize,
    byte: u8,
    opens: bool,
    closes: bool,
    before: Option<usize>,
    after: Option<usize>,
}

/// Constructs whose end may be missing. Once it is, no later one has it.
#[derive(Clone, Copy)]
enum Open {
    Comment,
    Data,
    Declaration,
    Instruction,
    Paren,
    Square,
}

struct Reader<'a> {
    text: &'a str,
    references: &'a mut References,
    tables: &'a mut Tables,
    rules: Rules,
    at: usize,
    out: Reading,
    brackets: Vec<Bracket>,
    /// So many brackets from the first on open no link: there is one in them.
    dead: usize,
    runs: Vec<Run>,
    last: Option<usize>,
    /// The last place at which a run of so many backticks was seen.
    ticks: [usize; LONGEST_TICKS + 1],
    /// The backticks have been scanned to the end.
    ticks_known: bool,
    /// From where on the end of an [`Open`] is missing.
    missing: [usize; 6],
    /// The stretch without blanks around the last address.
    address: Range<usize>,
}

impl<'a> Reader<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.text.as_bytes()
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.bytes().get(at).copied()
    }

    fn push(&mut self, start: usize, end: usize, piece: Piece) {
        self.out.tokens.push(Token { start, end, piece });
        self.at = end;
    }

    fn mark(&mut self, start: usize, end: usize, construct: Construct) {
        self.out.marks.push(Mark {
            start,
            end,
            construct,
        });
    }

    fn next(&mut self) {
        let at = self.at;
        match self.bytes()[at] {
            b'\n' => {
                let hard = at > 1 && &self.bytes()[at - 2..at] == b"  ";
                let (start, kind) = if hard {
                    (at - 2, Break::Hard)
                } else {
                    (at, Break::Soft)
                };
                self.line_end(start, at + 1, kind);
            }
            b'`' => self.code(),
            b'\\' => self.backslash(),
            b'&' => {
                let entity = self.tables.decode(&self.text[at..]).map(|(len, _)| len);
                match entity {
                    Some(len) => self.push(at, at + len, Piece::Entity),
                    None => self.push(at, at + 1, Piece::Text),
                }
            }
            b'<' => self.angle(),
            b'*' | b'_' | b'~' => self.run(),
            b'$' => self.dollars(),
            b'!' if self.byte(at + 1) == Some(b'[') && self.byte(at + 2) != Some(b'^') => {
                self.bracket(at + 2, true);
            }
            b'[' => self.bracket(at + 1, false),
            b']' => self.close(),
            b':' if self.url() => {}
            b'w' if self.www() => {}
            _ => {
                let mut end = at + 1;
                while end < self.text.len() && !self.is_special(end) {
                    end += 1;
                }
                let mut shown = end;
                if self.byte(end) == Some(b'\n') {
                    while shown > at && scan::is_blank(self.bytes()[shown - 1]) {
                        shown -= 1;
                    }
                }
                self.push(at, shown, Piece::Text);
                self.at = end;
            }
        }
    }

    /// Whether something else than text can start at `at`.
    fn is_special(&self, at: usize) -> bool {
        match self.bytes()[at] {
            b'\n' | b'`' | b'\\' | b'&' | b'<' | b'*' | b'_' | b'~' | b'$' | b'!' | b'[' | b']' => {
                true
            }
            b':' => self.bytes()[at..].starts_with(b"://"),
            b'w' => self.bytes()[at..].starts_with(b"www."),
            _ => false,
        }
    }

    fn line_end(&mut self, start: usize, end: usize, kind: Break) {
        self.push(start, end, Piece::Break(kind));
        while matches!(self.byte(self.at), Some(b' ' | b'\t')) {
            self.at += 1;
        }
    }

    fn backslash(&mut self) {
        let at = self.at;
        match self.byte(at + 1) {
            Some(open @ (b'(' | b'[')) if self.latex(at, open) => {}
            Some(b) if b.is_ascii_punctuation() => self.push(at + 1, at + 2, Piece::Escaped),
            Some(b'\n') => self.line_end(at, at + 2, Break::Hard),
            _ => self.push(at, at + 1, Piece::Text),
        }
    }

    /// Looks for the end of a construct at `at`, unless it is known to be
    /// missing.
    fn ending(
        &mut self,
        open: Open,
        at: usize,
        end: impl FnOnce(&mut Scan<'a>) -> End,
    ) -> Option<usize> {
        if at >= self.missing[open as usize] {
            return None;
        }
        match self.scan(at, end) {
            End::At(len) => Some(at + len),
            End::Missing => {
                self.missing[open as usize] = at;
                None
            }
            End::None => None,
        }
    }

    /// Asks a question about the bytes from `at` on, and counts what it takes.
    fn scan<T>(&mut self, at: usize, question: impl FnOnce(&mut Scan<'a>) -> T) -> T {
        let mut scan = Scan::new(&self.bytes()[at..]);
        let answer = question(&mut scan);
        self.out.steps += scan.steps;
        answer
    }

    // ---- Code and formulas ----

    fn count(&self, at: usize, of: u8) -> usize {
        self.bytes()[at..].iter().take_while(|b| **b == of).count()
    }

    fn code(&mut self) {
        let start = self.at;
        let ticks = self.count(start, b'`');
        match self.closing_ticks(start + ticks, ticks) {
            Some(end) => {
                self.push(start, end, Piece::Code(ticks));
                self.mark(start, end, Construct::Code);
            }
            None => self.push(start, start + ticks, Piece::Text),
        }
    }

    /// The end of the next run of exactly `ticks` backticks.
    fn closing_ticks(&mut self, from: usize, ticks: usize) -> Option<usize> {
        if ticks > LONGEST_TICKS || (self.ticks_known && self.ticks[ticks] <= from) {
            return None;
        }
        let mut at = from;
        while let Some(i) = self.bytes()[at..].iter().position(|b| *b == b'`') {
            let run = self.count(at + i, b'`');
            self.out.steps += i + run;
            at += i;
            if run <= LONGEST_TICKS {
                self.ticks[run] = at;
            }
            at += run;
            if run == ticks {
                return Some(at);
            }
        }
        self.out.steps += self.text.len() - at;
        self.ticks_known = true;
        None
    }

    fn latex(&mut self, start: usize, open: u8) -> bool {
        let (close, kind) = match open {
            b'(' => (b')', Open::Paren),
            _ => (b']', Open::Square),
        };
        let inner = start + 2;
        let leading = self.count(inner, b'\\');
        let after = inner + leading;
        let end = if leading % 2 == 1 && self.byte(after) == Some(close) {
            Some(after + 1)
        } else {
            self.ending(kind, after, |s| s.latex(close))
        };
        let Some(end) = end.filter(|end| *end > inner + 2) else {
            return false;
        };
        let math = Piece::Math {
            display: open == b'[',
            delimiter: 2,
            code: false,
        };
        self.push(start, end, math);
        true
    }

    fn dollars(&mut self) {
        let start = self.at;
        let open = self.count(start, b'$');
        if open == 1 && self.byte(start + 1) == Some(b'`') {
            let ticks = self.count(start + 1, b'`');
            let end = self.closing_ticks(start + 1 + ticks, ticks);
            match end.filter(|end| self.byte(*end) == Some(b'$')) {
                Some(end) => {
                    let math = Piece::Math {
                        display: false,
                        delimiter: ticks + 1,
                        code: true,
                    };
                    self.push(start, end + 1, math);
                }
                None => self.push(start, start + 1, Piece::Text),
            }
            return;
        }
        match self.closing_dollars(start + open, open) {
            Some(end) if end > start + 2 * open => {
                let math = Piece::Math {
                    display: open == 2,
                    delimiter: open,
                    code: false,
                };
                self.push(start, end, math);
            }
            _ => self.push(start, start + open, Piece::Text),
        }
    }

    /// The end of the formula whose content starts at `from`.
    fn closing_dollars(&mut self, from: usize, open: usize) -> Option<usize> {
        if open > 2 || (open == 1 && self.is_blank_at(from)) {
            return None;
        }
        let mut at = from;
        let end = loop {
            let Some(i) = self.bytes()[at..]
                .iter()
                .position(|b| matches!(b, b'$' | b'\\'))
            else {
                break None;
            };
            at += i;
            if self.bytes()[at] == b'\\' {
                // In TeX a backslash takes the next character with it.
                at = (at + 2).min(self.text.len());
                continue;
            }
            if open == 1 {
                let closes = !self.is_blank_before(at)
                    && !self.byte(at + 1).is_some_and(|b| b.is_ascii_digit());
                break closes.then_some(at + 1);
            }
            let run = self.count(at, b'$').min(2);
            at += run;
            if run == 2 {
                break Some(at);
            }
        };
        self.out.steps += end.unwrap_or(at) - from;
        end
    }

    /// ADR 0022 §4: Unicode whitespace. comrak tests ASCII blanks only.
    fn is_blank_at(&self, at: usize) -> bool {
        let next = self.text[at..].chars().next();
        next.is_some_and(|c| self.is_blank(c))
    }

    fn is_blank_before(&self, at: usize) -> bool {
        let last = self.text[..at].chars().next_back();
        last.is_some_and(|c| self.is_blank(c))
    }

    fn is_blank(&self, c: char) -> bool {
        match self.rules {
            Rules::Dialect => c.is_whitespace(),
            #[cfg(test)]
            Rules::Comrak => u8::try_from(c).is_ok_and(scan::is_blank),
        }
    }

    // ---- Angle brackets ----

    fn angle(&mut self) {
        let start = self.at;
        let inner = start + 1;
        let address = self.scan(inner, |s| {
            let uri = s.uri().map(|len| (len, ""));
            uri.or_else(|| Some((s.email()?, "mailto:")))
        });
        if let Some((len, scheme)) = address {
            let end = inner + len;
            let shown = self.tables.plain(&self.text[inner..end - 1], false);
            let url = format!("{scheme}{shown}");
            self.linked(inner, end - 1);
            self.at = end;
            let title = String::new();
            self.mark(start, end, Construct::Link { url, title });
            return;
        }
        let end = match &self.bytes()[inner..] {
            // As in cmark, no other `<!` is looked at after an open comment.
            [b'!', ..] if inner + 3 >= self.missing[Open::Comment as usize] => None,
            [b'!', b'-', b'-', b'>', ..] => Some(inner + 4),
            [b'!', b'-', b'-', b'-', b'>', ..] => Some(inner + 5),
            [b'!', b'-', b'-', ..] => self.ending(Open::Comment, inner + 3, Scan::comment),
            [b'!', b'[', ..] => self.ending(Open::Data, inner + 2, Scan::cdata),
            [b'!', ..] => self.ending(Open::Declaration, inner + 1, Scan::declaration),
            [b'?', ..] => self.ending(Open::Instruction, inner + 1, Scan::instruction),
            _ => self.scan(inner, Scan::tag).map(|len| inner + len),
        };
        match end {
            Some(end) => {
                self.push(start, end, Piece::Html);
                self.mark(start, end, Construct::Html);
            }
            None => self.push(start, start + 1, Piece::Text),
        }
    }

    /// The text of an address in angle brackets: entities count, nothing else.
    fn linked(&mut self, start: usize, end: usize) {
        self.at = start;
        while self.at < end {
            let at = self.at;
            let rest = &self.text[at..end];
            if rest.starts_with('&')
                && let Some((len, _)) = self.tables.decode(rest)
            {
                self.push(at, at + len, Piece::Entity);
                continue;
            }
            let next = rest.match_indices('&').find(|(i, _)| *i > 0);
            let len = next.map_or(rest.len(), |(i, _)| i);
            self.push(at, at + len, Piece::Address);
        }
    }

    // ---- Brackets ----

    fn bracket(&mut self, inner: usize, image: bool) {
        if let Some(last) = self.brackets.last_mut() {
            last.followed = true;
        }
        self.brackets.push(Bracket {
            token: self.out.tokens.len(),
            inner,
            image,
            followed: false,
            marks: self.out.marks.len(),
        });
        self.push(self.at, inner, Piece::Text);
    }

    fn pop(&mut self) -> Option<Bracket> {
        let bracket = self.brackets.pop();
        self.dead = self.dead.min(self.brackets.len());
        bracket
    }

    fn close(&mut self) {
        let end = self.at;
        let after = end + 1;
        let dead = self.brackets.len() <= self.dead;
        let Some(bracket) = self.pop().filter(|b| b.image || !dead) else {
            return self.push(end, after, Piece::Text);
        };
        if let Some((url, title, end)) = self.target(after) {
            return self.link(&bracket, url, title, end);
        }
        let (label, next) = match self.label(after) {
            Some((label, next)) => (Some(label), next),
            None => (None, after),
        };
        let own = bracket.inner..end;
        let label = match label {
            Some(label) if !label.is_empty() || bracket.followed => Some(label),
            _ if !bracket.followed => Some(own.clone()),
            _ => None,
        };
        // A text with a bracket in it is no label, so no byte is looked up
        // twice.
        self.out.steps += label.as_ref().map_or(0, ExactSizeIterator::len);
        if let Some((url, title)) = label.and_then(|l| self.references.link(&self.text[l])) {
            return self.link(&bracket, url, title, next);
        }
        if !bracket.followed
            && let Some(label) = self.text[own].strip_prefix('^')
            && note(self.references, label).is_some()
        {
            let start = self.out.tokens[bracket.token].start;
            self.out.tokens.truncate(bracket.token);
            self.out.marks.truncate(bracket.marks);
            self.drop_runs(bracket.inner);
            self.push(start, after, Piece::Note);
            return;
        }
        self.push(end, after, Piece::Text);
    }

    /// `(target "title")` at `at`: target, title, and the end.
    fn target(&mut self, at: usize) -> Option<(String, String, usize)> {
        if self.byte(at) != Some(b'(') {
            return None;
        }
        // The address, the title with its quotes, and the `)`.
        let (url, title, end) = self.scan(at, |s| {
            let url = 1 + s.spaces(1);
            let (url, after) = s.destination(url)?;
            let title = after + s.spaces(after);
            let quoted = if title > after { s.title(title) } else { 0 };
            let end = title + quoted;
            Some((url, title..end, end + s.spaces(end)))
        })?;
        let end = at + end;
        if self.byte(end) != Some(b')') {
            return None;
        }
        let blank = [' ', '\t', '\n', '\r'];
        let url = self.text[at + url.start..at + url.end].trim_matches(blank);
        let url = self.tables.plain(url, true);
        let title = match title.len() {
            0 => String::new(),
            _ => (self.tables).plain(&self.text[at + title.start + 1..at + title.end - 1], true),
        };
        Some((url, title, end + 1))
    }

    /// `[label]` at `at`: the label without the blanks around it, and the end.
    fn label(&mut self, at: usize) -> Option<(Range<usize>, usize)> {
        let s = self.text.as_bytes();
        if s.get(at) != Some(&b'[') {
            return None;
        }
        let start = at + 1;
        let mut end = start;
        loop {
            self.out.steps += 1;
            if end > start + LONGEST_LABEL {
                return None;
            }
            match s.get(end)? {
                b']' => break,
                b'[' => return None,
                b'\\' if s.get(end + 1).is_some_and(u8::is_ascii_punctuation) => end += 2,
                _ => end += 1,
            }
        }
        let blank = [' ', '\t', '\n', '\r'];
        let label = &self.text[start..end];
        let from = end - label.trim_start_matches(blank).len();
        let label = self.text[from..end].trim_end_matches(blank);
        Some((from..from + label.len(), end + 1))
    }

    fn link(&mut self, bracket: &Bracket, url: String, title: String, end: usize) {
        let token = &mut self.out.tokens[bracket.token];
        let start = token.start;
        token.end = start;
        let construct = if bracket.image {
            Construct::Image { url, title }
        } else {
            Construct::Link { url, title }
        };
        self.mark(start, end, construct);
        self.pair(bracket.inner);
        if !bracket.image {
            self.dead = self.brackets.len();
        }
        self.at = end;
    }

    // ---- Emphasis ----

    fn run(&mut self) {
        let start = self.at;
        let byte = self.bytes()[start];
        let length = self.count(start, byte);
        let end = start + length;
        // Tildes are looked through, so that `*~a~*` is emphasis.
        let before = self.bytes()[..start].iter().rev();
        let skipped = before.take_while(|b| **b == b'~').count();
        let before = self.text[..start - skipped].chars().next_back();
        let tildes = self.count(end, b'~');
        let after = self.text[end + tildes..].chars().next();
        self.out.steps += length + skipped + tildes;
        let mut kind = |c: Option<char>| {
            // NUL is displayed as U+FFFD, which is a symbol.
            let c = c.map_or('\n', |c| if c == '\0' { '\u{fffd}' } else { c });
            (c.is_whitespace(), self.tables.is_punctuation(c))
        };
        let (blank_before, mark_before) = kind(before);
        let (blank_after, mark_after) = kind(after);
        let left = !blank_after && (!mark_after || blank_before || mark_before);
        let right = !blank_before && (!mark_before || blank_after || mark_after);
        let (opens, closes) = match byte {
            b'_' => (
                left && (!right || mark_before),
                right && (!left || mark_after),
            ),
            _ => (left, right),
        };
        let token = self.out.tokens.len();
        self.push(start, end, Piece::Text);
        if (opens || closes) && (byte != b'~' || length <= 2) {
            let own = self.runs.len();
            self.runs.push(Run {
                token,
                end,
                length,
                byte,
                opens,
                closes,
                before: self.last,
                after: None,
            });
            if let Some(last) = self.last {
                self.runs[last].after = Some(own);
            }
            self.last = Some(own);
        }
    }

    fn drop_run(&mut self, run: usize) {
        let Run { before, after, .. } = self.runs[run];
        match after {
            Some(after) => self.runs[after].before = before,
            None => self.last = before,
        }
        if let Some(before) = before {
            self.runs[before].after = after;
        }
    }

    /// Drops the runs that end at `bottom` or after it.
    fn drop_runs(&mut self, bottom: usize) {
        while let Some(last) = self.last.filter(|r| self.runs[*r].end >= bottom) {
            self.drop_run(last);
        }
    }

    /// Finds the pairs among the runs that end at `bottom` or after it, and
    /// drops the runs. The appendix of CommonMark explains it.
    fn pair(&mut self, bottom: usize) {
        // Below these nothing opens for a closer of that kind.
        let mut bottoms = [bottom; 18];
        let mut closer = None;
        let mut candidate = self.last;
        while let Some(run) = candidate.filter(|r| self.runs[*r].end >= bottom) {
            closer = candidate;
            candidate = self.runs[run].before;
            self.out.steps += 1;
        }
        while let Some(c) = closer {
            self.out.steps += 1;
            let run = &self.runs[c];
            if !run.closes {
                closer = run.after;
                continue;
            }
            let base = match run.byte {
                b'~' => 0,
                b'_' => 6,
                _ => 12,
            };
            let kind = base + usize::from(run.opens) * 3 + run.length % 3;
            let mut opener = run.before;
            while let Some(o) = opener.filter(|o| self.runs[*o].end >= bottoms[kind]) {
                self.out.steps += 1;
                let (open, close) = (&self.runs[o], &self.runs[c]);
                let odd = (close.opens || open.closes)
                    && (open.length + close.length) % 3 == 0
                    && open.length % 3 != 0;
                if open.opens && open.byte == close.byte && !odd {
                    break;
                }
                opener = open.before;
            }
            match opener.filter(|o| self.runs[*o].end >= bottoms[kind]) {
                Some(o) => closer = self.wrap(o, c),
                None => {
                    let run = &self.runs[c];
                    closer = run.after;
                    bottoms[kind] = run.end;
                    if !run.opens {
                        self.drop_run(c);
                    }
                }
            }
        }
        self.drop_runs(bottom);
    }

    /// Makes a pair of two runs. Returns the next one that may close.
    fn wrap(&mut self, opener: usize, closer: usize) -> Option<usize> {
        let (o, c) = (self.runs[opener].token, self.runs[closer].token);
        let left = self.out.tokens[o].end - self.out.tokens[o].start;
        let right = self.out.tokens[c].end - self.out.tokens[c].start;
        let used = left.min(right).min(2);
        let strike = self.runs[opener].byte == b'~';
        let paired = !strike || (left == right && left == used);
        if !paired {
            let next = self.runs[closer].after;
            let mut run = closer;
            while run != opener {
                let before = self.runs[run].before;
                self.drop_run(run);
                run = before.expect("the opener is before the closer");
            }
            self.drop_run(opener);
            return next;
        }
        self.out.tokens[o].end -= used;
        self.out.tokens[c].start += used;
        let construct = match used {
            _ if strike => Construct::Strike,
            1 => Construct::Emph,
            _ => Construct::Strong,
        };
        self.mark(self.out.tokens[o].end, self.out.tokens[c].start, construct);
        while let Some(between) = self.runs[closer].before.filter(|r| *r != opener) {
            self.drop_run(between);
        }
        if left == used {
            self.drop_run(opener);
        }
        if right == used {
            let next = self.runs[closer].after;
            self.drop_run(closer);
            return next;
        }
        Some(closer)
    }

    // ---- Extended autolinks ----

    /// ADR 0022 §4: a line start, whitespace, `*`, `_`, `~` or `(` is before an
    /// extended autolink. comrak does not look there.
    fn may_start(&self, at: usize) -> bool {
        match self.rules {
            Rules::Dialect => self.text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || "*_~(".contains(c)),
            #[cfg(test)]
            Rules::Comrak => true,
        }
    }

    /// `scheme://address`, read from its `:` on.
    fn url(&mut self) -> bool {
        let at = self.at;
        if !self.brackets.is_empty() || !self.bytes()[at..].starts_with(b"://") {
            return false;
        }
        let letters = self.bytes()[..at].iter().rev();
        let scheme = letters.take_while(|b| b.is_ascii_alphabetic()).count();
        self.out.steps += scheme;
        let start = at - scheme;
        let known = |s: &&str| self.text[start..at].eq_ignore_ascii_case(s);
        let first = self.text[at + 3..].chars().next();
        if !["http", "https", "ftp"].iter().any(known)
            || !first.is_some_and(|c| self.is_host(c))
            || !self.may_start(start)
            || !self.is_domain(at + 3, true)
        {
            return false;
        }
        let end = self.address_end(at, 3);
        // The scheme has been read as text.
        while let Some(last) = self.out.tokens.last_mut()
            && last.end > start
        {
            if last.start < start {
                last.end = start;
            } else {
                self.out.tokens.pop();
            }
        }
        self.address(start, end, "");
        true
    }

    fn www(&mut self) -> bool {
        let at = self.at;
        if !self.brackets.is_empty() || !self.bytes()[at..].starts_with(b"www.") {
            return false;
        }
        let before = at.checked_sub(1).map(|i| self.bytes()[i]);
        if before.is_some_and(|b| !scan::is_blank(b) && !b"*_~([".contains(&b))
            || !self.may_start(at)
            || !self.is_domain(at + 4, false)
        {
            return false;
        }
        let end = self.address_end(at, 4);
        self.address(at, end, "http://");
        true
    }

    fn address(&mut self, start: usize, end: usize, scheme: &str) {
        self.push(start, end, Piece::Address);
        let url = format!("{scheme}{}", &self.text[start..end]);
        let title = String::new();
        self.mark(start, end, Construct::Link { url, title });
    }

    fn is_host(&mut self, c: char) -> bool {
        !c.is_whitespace() && !self.tables.is_punctuation(c)
    }

    /// Whether a domain starts at `at`. `short` if it needs no dot.
    fn is_domain(&mut self, at: usize, short: bool) -> bool {
        let text = self.text;
        let rest = &text[at..];
        let len = rest
            .char_indices()
            .find(|(i, c)| {
                !(matches!(c, '_' | '.' | '-')
                    || (*c == '\\' && i + 1 < rest.len())
                    || self.is_host(*c))
            })
            .map_or(rest.len(), |(i, _)| i);
        self.out.steps += len;
        let host = &rest[..len];
        let valid = valid_domain(host, short);
        let stripped = host.trim_end_matches(['.', '_']);
        if stripped.len() == host.len() {
            return valid;
        }
        let other = valid_domain(stripped, short);
        if valid != other && self.ends_after(at + len) {
            other
        } else {
            valid
        }
    }

    /// Whether nothing but what is cut off an address follows at `at`.
    fn ends_after(&mut self, mut at: usize) -> bool {
        loop {
            self.out.steps += 1;
            match self.byte(at) {
                None | Some(b'<') => return true,
                Some(b) if scan::is_blank(b) => return true,
                Some(b) if is_trailing(b) || matches!(b, b';' | b')') => at += 1,
                Some(b'&') => {
                    let name = self.bytes()[at + 1..].iter();
                    let len = name.take_while(|b| b.is_ascii_alphabetic()).count();
                    if len == 0 || self.byte(at + 1 + len) != Some(b';') {
                        return false;
                    }
                    at += len + 2;
                }
                _ => return false,
            }
        }
    }

    /// Where the address at `at` ends, whose first `sure` bytes are certain.
    fn address_end(&mut self, at: usize, sure: usize) -> usize {
        if !self.address.contains(&at) {
            let rest = &self.text.as_bytes()[at + sure..];
            let len = rest.iter().position(|b| scan::is_blank(*b));
            let len = sure + len.unwrap_or(rest.len());
            self.out.steps += len;
            self.address = at..at + len;
        }
        let stretch = &self.text.as_bytes()[at..self.address.end];
        let len = without_trailing(stretch);
        self.out.steps += len;
        at + len
    }

    /// Finds e-mail addresses in the text that is left, one stretch without
    /// syntax after the other.
    fn mail(&mut self) {
        if !self.text.contains('@') {
            return;
        }
        let tokens = std::mem::take(&mut self.out.tokens);
        let marks = std::mem::take(&mut self.out.marks);
        let mut found = Vec::new();
        let mut stretch: Vec<Token> = Vec::new();
        // The end of the last link or image so far.
        let mut linked = 0;
        let mut next = marks.iter().peekable();
        for token in tokens.iter().filter(|t| t.start < t.end) {
            while let Some(mark) = next.next_if(|m| m.start <= token.start) {
                if let Construct::Link { .. } | Construct::Image { .. } = mark.construct {
                    linked = linked.max(mark.end);
                }
            }
            let plain = matches!(token.piece, Piece::Text | Piece::Entity) && token.start >= linked;
            if !plain || stretch.last().is_some_and(|l| l.end != token.start) {
                found.append(&mut self.mail_in(&stretch));
                stretch.clear();
            }
            if plain {
                stretch.push(*token);
            }
        }
        found.append(&mut self.mail_in(&stretch));
        self.out.marks = marks;
        if found.is_empty() {
            self.out.tokens = tokens;
            return;
        }
        // An address lies in one text or in several that touch.
        let mut next = 0;
        for token in tokens {
            let mut start = token.start;
            while let Some((range, _)) = found.get(next)
                && range.start < token.end
            {
                if start < range.start {
                    self.push(start, range.start, token.piece);
                }
                if token.start <= range.start {
                    self.push(range.start, range.end, Piece::Address);
                }
                start = range.end;
                if token.end < range.end {
                    break;
                }
                next += 1;
            }
            if start < token.end {
                self.push(start, token.end, token.piece);
            }
        }
        for (range, url) in found {
            let title = String::new();
            self.mark(range.start, range.end, Construct::Link { url, title });
        }
        self.out.marks.sort_by_key(outer_first);
    }

    /// The addresses in neighbouring pieces of text, with their targets.
    fn mail_in(&mut self, stretch: &[Token]) -> Vec<(Range<usize>, String)> {
        let mut found = Vec::new();
        let mut text = String::new();
        // Where each piece starts in `text`.
        let mut starts = Vec::with_capacity(stretch.len());
        for token in stretch {
            starts.push(text.len());
            let raw = &self.text[token.start..token.end];
            match token.piece {
                Piece::Entity => {
                    let decoded = self.tables.decode(raw);
                    text.push_str(decoded.map_or(raw, |(_, value)| value));
                }
                _ => text.push_str(raw),
            }
        }
        self.out.steps += text.len();
        let place = |at: usize| {
            let i = starts.partition_point(|s| *s <= at) - 1;
            (i, stretch[i].start + (at - starts[i]))
        };
        let (mut from, mut depth, mut at) = (0, 0, 0);
        while let Some(i) = text[at..].find(['@', '[', ']']) {
            at += i + 1;
            match text.as_bytes()[at - 1] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ if depth > 0 => {}
                _ => {
                    let around = address(&text, from, at - 1, &mut self.out.steps);
                    let Some((start, end, url)) = around else {
                        continue;
                    };
                    let after = end;
                    let ((first, start), (last, end)) = (place(start), place(end - 1));
                    if stretch[first..=last].iter().any(|t| t.piece != Piece::Text) {
                        continue;
                    }
                    if self.may_start(start) {
                        found.push((start..end + 1, url));
                    }
                    // What follows is a text of its own, link or not.
                    (at, from, depth) = (after, after, 0);
                }
            }
        }
        found
    }
}

/// The e-mail address around the `@` at `at`, not before `from`: its range and
/// its target. Bytes looked at are added to `steps`.
fn address(
    text: &str,
    from: usize,
    at: usize,
    steps: &mut usize,
) -> Option<(usize, usize, String)> {
    let s = text.as_bytes();
    let (mut start, mut scheme, mut slashes) = (at, false, false);
    while start > from {
        let b = s[start - 1];
        if b.is_ascii_alphanumeric() || b".+-_".contains(&b) {
            start -= 1;
            continue;
        }
        let letters = s[from..start - 1].iter().rev();
        let letters = letters.take_while(|b| b.is_ascii_alphabetic()).count();
        let word = &s[start - 1 - letters..start - 1];
        if b != b':' || !matches!(word, b"mailto" | b"xmpp") {
            break;
        }
        scheme = true;
        slashes |= word == b"xmpp";
        start -= 1;
    }
    *steps += at - start + 1;
    if start == at {
        return None;
    }
    let mut end = at + 1;
    let mut dots = 0;
    while let Some(b) = s.get(end) {
        *steps += 1;
        match b {
            b'@' => return None,
            b'.' if s.get(end + 1).is_some_and(u8::is_ascii_alphanumeric) => dots += 1,
            b'/' if slashes => {}
            b'-' | b'_' => {}
            b if b.is_ascii_alphanumeric() => {}
            _ => break,
        }
        end += 1;
    }
    let last = s[end - 1];
    if end < at + 2 || dots == 0 || !(last.is_ascii_alphabetic() || last == b'.') {
        return None;
    }
    let end = at + without_trailing(&s[at..end]);
    let mail = &text[start..end];
    let url = if scheme {
        mail.to_owned()
    } else {
        format!("mailto:{mail}")
    };
    Some((start, end, url))
}

fn valid_domain(host: &str, short: bool) -> bool {
    let labels: Vec<&str> = host.rsplit('.').take(12).collect();
    let marked = |label: Option<&&str>| label.is_some_and(|l| l.contains('_'));
    labels.len() > 11
        || (!marked(labels.first()) && !marked(labels.get(1)) && (short || labels.len() > 1))
}

/// What an address does not end in.
fn is_trailing(b: u8) -> bool {
    b"?!.,:*_~'\"".contains(&b)
}

/// How long the address at the start of `s` is: to a `<`, and without the
/// punctuation of the sentence around it.
fn without_trailing(s: &[u8]) -> usize {
    let mut end = s.iter().position(|b| *b == b'<').unwrap_or(s.len());
    let count = |of: u8| s[..end].iter().filter(|b| **b == of).count();
    let (opened, mut closed) = (count(b'('), count(b')'));
    while end > 0 {
        match s[end - 1] {
            b if is_trailing(b) => end -= 1,
            b';' => {
                let letters = s[..end - 1].iter().rev();
                let letters = letters.take_while(|b| b.is_ascii_alphabetic()).count();
                let amp = end - 1 - letters;
                if letters > 0 && s[..amp].ends_with(b"&") {
                    end = amp - 1;
                } else {
                    end -= 1;
                }
            }
            b')' if closed > opened => {
                closed -= 1;
                end -= 1;
            }
            _ => {
                // U+2069, which ends a stretch of another direction.
                if s[..end].ends_with("\u{2069}".as_bytes()) {
                    end -= 3;
                }
                break;
            }
        }
    }
    end
}
