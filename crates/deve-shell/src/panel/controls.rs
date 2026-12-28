use super::*;
use crate::{Action, Widget};

impl Panel {
    pub(crate) fn height(&self) -> f32 {
        self.size.height()
    }
    pub(super) fn left(&self) -> f32 {
        if self.sidebar && self.size.width() >= 900. {
            264.
        } else {
            0.
        }
    }
    pub(crate) fn widgets(&mut self, list: Vec<Widget>, sidebar: bool, path: String) {
        self.sidebar = sidebar;
        self.place();
        if path != self.path {
            self.path = path;
            self.layers[2].mark()
        }
        if self.widgets != list {
            for id in [PanelId::Sidebar, PanelId::Tabs, PanelId::Status] {
                let in_layer = |w: &&Widget| w.layer() == id;
                if self
                    .widgets
                    .iter()
                    .filter(in_layer)
                    .ne(list.iter().filter(in_layer))
                {
                    self.layers[id as usize].mark();
                }
            }
            self.widgets = list;
        }
    }
    pub(super) fn controls(&self, tree: &mut TreeUpdate) {
        let px = |v: f32| f64::from(v * self.scale);
        for w in &self.widgets {
            let mut n = Node::new(w.role);
            n.set_label(w.name.as_str());
            if w.action == Action::Field
                && let Some(line) = &self.line
            {
                n.set_value(line.doc.text())
            }
            let r = w.rect;
            n.set_bounds(accesskit::Rect::new(
                px(r.x),
                px(r.y),
                px(r.x + r.width),
                px(r.y + r.height),
            ));
            if let Some(open) = w.expanded {
                n.set_expanded(open)
            }
            if w.role == Role::TreeItem || w.role == Role::Tab {
                n.set_selected(w.selected)
            }
            if w.action != Action::Label {
                n.add_action(accesskit::Action::Click)
            }
            if !w.hint.is_empty() {
                n.set_description(w.hint.as_str());
            }
            let id = NodeId(tree.nodes.len() as u64 + 1);
            if w.focus {
                tree.focus = id
            }
            tree.nodes[0].1.push_child(id);
            tree.nodes.push((id, n))
        }
    }
}
pub(super) fn paint(
    widgets: &[Widget],
    id: PanelId,
    frame: Rect,
    res: &mut Resources,
    target: Target<'_>,
) -> Result<(), raster::Error> {
    let Target {
        width,
        height,
        scale,
        pixels,
        ..
    } = target;
    if id == PanelId::Sidebar {
        for p in pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&[241, 238, 231, 255])
        }
    }
    for w in widgets.iter().filter(|w| w.layer() == id) {
        let r = w.rect;
        let x = r.x - frame.x;
        let y = r.y - frame.y;
        if w.selected || w.focus {
            let bound = |v: f32| (v * scale).round() as usize;
            let (l, t, b, a) = (
                bound(x),
                bound(y),
                bound(y + r.height).min(height as usize),
                bound(x + r.width).min(width as usize),
            );
            for j in t..b {
                for i in l..a {
                    let k = (j * width as usize + i) * 4;
                    let ink = if w.focus && (j == t || j + 1 == b || i == l || i + 1 == a) {
                        [45, 91, 122, 255]
                    } else {
                        [229, 224, 214, 255]
                    };
                    pixels[k..k + 4].copy_from_slice(&ink);
                }
            }
        }
        let mut write = |text: &str, left: f32, space: f32, ink: Color| {
            if space <= 0. {
                return Ok(());
            }
            let label = caption(text, space, res);
            raster::label(
                &label,
                Point::new(x + left, y + (r.height - 18.) / 2.).unwrap(),
                ink,
                res,
                Target {
                    width,
                    height,
                    scale,
                    pixels,
                    layer: Layer::Content,
                },
            )
        };
        let mut start = w.indent;
        if w.role == Role::TreeItem {
            write(
                match w.expanded {
                    Some(true) => "⌄",
                    Some(false) => "›",
                    None => "·",
                },
                start,
                15.,
                SECONDARY,
            )?;
            start += 16.;
        }
        let mut end = r.width - 5.;
        if !w.hint.is_empty() {
            end -= 68.;
            write(&w.hint, end, 68., SECONDARY)?;
        }
        let text = match w.action {
            Action::New(crate::NodeKind::Doc) => "+",
            Action::New(crate::NodeKind::Dir) => "⊞",
            Action::Field => "",
            Action::EndOffer | Action::Close(_) => "×",
            Action::Sidebar => "◫",
            _ => &w.name,
        };
        write(text, start, end - start, [45, 42, 37, 255])?;
    }
    Ok(())
}
