//! Side bearings for adjacent stretchy arrows, inside their existing boxes.
//! The input is the layout of RaTeX 0.1.16, before scaling or flattening.

use ratex_layout::{
    LayoutBox,
    layout_box::{BoxContent as Content, VBoxChildKind},
};
use ratex_types::path_command::PathCommand;

/// Walk the boxes once. Only siblings in the same horizontal list can meet.
/// In particular the cells and tags of an array, the limits of an operator
/// and the labels of a proof are separate roots, never a row together.
pub(super) fn separate(root: &mut LayoutBox) {
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        match &mut node.content {
            Content::HBox(boxes) => {
                row(boxes);
                pending.extend(boxes);
            }
            Content::VBox(boxes) => {
                for child in boxes {
                    if let VBoxChildKind::Box(body) = &mut child.kind {
                        pending.push(body);
                    }
                }
            }
            Content::Fraction { numer, denom, .. } => {
                pending.push(numer);
                pending.push(denom);
            }
            Content::SupSub { base, sup, sub, .. } | Content::OpLimits { base, sup, sub, .. } => {
                pending.push(base);
                pending.extend(sup.as_deref_mut());
                pending.extend(sub.as_deref_mut());
            }
            Content::Radical { body, index, .. } => {
                pending.push(body);
                pending.extend(index.as_deref_mut());
            }
            Content::Accent { base, accent, .. } => {
                pending.push(base);
                pending.push(accent);
            }
            Content::LeftRight { left, right, inner } => {
                pending.push(left);
                pending.push(right);
                pending.push(inner);
            }
            Content::Array {
                cells, row_tags, ..
            } => {
                pending.extend(cells.iter_mut().flatten());
                pending.extend(row_tags.iter_mut().flatten());
            }
            Content::Framed { body, .. }
            | Content::RaiseBox { body, .. }
            | Content::Scaled { body, .. }
            | Content::Angl { body, .. }
            | Content::Overline { body, .. }
            | Content::Underline { body, .. } => pending.push(body),
            Content::ProofTree { children, .. } => {
                pending.extend(children.iter_mut().map(|child| &mut child.box_));
            }
            Content::Glyph { .. }
            | Content::GlyphRun { .. }
            | Content::Rule { .. }
            | Content::SvgPath { .. }
            | Content::Kern
            | Content::Empty => {}
        }
    }
}

/// In layout_xarrow the full-width base is a filled polygon and there is
/// always an upper label, even when empty. Ordinary operators have a glyph
/// or a horizontal list as their base. CD arrows occupy separate cells.
fn arrow(node: &mut LayoutBox) -> Option<(f64, &mut [PathCommand])> {
    let Content::OpLimits {
        base,
        sup: Some(_),
        sup_kern,
        ..
    } = &mut node.content
    else {
        return None;
    };
    if *sup_kern <= 0.0 || !node.width.is_finite() || node.width < 0.888 || base.width != node.width
    {
        return None;
    }
    let Content::SvgPath {
        commands,
        fill: true,
    } = &mut base.content
    else {
        return None;
    };
    let polygon = commands.iter().all(|step| {
        matches!(
            step,
            PathCommand::MoveTo { .. } | PathCommand::LineTo { .. } | PathCommand::Close
        )
    });
    (polygon && !commands.is_empty()).then_some((node.width, commands.as_mut_slice()))
}

fn row(boxes: &mut [LayoutBox]) {
    let mut arrows = boxes.iter_mut().map(arrow).peekable();
    let mut left = false;
    while let Some(current) = arrows.next() {
        let Some((width, commands)) = current else {
            // Even a zero kern is an explicit boundary.
            left = false;
            continue;
        };
        let right = matches!(arrows.peek(), Some(Some(_)));
        if left || right {
            inset(commands, width, left, right);
        }
        left = true;
    }
}

/// Give each facing end a 1/18 em bearing inside its box. Translate
/// vertices at either end rigidly, interpolating their displacement
/// across the middle 1/8 em. A 0.378 em double head fits before that
/// interval even at the minimum width of 0.888 em. In real arithmetic
/// the new x has slope at least 1 - 8 * (2/18) = 1/9 in that interval
/// and 1 elsewhere. Equal vertices within this path stay equal.
fn inset(commands: &mut [PathCommand], width: f64, left: bool, right: bool) {
    let start = if left { 1.0 / 18.0 } else { 0.0 };
    let end = if right { -1.0 / 18.0 } else { 0.0 };
    for step in commands {
        if let PathCommand::MoveTo { x, .. } | PathCommand::LineTo { x, .. } = step {
            let t = (0.5 + 8.0 * (*x - width / 2.0)).clamp(0.0, 1.0);
            *x += (1.0 - t) * start + t * end;
        }
    }
}
