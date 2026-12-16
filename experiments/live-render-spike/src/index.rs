//! comrak nodes never escape the arena. Keep positions relative to each block.
use crate::{
    layout::Style,
    mapping::{Action, Token},
    math::MathKind,
};
use comrak::{
    Arena, Options,
    nodes::{NodeValue as V, Sourcepos},
};
use std::{ops::Range, time::Instant};
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub raw: String,
    pub tokens: Vec<Token>,
    pub styles: Vec<(Range<usize>, Style)>,
    pub heading: u8,
    pub code: bool,
    pub rows: Vec<Vec<Range<usize>>>,
    pub links: Vec<(Range<usize>, String)>,
    pub context: String,
}
impl Block {
    pub fn size(&self) -> f32 {
        if self.heading == 0 {
            17.
        } else {
            30. - self.heading as f32 * 2.
        }
    }
    pub fn display(&self) -> bool {
        self.tokens
            .iter()
            .any(|t| matches!(t.1, Action::Math(_, MathKind::Display)))
    }
    pub fn source(s: &str) -> Self {
        Self {
            raw: s.into(),
            ..Default::default()
        }
    }
}
pub fn starts(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut v = vec![0];
    for (i, &c) in b.iter().enumerate() {
        if c == b'\n' || (c == b'\r' && b.get(i + 1) != Some(&b'\n')) {
            v.push(i + 1)
        }
    }
    v
}
pub fn checked(raw: &str, lines: &[usize], pos: Sourcepos) -> Option<Range<usize>> {
    let line = |l: usize| lines.get(l.checked_sub(1)?).copied();
    let a = line(pos.start.line)?.checked_add(pos.start.column.checked_sub(1)?)?;
    let b = line(pos.end.line)?.checked_add(pos.end.column)?;
    if a >= b
        || b > lines.get(pos.end.line).copied().unwrap_or(raw.len())
        || a >= lines.get(pos.start.line).copied().unwrap_or(raw.len())
    {
        return None;
    }
    raw.get(a..b).map(|_| a..b)
}
pub fn plain(raw: &str) -> Vec<(usize, Block)> {
    let lines = starts(raw);
    lines
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            (
                a,
                Block::source(&raw[a..lines.get(i + 1).copied().unwrap_or(raw.len())]),
            )
        })
        .collect()
}
pub fn parse(raw: &str, deadline: Option<Instant>) -> Option<Vec<(usize, Block)>> {
    let mut opts = Options::default();
    let e = &mut opts.extension;
    e.table = true;
    e.math_dollars = true;
    e.math_code = true;
    e.math_latex = true;
    e.math_dollars_block = false;
    e.strikethrough = true;
    e.tasklist = true;
    e.autolink = true;
    e.footnotes = true;
    opts.parse.leave_footnote_definitions = true;
    let arena = Arena::new();
    let root = comrak::try_parse_document(&arena, raw, &opts, &|| {
        deadline.is_some_and(|d| Instant::now() >= d)
    })
    .ok()?;
    let lines = starts(raw);
    let mut result = vec![];
    let mut next = 0;
    let end = |i| lines.get(i).copied().unwrap_or(raw.len());
    for node in root.descendants() {
        let data = node.data();
        if !matches!(
            data.value,
            V::Paragraph | V::Heading(_) | V::Table(_) | V::CodeBlock(_) | V::HtmlBlock(_)
        ) {
            continue;
        }
        let p = data.sourcepos;
        let first = p.start.line.saturating_sub(1);
        if first < next || first >= lines.len() || p.end.line <= first || p.end.line > lines.len() {
            continue;
        }
        while next < first {
            result.push((end(next), Block::source(&raw[end(next)..end(next + 1)])));
            next += 1;
        }
        let base = end(first);
        next = p.end.line;
        let text = &raw[base..end(next)];
        let trim = text.trim_end_matches(['\r', '\n']);
        let mut b = Block::source(text);
        for parent in node.ancestors().skip(1) {
            match &parent.data().value {
                V::List(l) | V::Item(l) => b.context.push_str(&format!("{l:?}")),
                V::BlockQuote => b.context.push('>'),
                _ => {}
            }
        }
        if let Some(r) = checked(raw, &lines, p)
            && r.start > base
            && !b.context.is_empty()
        {
            let prefix = &raw[base..r.start];
            b.tokens.push(Token(
                0..prefix.len(),
                Action::Decode(if prefix.contains('>') {
                    "│ ".into()
                } else if prefix.chars().any(|c| c.is_ascii_digit()) {
                    prefix.into()
                } else {
                    "• ".into()
                }),
            ));
        }
        match &data.value {
            V::Heading(h) => {
                b.heading = h.level;
                let a = trim.len() - trim.trim_start_matches(['#', ' ', '\t']).len();
                if a > 0 {
                    b.tokens.push(Token(0..a, Action::Hide))
                }
                if h.setext
                    && let Some(i) = trim.rfind(['\n', '\r'])
                {
                    b.tokens.push(Token(i..trim.len(), Action::Hide))
                }
            }
            V::CodeBlock(code) => {
                if code.info.split_whitespace().next() == Some("math") {
                    b.tokens.push(Token(
                        0..trim.len(),
                        Action::Math(code.literal.trim().into(), MathKind::Display),
                    ));
                } else {
                    b.code = true;
                    b.styles.push((0..trim.len(), Style::Code));
                    if code.fenced
                        && let Some(i) = trim.find(['\r', '\n'])
                    {
                        b.tokens.push(Token(0..i, Action::Hide));
                        if let Some(j) = trim.rfind(['\r', '\n'])
                            && j > i
                            && trim[j + 1..]
                                .trim_start()
                                .starts_with(code.fence_char as char)
                        {
                            b.tokens.push(Token(j..trim.len(), Action::Hide))
                        }
                    }
                }
            }
            _ => {}
        }
        for child in node.descendants().skip(1) {
            let d = child.data();
            let Some(r) = checked(raw, &lines, d.sourcepos) else {
                continue;
            };
            if r.start < base || r.end > end(next) {
                continue;
            }
            let r = r.start - base..r.end - base;
            let s = &text[r.clone()];
            match &d.value {
                V::TableRow(_) => b.rows.push(vec![]),
                V::TableCell => {
                    if let Some(row) = b.rows.last_mut() {
                        row.push(r)
                    }
                }
                V::Strong(_) | V::Emph(_) | V::Strikethrough(_) | V::Code(_) => {
                    let (n, style) = match &d.value {
                        V::Emph(_) => (1, Style::Italic),
                        V::Code(c) => (c.num_backticks, Style::Code),
                        _ => (2, Style::Bold),
                    };
                    if s.len() >= 2 * n
                        && s.is_char_boundary(n)
                        && s.is_char_boundary(s.len() - n)
                        && s.starts_with(['*', '_', '~', '`'])
                        && s[..n] == s[s.len() - n..]
                    {
                        b.tokens.push(Token(r.start..r.start + n, Action::Hide));
                        b.tokens.push(Token(r.end - n..r.end, Action::Hide));
                    }
                    b.styles.push((r, style));
                }
                V::Link(link) => {
                    b.links.push((r.clone(), link.url.clone()));
                    if s.starts_with('[')
                        && let Some(j) = s.find(']')
                    {
                        b.tokens.push(Token(r.start..r.start + 1, Action::Hide));
                        b.tokens.push(Token(r.start + j..r.end, Action::Hide))
                    }
                    b.styles.push((r, Style::Link))
                }
                V::Math(m) => {
                    let k = if m.display_math || s.starts_with("\\[") {
                        MathKind::Display
                    } else {
                        MathKind::Inline
                    };
                    if s.starts_with('$')
                        && !s.starts_with("$$")
                        && !s.starts_with("$`")
                        && (s[1..].starts_with(char::is_whitespace)
                            || s.strip_suffix('$')
                                .is_none_or(|a| a.ends_with(char::is_whitespace))
                            || text[r.end..].starts_with(|c: char| c.is_ascii_digit()))
                    {
                        continue;
                    }
                    if s.starts_with(['$', '\\']) && s.ends_with(['$', ')', ']']) {
                        b.tokens
                            .push(Token(r, Action::Math(m.literal.trim().into(), k)))
                    }
                }
                V::HtmlInline(_) | V::HtmlBlock(_)
                    if s.starts_with("<!--") && s.ends_with("-->") =>
                {
                    b.tokens.push(Token(r, Action::Hide))
                }
                V::Text(t) if (s.contains('&') || s.contains('\\')) && t.as_ref() != s => {
                    b.tokens.push(Token(r, Action::Decode(t.to_string())))
                }
                _ => {}
            }
        }
        b.tokens.sort_by_key(|t| t.0.start);
        result.push((base, b));
    }
    while next < lines.len() {
        result.push((end(next), Block::source(&raw[end(next)..end(next + 1)])));
        next += 1
    }
    Some(result)
}
