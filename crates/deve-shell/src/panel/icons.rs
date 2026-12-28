use super::*;
use crate::{Action, NodeKind, Widget};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, Transform};

pub(super) fn draw(w: &Widget, x: f32, y: f32, ink: Color, t: Target<'_>) -> bool {
    let mut p = PathBuilder::new();
    let mut line = |points: &[(u8, u8)]| {
        p.move_to(points[0].0.into(), points[0].1.into());
        for &(a, b) in &points[1..] {
            p.line_to(a.into(), b.into())
        }
    };
    match w.action {
        Action::Row(_) if w.expanded.is_some() => {
            line(&[(1, 13), (1, 3), (6, 3), (8, 5), (14, 5), (14, 7)]);
            if w.expanded == Some(true) {
                line(&[(1, 13), (4, 7), (15, 7), (12, 13), (1, 13)])
            } else {
                line(&[(14, 7), (14, 13), (1, 13)])
            }
        }
        Action::Row(_) | Action::New(NodeKind::Doc) => {
            line(&[(8, 14), (3, 14), (3, 2), (9, 2), (13, 6), (13, 8)]);
            line(&[(9, 2), (9, 6), (13, 6)]);
            if matches!(w.action, Action::Row(_)) {
                line(&[(13, 8), (13, 14), (8, 14)])
            }
        }
        Action::New(NodeKind::Dir) => {
            line(&[(7, 13), (1, 13), (1, 3), (6, 3), (8, 5), (14, 5), (14, 8)])
        }
        Action::EndOffer | Action::Close(_) => {
            line(&[(4, 4), (12, 12)]);
            line(&[(4, 12), (12, 4)])
        }
        Action::Pin => {
            line(&[(5, 2), (12, 2), (11, 7), (14, 10), (3, 10), (6, 7), (5, 2)]);
            line(&[(8, 10), (8, 15)])
        }
        Action::Sidebar => {
            line(&[(2, 2), (14, 2), (14, 14), (2, 14), (2, 2)]);
            line(&[(6, 2), (6, 14)])
        }
        _ => return false,
    }
    if matches!(w.action, Action::New(_)) {
        line(&[(9, 12), (15, 12)]);
        line(&[(12, 9), (12, 15)])
    }
    let left = if w.expanded.is_some() || w.role == Role::TreeItem {
        w.indent
    } else {
        (w.rect.width - 16.) / 2.
    };
    let scale = t.scale;
    let transform = Transform::from_row(
        scale,
        0.,
        0.,
        scale,
        (x + left) * scale,
        (y + (w.rect.height - 16.) / 2.) * scale,
    );
    let mut paint = Paint::default();
    paint.set_color_rgba8(ink[0], ink[1], ink[2], ink[3]);
    let stroke = Stroke {
        width: 1.5,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    if let Some(mut pix) = PixmapMut::from_bytes(t.pixels, t.width, t.height) {
        pix.stroke_path(&p.finish().unwrap(), &paint, &stroke, transform, None);
    }
    true
}
