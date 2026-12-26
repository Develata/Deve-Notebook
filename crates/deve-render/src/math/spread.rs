//! Displays whose parts move with the width of the line: the rows of `multline`,
//! the columns of `flalign`, and the texts between rows (`\intertext`).
//!
//! No part changes its shape. So a formula is read and laid out once, to
//! [`Piece`]s, and a line of another width places these anew.
//!
//! The sizes are those of amsmath, mathtools and the class `article` at 10 pt,
//! in em.

use std::ops::Range;

use ratex_layout::{LayoutBox, layout_box::BoxContent};
use ratex_parser::{ParseNode, parse_node::ArrayTag};
use ratex_types::color::Color;

use super::{names::is_label, tree};

/// The least distance of a formula from its number (`\mintagsep`).
const BEFORE_NUMBER: f64 = 0.5;

/// The space before the first row of `multline`, and behind the last one or
/// between it and its number (`\multlinegap`, `\multlinetaggap`).
const MULTLINE_GAP: f64 = 1.0;

/// The least distance of two columns (`\minalignsep`).
const BETWEEN_COLUMNS: f64 = 1.0;

/// From one baseline to the next, or else between two rows that touch each other
/// then (`\baselineskip`, `\lineskip`).
const LEADING: f64 = 1.2;
const BETWEEN_HIGH: f64 = 0.1;

/// Between two words, as RaTeX has it.
const BLANK: f32 = 0.25;

/// What is added between the rows of a display (`\jot`).
const JOT: f64 = 0.3;

/// The style of a node that holds a text between two rows. The space above and
/// below it, in em, follows. No other property has this name.
pub(super) const BETWEEN_ROWS: &str = "--deve-between-rows:";

/// A part of a formula that keeps its shape while the line around it grows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    /// Where its items begin. They end where those of the next one begin.
    pub from: u32,
    pub width: f32,
    pub way: Way,
}

/// How a piece finds its place in a line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Way {
    /// In the middle, or as near to it as what stands beside it at the right end
    /// leaves room.
    Middle { beside: f32 },
    /// Its left edge is at this share of the line, and `shift` beyond.
    At { share: f32, shift: f32 },
    /// At the right end: a column of equation numbers.
    Number,
    /// A word of a text over the whole line, `blank` behind the one before it.
    /// If the line has no room for it, it begins a row, `leading` below.
    Word {
        begins: bool,
        blank: f32,
        leading: f32,
    },
}

/// Where the pieces of a formula stand, beside the place of each.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Extent {
    /// The ends of the pieces that are no numbers.
    pub left: f32,
    pub right: f32,
    /// How much further down the formula reaches than in a line where every text
    /// has one row.
    pub down: f32,
}

/// Adds the place of each piece in a line of `line` em to `out`: its left edge,
/// and how much lower it stands than its items say. O(pieces).
pub(super) fn place(pieces: &[Piece], line: f32, out: &mut Vec<[f32; 2]>) -> Extent {
    let mut extent: Option<Extent> = None;
    let mut down = 0.0;
    // Where the last word ends.
    let mut end = 0.0;
    for piece in pieces {
        let x = match piece.way {
            Way::Middle { beside } => {
                let room = line - piece.width;
                (room / 2.0).min(room - beside).max(0.0)
            }
            Way::At { share, shift } => share * line + shift,
            Way::Number => line - piece.width,
            Way::Word {
                begins,
                blank,
                leading,
            } => {
                let mut x = if begins { 0.0 } else { end + blank };
                if !begins && x + piece.width > line {
                    x = 0.0;
                    down += leading;
                }
                end = x + piece.width;
                x
            }
        };
        out.push([x, down]);
        if piece.way != Way::Number {
            let right = x + piece.width;
            let all = extent.get_or_insert(Extent {
                left: x,
                right,
                down,
            });
            (all.left, all.right) = (all.left.min(x), all.right.max(right));
        }
    }
    Extent {
        down,
        ..extent.unwrap_or_default()
    }
}

/// The environments that need the width of the line for their own rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Wide {
    Multline,
    Align,
    Flalign,
}

/// What of a display depends on the line.
#[derive(Debug, Default)]
pub(super) struct Spread {
    wide: Option<Wide>,
    pub texts: Vec<Text>,
}

/// A text between two rows.
#[derive(Debug)]
pub(super) struct Text {
    /// The row that it stands before.
    before: usize,
    /// Above and below it, beside the distance of two rows.
    gap: f64,
    pub words: Vec<Word>,
}

#[derive(Debug)]
pub(super) struct Word {
    pub node: ParseNode,
    /// Whether a blank stands before it.
    pub blank: bool,
}

impl Spread {
    /// Takes the texts out of an environment that is the whole formula, and gives
    /// `multline` its one number. `wide` is what the formula was written as.
    ///
    /// `None` if there is a wide environment in a place where LaTeX has none. A
    /// text in such a place stays in its row, and [`tree::correct`] finds it.
    pub fn take(nodes: &mut [ParseNode], wide: Option<Wide>, display: bool) -> Option<Self> {
        let mut nodes = nodes.iter_mut();
        let is_aside = |node: &ParseNode| matches!(node, ParseNode::Tag { .. }) || is_label(node);
        let mut next = || nodes.find(|node| !is_aside(node));
        let (first, second) = (next(), next());
        let Some(ParseNode::Array {
            body,
            row_gaps,
            hlines_before_row,
            tags,
            add_jot: Some(true),
            ..
        }) = first.filter(|_| display && second.is_none())
        else {
            return matches!(wide, None | Some(Wide::Align)).then(Self::default);
        };
        if wide == Some(Wide::Multline) {
            if let Some(tags) = tags {
                one_number(tags);
            }
            return Some(Self {
                wide,
                texts: Vec::new(),
            });
        }
        let mut texts = Vec::new();
        // Whether a row is nothing but its text.
        let mut gone = Vec::with_capacity(body.len());
        let mut kept = 0;
        for row in body.iter_mut() {
            let text = take_text(row);
            let is_blank =
                |cell| content(cell).is_none_or(|nodes| nodes.iter().all(tree::is_blank));
            let is_gone = text.is_some() && row.iter_mut().all(is_blank);
            gone.push(is_gone);
            kept += usize::from(!is_gone);
            texts.extend(text.map(|(gap, words)| Text {
                before: kept,
                gap,
                words,
            }));
        }
        for row in (0..gone.len()).filter(|row| gone[*row]) {
            let rules = std::mem::take(&mut hlines_before_row[row]);
            hlines_before_row[row + 1].splice(0..0, rules);
        }
        keep(hlines_before_row, &gone);
        keep(body, &gone);
        keep(row_gaps, &gone);
        if let Some(tags) = tags {
            keep(tags, &gone);
        }
        Some(Self { wide, texts })
    }

    /// Whether all rows have one number, that of the last one.
    pub fn has_one_number(&self) -> bool {
        self.wide == Some(Wide::Multline)
    }

    /// The words of its texts.
    pub fn nodes(&mut self) -> impl Iterator<Item = &mut ParseNode> {
        let words = self.texts.iter_mut().flat_map(|text| &mut text.words);
        words.map(|word| &mut word.node)
    }
}

/// Drops those of the rows that are gone. O(rows).
fn keep<T>(rows: &mut Vec<T>, gone: &[bool]) {
    let mut gone = gone.iter();
    rows.retain(|_| !gone.next().is_some_and(|gone| *gone));
}

/// `multline` has one number, at its last row: that of a `\tag` in any row, or
/// else the next one, unless a row refuses it.
fn one_number(tags: &mut [ArrayTag]) {
    let is_own =
        |tag: &ArrayTag| matches!(tag, ArrayTag::Explicit(signs) if !tree::is_counted(signs));
    let refused = tags.iter().any(|tag| matches!(tag, ArrayTag::Auto(_)));
    let own = tags.iter().position(is_own);
    let Some(last) = tags.len().checked_sub(1) else {
        return;
    };
    let from = own.or((!refused).then_some(last));
    let one = from.map(|row| std::mem::replace(&mut tags[row], ArrayTag::Auto(false)));
    tags.fill(ArrayTag::Auto(false));
    tags[last] = one.unwrap_or(ArrayTag::Auto(false));
}

/// The nodes of a cell.
fn content(cell: &mut ParseNode) -> Option<&mut Vec<ParseNode>> {
    match cell {
        ParseNode::Styling { body, .. } => match body.as_mut_slice() {
            [cell] => content(cell),
            _ => None,
        },
        ParseNode::OrdGroup { body, .. } => Some(body),
        _ => None,
    }
}

/// Takes the text at the end of a row, with its gap.
fn take_text(row: &mut [ParseNode]) -> Option<(f64, Vec<Word>)> {
    let nodes = content(row.last_mut()?)?;
    let ParseNode::Html { attributes, .. } = nodes.last()? else {
        return None;
    };
    let gap = attributes.get("style")?.strip_prefix(BETWEEN_ROWS)?;
    let gap = gap.parse().ok()?;
    let Some(ParseNode::Html { body, .. }) = nodes.pop() else {
        return None;
    };
    Some((gap, body.into_iter().flat_map(words).collect()))
}

/// The words of a text: what stands between two blanks outside of every group. A
/// row may also end beside a Chinese sign.
fn words(text: ParseNode) -> Vec<Word> {
    let ParseNode::Text {
        mode, body, font, ..
    } = text
    else {
        return vec![Word {
            node: text,
            blank: false,
        }];
    };
    let mut words: Vec<Word> = Vec::new();
    let mut blank = false;
    // The last sign of the last word.
    let mut last = None;
    for node in body {
        let sign = match &node {
            ParseNode::TextOrd { text, .. } | ParseNode::SpacingNode { text, .. } => {
                text.chars().next()
            }
            _ => None,
        };
        if sign == Some(' ') {
            blank = true;
            continue;
        }
        match words.last_mut() {
            Some(Word {
                node: ParseNode::Text { body, .. },
                ..
            }) if !blank && !may_break(last, sign) => body.push(node),
            _ => words.push(Word {
                node: ParseNode::Text {
                    mode,
                    body: vec![node],
                    font: font.clone(),
                    loc: None,
                },
                blank: std::mem::take(&mut blank),
            }),
        }
        last = sign;
    }
    // A text begins and ends with a word.
    if let Some(first) = words.first_mut() {
        first.blank = false;
    }
    words
}

/// Whether a row may end between two signs without a blank. `None` is something
/// else, such as a formula.
fn may_break(before: Option<char>, after: Option<char>) -> bool {
    const OPENING: &str = "（《〈「『【〔〖“‘([{";
    const CLOSING: &str = "，。、；：？！）》」』】〕〗”’…—·,.;:?!)]}%";
    let is_wide = |c: char| {
        matches!(c, '\u{2E80}'..='\u{A4CF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FF60}'
            | '\u{20000}'..='\u{3FFFF}')
    };
    (before.is_some_and(is_wide) || after.is_some_and(is_wide))
        && !before.is_some_and(|c| OPENING.contains(c))
        && !after.is_some_and(|c| CLOSING.contains(c))
}

/// A piece before it is drawn.
pub(super) struct Part {
    /// With the places of their baselines.
    pub boxes: Vec<(LayoutBox, [f64; 2])>,
    pub width: f64,
    pub way: Way,
}

impl Part {
    fn new(body: LayoutBox, y: f64, way: Way) -> Self {
        Self {
            width: body.width,
            boxes: vec![(body, [0.0, y])],
            way,
        }
    }
}

/// Takes a laid-out formula apart. `tag` is what a `\tag` outside of every
/// environment says, and `texts` has the boxes of the words of `spread`.
///
/// Returns the parts, and the width of the narrowest line that has room for them.
pub(super) fn take_apart(
    mut body: LayoutBox,
    tag: Option<LayoutBox>,
    spread: &Spread,
    texts: Vec<Vec<LayoutBox>>,
) -> (Vec<Part>, f64) {
    let mut grid = Grid::take(&mut body);
    let numbers = grid.iter().flat_map(|grid| grid.tags.iter().flatten());
    let column = numbers.chain(&tag).map(|tag| tag.width).fold(0.0, f64::max);
    let beside = match column > 0.0 {
        true => column + BEFORE_NUMBER,
        false => 0.0,
    };
    let middle = Way::Middle {
        beside: beside as f32,
    };
    let mut parts = Vec::new();
    let mut least = 0.0f64;
    match &mut grid {
        None => {
            debug_assert!(spread.texts.is_empty(), "a text without rows");
            least = body.width + beside;
            parts.push(Part::new(body, 0.0, middle));
        }
        Some(grid) => {
            let mut texts = spread.texts.iter().zip(texts).peekable();
            let mut above = None;
            let mut row = 0;
            loop {
                while let Some((text, words)) = texts.next_if(|(text, _)| text.before <= row) {
                    let height = words.iter().map(|w| w.height).fold(0.0, f64::max);
                    let depth = words.iter().map(|w| w.depth).fold(0.0, f64::max);
                    let y = below(above, text.gap, height).unwrap_or(0.0);
                    above = Some(Low {
                        y,
                        depth,
                        gap: text.gap,
                    });
                    let leading = apart(depth, height) as f32;
                    for (i, (word, body)) in text.words.iter().zip(words).enumerate() {
                        least = least.max(body.width);
                        let way = Way::Word {
                            begins: i == 0,
                            blank: if word.blank { BLANK } else { 0.0 },
                            leading,
                        };
                        parts.push(Part::new(body, y, way));
                    }
                }
                if row == grid.rows() {
                    break;
                }
                let rows = row..texts.peek().map_or(grid.rows(), |(t, _)| t.before);
                row = rows.end;
                let y = below(above, 0.0, grid.heights[rows.start]);
                let y = y.unwrap_or(grid.heights[rows.start] - grid.offset);
                let baselines = grid.baselines(rows.clone(), y);
                above = baselines.last().map(|y| Low {
                    y: *y,
                    depth: grid.depth(row - 1),
                    gap: 0.0,
                });
                let needs = match spread.wide {
                    Some(Wide::Multline) => grid.multline(&baselines, column, &mut parts),
                    Some(which @ (Wide::Flalign | Wide::Align)) if grid.widths.len() > 2 => {
                        grid.pairs(&rows, y, beside, which == Wide::Align, &mut parts)
                    }
                    _ => {
                        let widths = grid.widths.clone();
                        let part = grid.part(rows.clone(), 0..widths.len(), &widths);
                        let needs = part.width + beside;
                        parts.push(Part::new(part, y, middle));
                        needs
                    }
                };
                least = least.max(needs);
                let numbers = grid.tags[rows].iter_mut().zip(baselines);
                let numbers = numbers.filter_map(|(tag, y)| {
                    let tag = tag.take()?;
                    Some((column - tag.width, tag, y))
                });
                let boxes: Vec<_> = numbers.map(|(x, tag, y)| (tag, [x, y])).collect();
                if !boxes.is_empty() {
                    parts.push(Part {
                        boxes,
                        width: column,
                        way: Way::Number,
                    });
                }
            }
        }
    }
    parts.extend(tag.map(|tag| Part::new(tag, 0.0, Way::Number)));
    (parts, least)
}

/// The end of what is already placed.
#[derive(Clone, Copy)]
struct Low {
    y: f64,
    depth: f64,
    gap: f64,
}

/// The baseline of what comes below `above`, a text or a row beside a text.
fn below(above: Option<Low>, gap: f64, height: f64) -> Option<f64> {
    let above = above?;
    Some(above.y + above.gap + gap + JOT + apart(above.depth, height))
}

/// The distance of two baselines, from the depth of the one above and the height
/// of the one below.
fn apart(depth: f64, height: f64) -> f64 {
    match depth + height > LEADING {
        true => depth + height + BETWEEN_HIGH,
        false => LEADING,
    }
}

/// An array that is the whole formula, in what its parts are made of. A cell and
/// a tag are taken at most once.
struct Grid {
    cells: Vec<Vec<LayoutBox>>,
    tags: Vec<Option<LayoutBox>>,
    /// Of the columns, and what is between them, on their left and right.
    widths: Vec<f64>,
    aligns: Vec<u8>,
    gaps: Box<[f64]>,
    left: f64,
    right: f64,
    /// Of the rows, and what the first one has above the baseline of the array.
    heights: Vec<f64>,
    depths: Vec<f64>,
    offset: f64,
    /// The rules before each column and row, and after the last one.
    upright: Vec<Option<bool>>,
    level: Vec<Vec<bool>>,
    rule: f64,
    between_rules: f64,
    color: Color,
}

impl Grid {
    /// Takes it out of `body`, if it is all of it.
    fn take(body: &mut LayoutBox) -> Option<Self> {
        let array = match &mut body.content {
            BoxContent::HBox(parts) if parts.len() == 1 => &mut parts[0],
            BoxContent::HBox(_) => return None,
            _ => body,
        };
        if !matches!(array.content, BoxContent::Array { .. }) {
            return None;
        }
        let BoxContent::Array {
            cells,
            col_widths,
            col_aligns,
            row_heights,
            row_depths,
            col_gaps,
            offset,
            content_x_offset,
            content_x_end_offset,
            col_separators,
            hlines_before_row,
            rule_thickness,
            double_rule_sep,
            row_tags,
            // Of the tags, which stand elsewhere, and the sum of the widths.
            array_inner_width: _,
            tag_gap_em: _,
            tag_col_width: _,
            tags_left: _,
        } = std::mem::replace(&mut array.content, BoxContent::Empty)
        else {
            return None;
        };
        Some(Self {
            cells,
            tags: row_tags,
            widths: col_widths,
            aligns: col_aligns,
            gaps: col_gaps,
            left: content_x_offset,
            right: content_x_end_offset,
            heights: row_heights,
            depths: row_depths,
            offset,
            upright: col_separators,
            level: hlines_before_row,
            rule: rule_thickness,
            between_rules: double_rule_sep,
            color: array.color,
        })
    }

    fn rows(&self) -> usize {
        self.heights.len()
    }

    /// The baselines of `rows`, of which the first is at `y`.
    fn baselines(&self, rows: Range<usize>, y: f64) -> Vec<f64> {
        let mut top = y - self.heights[rows.start];
        let baselines = rows.map(|row| {
            let baseline = top + self.heights[row];
            top = baseline + self.depths[row];
            baseline
        });
        baselines.collect()
    }

    /// How far a row reaches down, without the space between two rows.
    fn depth(&self, row: usize) -> f64 {
        match row + 1 == self.rows() {
            true => self.depths[row],
            false => self.depths[row] - JOT,
        }
    }

    /// The cells of `rows` in `columns`, which are as wide as `widths` says, with
    /// the baseline of the first row.
    fn part(&mut self, rows: Range<usize>, columns: Range<usize>, widths: &[f64]) -> LayoutBox {
        let is_last = columns.end == self.widths.len();
        let left = if columns.start == 0 { self.left } else { 0.0 };
        let right = if is_last { self.right } else { 0.0 };
        let gaps = &self.gaps[columns.start..columns.end - 1];
        let width = left + widths.iter().chain(gaps).sum::<f64>() + right;
        let heights = self.heights[rows.clone()].to_vec();
        let depths = self.depths[rows.clone()].to_vec();
        let offset = heights[0];
        let height: f64 = heights.iter().chain(&depths).sum();
        // A rule between two parts belongs to the one after it.
        let mut upright = self.upright[columns.start..=columns.end].to_vec();
        if !is_last {
            upright[columns.len()] = None;
        }
        let mut level = self.level[rows.start..=rows.end].to_vec();
        if rows.end != self.rows() {
            level[rows.len()].clear();
        }
        let cells = self.cells[rows.clone()].iter_mut().map(|row| {
            let cells = row[columns.clone()].iter_mut();
            cells
                .map(|cell| std::mem::replace(cell, LayoutBox::new_empty()))
                .collect()
        });
        LayoutBox {
            width,
            height: offset,
            depth: height - offset,
            content: BoxContent::Array {
                cells: cells.collect(),
                col_widths: widths.to_vec(),
                col_aligns: self.aligns[columns].to_vec(),
                row_heights: heights,
                row_depths: depths,
                col_gaps: gaps.into(),
                offset,
                content_x_offset: left,
                content_x_end_offset: right,
                col_separators: upright,
                hlines_before_row: level,
                rule_thickness: self.rule,
                double_rule_sep: self.between_rules,
                array_inner_width: width,
                tag_gap_em: 0.0,
                tag_col_width: 0.0,
                row_tags: rows.map(|_| None).collect(),
                tags_left: false,
            },
            color: self.color,
        }
    }

    /// The first row at the left, the last one at the right, and the others in
    /// the middle. Returns the width that they need. `column` is that of the
    /// number.
    fn multline(&mut self, baselines: &[f64], column: f64, parts: &mut Vec<Part>) -> f64 {
        let mut least = 0.0f64;
        for (row, y) in baselines.iter().enumerate() {
            let widths: Vec<_> = self.cells[row].iter().map(|cell| cell.width).collect();
            let body = self.part(row..row + 1, 0..widths.len(), &widths);
            let (is_first, is_last) = (row == 0, row + 1 == baselines.len());
            let left = if is_first { MULTLINE_GAP } else { 0.0 };
            let right = if is_last { MULTLINE_GAP + column } else { 0.0 };
            least = least.max(left + body.width + right);
            let way = match (is_first, is_last) {
                (true, _) => at(0.0, left),
                (_, true) => at(1.0, -(body.width + right)),
                _ => at(0.5, -body.width / 2.0),
            };
            parts.push(Part::new(body, *y, way));
        }
        least
    }

    /// The columns in pairs, at equal distances. `align` has one more gap
    /// at each end. `beside` is what the numbers take.
    fn pairs(
        &mut self,
        rows: &Range<usize>,
        y: f64,
        beside: f64,
        ends: bool,
        parts: &mut Vec<Part>,
    ) -> f64 {
        let columns = self.widths.len();
        let pairs = (0..columns).step_by(2).map(|first| {
            let columns = first..columns.min(first + 2);
            let widths = self.widths[columns.clone()].to_vec();
            self.part(rows.clone(), columns, &widths)
        });
        let pairs: Vec<_> = pairs.collect();
        let taken = beside + pairs.iter().map(|pair| pair.width).sum::<f64>();
        let end = usize::from(ends);
        let distances = (pairs.len() - 1 + 2 * end) as f64;
        let mut before = 0.0;
        for (i, pair) in pairs.into_iter().enumerate() {
            let share = (i + end) as f64 / distances;
            let way = at(share, before - share * taken);
            before += pair.width;
            parts.push(Part::new(pair, y, way));
        }
        taken + distances * BETWEEN_COLUMNS
    }
}

fn at(share: f64, shift: f64) -> Way {
    Way::At {
        share: share as f32,
        shift: shift as f32,
    }
}
