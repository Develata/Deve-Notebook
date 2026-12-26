//! Corrections of a parsed formula, where RaTeX reads it rightly and would draw
//! it wrongly.
//!
//! **Cost.** A font walks what is inside it, so a node is visited once for every
//! font around it, and RaTeX reads no more than 32 levels.

use ratex_font::{FontId, get_char_metrics, get_symbol};
use ratex_parser::{
    Mode, ParseNode,
    parse_node::{ArrayTag, AtomFamily, Measurement, ProofBranch},
};
use ratex_types::color::Color;

use super::{
    formula::{ERROR, LINK, is_reserved, region},
    spread::BETWEEN_ROWS,
};

#[derive(Default)]
pub(crate) struct Corrected {
    /// With fewer than two stretchy arrows no pair can need side bearings.
    pub arrows: usize,
    /// A smash can put ink outside the line that owns it.
    pub smashed: bool,
    /// Whether something can only be marked as wrong.
    pub wrong: bool,
    /// The targets of the links, by the number of their [`region`].
    pub targets: Vec<String>,
}

/// Corrects `nodes`.
///
/// - `\mathop{…}` takes its limits above and below in display style.
/// - A colour that does not exist becomes the colour of errors.
/// - A font reaches everything inside it, as in LaTeX, and the operators inside
///   keep their space. So does one alone in `\boldsymbol`.
/// - A link is in the colour of links, and has a rectangle around it that names
///   its target. RaTeX would draw it blue and lose the target.
/// - `\pmb` is bold, and one inside of another adds nothing. Otherwise every
///   level would draw three times as much.
/// - A text between two rows that is still here is where LaTeX has none.
pub(crate) fn correct<'a>(nodes: impl IntoIterator<Item = &'a mut ParseNode>) -> Corrected {
    let mut result = Corrected::default();
    for node in nodes {
        let wrong = correct_node(node, false, &mut result);
        result.wrong |= wrong;
    }
    result
}

/// Gives the rows that have a number by themselves those after `taken`, or none
/// if that is not known, and says how many there are.
///
/// RaTeX has written numbers there, but it also counts the rows with a `\tag`,
/// which LaTeX does not.
pub(crate) fn number(nodes: &mut [ParseNode], taken: Option<u32>) -> u32 {
    let mut count = 0;
    for node in nodes {
        number_node(node, taken, &mut count);
    }
    count
}

fn number_node(node: &mut ParseNode, taken: Option<u32>, count: &mut u32) {
    children(node, &mut |child, _| number_node(child, taken, count));
    let ParseNode::Array {
        tags: Some(tags), ..
    } = node
    else {
        return;
    };
    for tag in tags {
        if matches!(tag, ArrayTag::Explicit(signs) if is_counted(signs)) {
            *count = count.saturating_add(1);
            *tag = match taken {
                Some(taken) => {
                    let number = format!("({})", taken.saturating_add(*count));
                    ArrayTag::Explicit(number.chars().map(letter).collect())
                }
                None => ArrayTag::Auto(false),
            };
        }
    }
}

/// Takes every number and `\tag` out of environments. Whether there was one.
pub(super) fn drop_numbers(nodes: &mut [ParseNode]) -> bool {
    let mut found = false;
    for node in nodes {
        drop_node(node, &mut found);
    }
    found
}

fn drop_node(node: &mut ParseNode, found: &mut bool) {
    children(node, &mut |child, _| drop_node(child, found));
    if let ParseNode::Array { tags, .. } = node {
        *found |= tags.take().is_some();
    }
}

/// Whether RaTeX wrote this number, and not a `\tag`.
pub(super) fn is_counted(signs: &[ParseNode]) -> bool {
    // Behind the bracket stands a sign for formulas. A tag is read as text.
    signs.len() > 2 && matches!(signs[1], ParseNode::MathOrd { loc: None, .. })
}

fn letter(c: char) -> ParseNode {
    ParseNode::MathOrd {
        mode: Mode::Math,
        text: c.to_string(),
        loc: None,
    }
}

fn correct_node(node: &mut ParseNode, in_pmb: bool, result: &mut Corrected) -> bool {
    result.smashed |= matches!(node, ParseNode::Smash { .. });
    let mut wrong = false;
    let is_pmb = matches!(node, ParseNode::Pmb { .. });
    if let ParseNode::MClass { mclass, body, .. } = node
        && let [ParseNode::Font { font, body, .. }] = body.as_slice()
        && Font::named(font) == Some(Font::Bold)
        && let Some(family) = only_atom(body)
    {
        class_of(family).clone_into(mclass);
    }
    // The inner nodes first: what a font adds is not to be corrected again.
    children(node, &mut |child, _| {
        wrong |= correct_node(child, in_pmb || is_pmb, result);
    });
    match node {
        ParseNode::Op {
            limits,
            always_handle_sup_sub,
            suppress_base_shift,
            symbol: false,
            body: Some(body),
            ..
        } => {
            if always_handle_sup_sub.is_none() {
                *limits = true;
            }
            // TeX centres a single sign on the axis, and nothing else.
            if !matches!(body.as_slice(), [sign] if is_sign(sign)) {
                *suppress_base_shift = Some(true);
            }
        }
        // RaTeX draws the first character of every name here.
        ParseNode::OperatorName { body, .. } => {
            for sign in body.iter_mut().filter(|node| is_sign(node)) {
                let (ParseNode::MathOrd { text, .. } | ParseNode::TextOrd { text, .. }) = &sign
                else {
                    continue;
                };
                if !(text.len() == 1 && text.is_ascii()) {
                    *sign = font("mathrm", std::mem::replace(sign, blank()));
                }
            }
        }
        ParseNode::XArrow { .. } => result.arrows += 1,
        ParseNode::Color { color, .. } => wrong |= correct_color(color),
        ParseNode::Enclose {
            background_color,
            border_color,
            ..
        } => {
            for color in [background_color, border_color].into_iter().flatten() {
                wrong |= correct_color(color);
            }
        }
        ParseNode::Html { attributes, .. } => {
            if let Some(style) = attributes.get_mut("style") {
                wrong |= style.starts_with(BETWEEN_ROWS);
                let is_free = |part: &&str| {
                    let value = part.split_once(':').map(|(_, value)| value.trim());
                    !value.and_then(Color::parse).is_some_and(is_reserved)
                };
                *style = style
                    .split(';')
                    .filter(is_free)
                    .collect::<Vec<_>>()
                    .join(";");
            }
        }
        ParseNode::Href { href, body, .. } => {
            let style = format!("background-color:{}", region(result.targets.len()));
            result.targets.push(std::mem::take(href));
            let body = ParseNode::Color {
                mode: Mode::Math,
                color: LINK.to_owned(),
                body: std::mem::take(body),
                loc: None,
            };
            // The colour makes it an ordinary sign to its neighbours.
            *node = ParseNode::Html {
                mode: Mode::Math,
                attributes: [("style".to_owned(), style)].into(),
                body: vec![body],
                loc: None,
            };
        }
        ParseNode::Pmb { mclass, body, .. } => {
            let body = group(std::mem::take(body));
            *node = match in_pmb {
                true => body,
                false => thick(mclass, body),
            };
        }
        ParseNode::Font { font, body, .. } => {
            if let Some(font) = Font::named(font).filter(|font| !is_word(body, *font == Font::Bold))
            {
                font.push(body);
                let body = std::mem::replace(&mut **body, blank());
                *node = body;
            }
        }
        _ => {}
    }
    wrong
}

fn correct_color(color: &mut String) -> bool {
    let read = Color::parse(color);
    if read.is_none() {
        ERROR.clone_into(color);
    } else if color != ERROR && read.is_some_and(is_reserved) {
        // Nearly transparent, and quite so from here on.
        "#00000000".clone_into(color);
    }
    read.is_none()
}

/// Whether it is a group without content.
pub(super) fn is_blank(node: &ParseNode) -> bool {
    matches!(node, ParseNode::OrdGroup { body, .. } if body.is_empty())
}

/// A node that draws nothing.
pub(super) fn blank() -> ParseNode {
    group(Vec::new())
}

fn group(body: Vec<ParseNode>) -> ParseNode {
    ParseNode::OrdGroup {
        mode: Mode::Math,
        body,
        semisimple: None,
        loc: None,
    }
}

/// The class of the operator that is all of `node`.
fn only_atom(node: &ParseNode) -> Option<AtomFamily> {
    match node {
        ParseNode::Atom { family, .. } => Some(*family),
        ParseNode::OrdGroup { body, .. } => match body.as_slice() {
            [node] => only_atom(node),
            _ => None,
        },
        _ => None,
    }
}

/// Whether the end of a cell or of a row was read as an argument: RaTeX takes
/// the `&` of `\sqrt&` and the `\\` of `\frac{a}\\`, and TeX refuses them.
pub(crate) fn swallows_cell(nodes: &mut [ParseNode]) -> bool {
    nodes.iter_mut().any(|node| swallows(node, false))
}

fn swallows(node: &mut ParseNode, is_argument: bool) -> bool {
    match node {
        ParseNode::MathOrd { text, .. } | ParseNode::TextOrd { text, .. } => text == "&",
        ParseNode::Cr { .. } => is_argument,
        // An address may hold a `&`.
        ParseNode::Href { href, body, .. } if is_address(href, body) => false,
        _ => {
            let mut found = false;
            children(node, &mut |child, is_argument| {
                found = found || swallows(child, is_argument);
            });
            found
        }
    }
}

/// Whether `body` is what `\url` makes of `href`: its characters, as text.
fn is_address(href: &str, body: &[ParseNode]) -> bool {
    let [ParseNode::Text { body, .. }] = body else {
        return false;
    };
    let mut href = href.chars();
    body.iter().all(|node| match (node, href.next()) {
        (ParseNode::TextOrd { text, .. }, Some(c)) => text.chars().eq([c]),
        _ => false,
    })
}

fn is_sign(node: &ParseNode) -> bool {
    matches!(
        node,
        ParseNode::MathOrd { .. } | ParseNode::TextOrd { .. } | ParseNode::Atom { .. }
    )
}

/// Whether RaTeX sets the whole of `node` in one font by itself: letters and
/// digits, without operators.
///
/// `\boldsymbol` gives them the bold italic digits, where LaTeX has upright
/// ones, so there a digit is no part of a word.
fn is_word(node: &ParseNode, is_bold: bool) -> bool {
    match node {
        ParseNode::MathOrd { .. } | ParseNode::SpacingNode { .. } => true,
        ParseNode::TextOrd { text, .. } => text.len() == 1 && !is_bold,
        ParseNode::OrdGroup { body, .. } => body.iter().all(|node| is_word(node, is_bold)),
        _ => false,
    }
}

/// A font command, by what it does to the signs inside it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Font {
    /// `\boldsymbol` and `\bm`: every sign, if there is a bold one.
    Bold,
    /// The others: letters and digits only.
    Letters(&'static str),
}

impl Font {
    /// `None` for the fonts of `\text`, which RaTeX handles.
    fn named(name: &str) -> Option<Self> {
        const LETTERS: [&str; 9] = [
            "mathrm", "mathbf", "mathit", "mathsf", "mathtt", "mathcal", "mathfrak", "mathscr",
            "mathbb",
        ];
        let name = name.trim_start_matches('\\');
        if matches!(name, "boldsymbol" | "bm") {
            return Some(Self::Bold);
        }
        LETTERS
            .into_iter()
            .find(|font| *font == name || font.strip_prefix("math") == Some(name))
            .map(Self::Letters)
    }

    /// Sets the signs of `node` in this font.
    fn push(self, node: &mut ParseNode) {
        match node {
            _ if is_sign(node) => self.push_sign(node),
            // An inner `\boldsymbol` did it. Once more would draw it three times
            // as often at every level.
            ParseNode::MClass { body, .. } if self == Self::Bold && is_thick(body) => {}
            // The inner font wins, and is made bold if it can be.
            ParseNode::Font { font, body, .. } => {
                if self == Self::Bold {
                    match Self::named(font) {
                        Some(Self::Letters("mathrm")) => *font = "mathbf".to_owned(),
                        Some(Self::Letters(inner)) if !matches!(inner, "mathbf" | "mathbb") => {
                            let inner = ParseNode::Font {
                                mode: Mode::Math,
                                font: std::mem::take(font),
                                body: std::mem::replace(body, Box::new(blank())),
                                loc: None,
                            };
                            *node = thick("mord", inner);
                        }
                        _ => {}
                    }
                }
            }
            // `\sin` and its like: bold roman letters.
            ParseNode::Op {
                name: Some(name),
                body: body @ None,
                symbol: false,
                suppress_base_shift,
                ..
            } if self == Self::Bold => {
                *suppress_base_shift = Some(true);
                let letters = name.trim_start_matches('\\').chars();
                *body = Some(vec![font("mathbf", group(letters.map(letter).collect()))]);
            }
            ParseNode::OperatorName { body, .. } if self == Self::Bold => {
                for sign in body.iter_mut().filter(|node| is_sign(node)) {
                    *sign = font("mathbf", std::mem::replace(sign, blank()));
                }
            }
            // Text and the names of operators have fonts of their own.
            ParseNode::Text { .. }
            | ParseNode::HBox { .. }
            | ParseNode::Verb { .. }
            | ParseNode::OperatorName { .. } => {}
            _ => children(node, &mut |child, _| self.push(child)),
        }
    }

    fn push_sign(self, node: &mut ParseNode) {
        let (ParseNode::MathOrd { text, mode, .. }
        | ParseNode::TextOrd { text, mode, .. }
        | ParseNode::Atom { text, mode, .. }) = &*node
        else {
            return;
        };
        let upright = !matches!(node, ParseNode::MathOrd { .. });
        let mode = match mode {
            Mode::Math => ratex_font::Mode::Math,
            Mode::Text => ratex_font::Mode::Text,
        };
        let sign = get_symbol(text, mode).and_then(|symbol| symbol.codepoint);
        let sign = sign.or_else(|| text.chars().next()).map_or(0, u32::from);
        let has = |font| get_char_metrics(font, sign).is_some();
        let name = match self {
            Self::Letters(_) if matches!(node, ParseNode::Atom { .. }) => return,
            Self::Letters(name) => name,
            Self::Bold if !upright && has(FontId::MathBoldItalic) => "boldsymbol",
            Self::Bold if has(FontId::MainBold) => "mathbf",
            // LaTeX has no bold form of the other signs either.
            Self::Bold => return,
        };
        let class = match node {
            ParseNode::Atom { family, .. } => Some(class_of(*family)),
            _ => None,
        };
        let sign = font(name, std::mem::replace(node, blank()));
        *node = match class {
            // A font makes an ordinary sign of an operator, so its class is
            // said again around it.
            Some(class) => ParseNode::MClass {
                mode: Mode::Math,
                mclass: class.to_owned(),
                body: vec![sign],
                is_character_box: true,
                loc: None,
            },
            None => sign,
        };
    }
}

fn font(name: &str, body: ParseNode) -> ParseNode {
    ParseNode::Font {
        mode: Mode::Math,
        font: name.to_owned(),
        body: Box::new(body),
        loc: None,
    }
}

/// `body` three times, a little apart, in the width of one: bold for want of a
/// bold font. The distances are those of `\pmb` in amsbsy.
///
/// RaTeX has a node for it, but draws its copies at one and the same place.
fn thick(class: &str, body: ParseNode) -> ParseNode {
    let mode = Mode::Math;
    let mu = |number| Measurement {
        number,
        unit: "mu".to_owned(),
    };
    let kern = |number| ParseNode::Kern {
        mode,
        dimension: mu(number),
        loc: None,
    };
    let lap = |body| ParseNode::Lap {
        mode,
        alignment: "rlap".to_owned(),
        body: Box::new(body),
        loc: None,
    };
    let raised = ParseNode::RaiseBox {
        mode,
        dy: mu(0.5),
        body: Box::new(lap(body.clone())),
        loc: None,
    };
    ParseNode::MClass {
        mode,
        mclass: class.to_owned(),
        body: vec![
            kern(-0.8),
            lap(body.clone()),
            kern(0.4),
            raised,
            kern(0.4),
            body,
        ],
        is_character_box: false,
        loc: None,
    }
}

/// Whether `body` is that of what [`thick`] makes of a sign.
fn is_thick(body: &[ParseNode]) -> bool {
    use ParseNode::{Font, Kern, Lap, RaiseBox};
    matches!(
        body,
        [
            Kern { .. },
            Lap { .. },
            Kern { .. },
            RaiseBox { .. },
            Kern { .. },
            Font { .. }
        ]
    )
}

fn class_of(family: AtomFamily) -> &'static str {
    match family {
        AtomFamily::Bin => "mbin",
        AtomFamily::Rel => "mrel",
        AtomFamily::Open => "mopen",
        AtomFamily::Close => "mclose",
        AtomFamily::Punct => "mpunct",
        AtomFamily::Inner => "minner",
    }
}

/// Calls `f` for every row of nodes directly below `node`, but for the cells of
/// an array, which are groups of their own.
pub(super) fn lists(node: &mut ParseNode, f: &mut dyn FnMut(&mut Vec<ParseNode>)) {
    match node {
        ParseNode::OrdGroup { body, .. }
        | ParseNode::OperatorName { body, .. }
        | ParseNode::Text { body, .. }
        | ParseNode::Color { body, .. }
        | ParseNode::Styling { body, .. }
        | ParseNode::Sizing { body, .. }
        | ParseNode::LeftRight { body, .. }
        | ParseNode::Phantom { body, .. }
        | ParseNode::MClass { body, .. }
        | ParseNode::Href { body, .. }
        | ParseNode::HBox { body, .. }
        | ParseNode::Pmb { body, .. }
        | ParseNode::Html { body, .. }
        | ParseNode::HtmlMathMl { html: body, .. }
        | ParseNode::Op {
            body: Some(body), ..
        } => f(body),
        ParseNode::MathChoice {
            display,
            text,
            script,
            scriptscript,
            ..
        } => [display, text, script, scriptscript]
            .into_iter()
            .for_each(f),
        ParseNode::Tag { body, tag, .. } => [body, tag].into_iter().for_each(f),
        ParseNode::Array { tags, .. } => {
            for tag in tags.iter_mut().flatten() {
                if let ArrayTag::Explicit(tag) = tag {
                    f(tag);
                }
            }
        }
        _ => {}
    }
}

/// Calls `f` for every node directly below `node`, and tells it whether that is
/// the whole of an argument, and not a part of a row.
///
/// The cases follow the walk in RaTeX's `stack_safety.rs` (ratex-parser 0.1.16,
/// MIT, see licenses/LICENSE-RaTeX).
pub(super) fn children(node: &mut ParseNode, f: &mut dyn FnMut(&mut ParseNode, bool)) {
    match node {
        ParseNode::OrdGroup { body, .. }
        | ParseNode::OperatorName { body, .. }
        | ParseNode::Text { body, .. }
        | ParseNode::Color { body, .. }
        | ParseNode::Styling { body, .. }
        | ParseNode::Sizing { body, .. }
        | ParseNode::LeftRight { body, .. }
        | ParseNode::Phantom { body, .. }
        | ParseNode::MClass { body, .. }
        | ParseNode::Href { body, .. }
        | ParseNode::HBox { body, .. }
        | ParseNode::Pmb { body, .. }
        | ParseNode::Html { body, .. }
        | ParseNode::HtmlMathMl { html: body, .. }
        | ParseNode::Op {
            body: Some(body), ..
        } => {
            let is_argument = body.len() == 1;
            body.iter_mut().for_each(|node| f(node, is_argument));
        }
        ParseNode::Accent { base: body, .. }
        | ParseNode::AccentUnder { base: body, .. }
        | ParseNode::Font { body, .. }
        | ParseNode::Overline { body, .. }
        | ParseNode::Underline { body, .. }
        | ParseNode::VPhantom { body, .. }
        | ParseNode::Smash { body, .. }
        | ParseNode::HorizBrace { base: body, .. }
        | ParseNode::Enclose { body, .. }
        | ParseNode::Lap { body, .. }
        | ParseNode::RaiseBox { body, .. }
        | ParseNode::VCenter { body, .. }
        | ParseNode::CdLabel { label: body, .. }
        | ParseNode::CdLabelParent { fragment: body, .. } => f(body, true),
        ParseNode::SupSub { base, sup, sub, .. } => {
            [base, sup, sub]
                .into_iter()
                .flatten()
                .for_each(|node| f(node, true));
        }
        ParseNode::GenFrac { numer, denom, .. } => {
            f(numer, true);
            f(denom, true);
        }
        ParseNode::Sqrt { body, index, .. } => {
            f(body, true);
            index.iter_mut().for_each(|node| f(node, true));
        }
        ParseNode::XArrow { body, below, .. } => {
            f(body, true);
            below.iter_mut().for_each(|node| f(node, true));
        }
        ParseNode::CdArrow {
            label_above,
            label_below,
            ..
        } => {
            [label_above, label_below]
                .into_iter()
                .flatten()
                .for_each(|node| f(node, true));
        }
        ParseNode::MathChoice {
            display,
            text,
            script,
            scriptscript,
            ..
        } => {
            for body in [display, text, script, scriptscript] {
                body.iter_mut().for_each(|node| f(node, false));
            }
        }
        ParseNode::Tag { body, tag, .. } => {
            let nodes = body.iter_mut().chain(tag);
            nodes.for_each(|node| f(node, false));
        }
        ParseNode::Array { body, tags, .. } => {
            let cells = body.iter_mut().flatten();
            cells.for_each(|node| f(node, false));
            for tag in tags.iter_mut().flatten() {
                if let ArrayTag::Explicit(tag) = tag {
                    tag.iter_mut().for_each(|node| f(node, false));
                }
            }
        }
        ParseNode::ProofTree { tree, .. } => branch(tree, f),
        ParseNode::Environment { name_group, .. } => f(name_group, false),
        ParseNode::Atom { .. }
        | ParseNode::MathOrd { .. }
        | ParseNode::TextOrd { .. }
        | ParseNode::OpToken { .. }
        | ParseNode::AccentToken { .. }
        | ParseNode::SpacingNode { .. }
        | ParseNode::Op { body: None, .. }
        | ParseNode::ColorToken { .. }
        | ParseNode::Size { .. }
        | ParseNode::DelimSizing { .. }
        | ParseNode::LeftRightRight { .. }
        | ParseNode::Middle { .. }
        | ParseNode::Rule { .. }
        | ParseNode::Kern { .. }
        | ParseNode::Cr { .. }
        | ParseNode::Infix { .. }
        | ParseNode::Internal { .. }
        | ParseNode::Verb { .. }
        | ParseNode::Url { .. }
        | ParseNode::Raw { .. }
        | ParseNode::NoNumber { .. }
        | ParseNode::IncludeGraphics { .. } => {}
    }
}

fn branch(tree: &mut ProofBranch, f: &mut dyn FnMut(&mut ParseNode, bool)) {
    let labels = [&mut tree.left_label, &mut tree.right_label];
    let labels = labels.into_iter().flatten().flatten();
    let nodes = tree.conclusion.iter_mut().chain(labels);
    nodes.for_each(|node| f(node, false));
    for premise in &mut tree.premises {
        branch(premise, f);
    }
}
