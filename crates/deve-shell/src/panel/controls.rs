use super::*;
use crate::{Action, Widget};

impl Panel {
    pub(crate) fn height(&self) -> f32 {
        self.size.height()
    }
    pub(super) fn left(&self) -> f32 {
        self.sidebar_width() + if self.column() { 236. } else { 0. }
    }
    pub(crate) fn column(&self) -> bool {
        !self.drawer
            && self.pinned
            && !self.headings.is_empty()
            && self.width() >= 900.
            && self.width() - self.sidebar_width() - 236. >= 400.
    }
    pub(crate) fn sidebar_width(&self) -> f32 {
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
        if self.widgets != list || self.widget_ids.len() != list.len() {
            self.widget_ids.truncate(list.len());
            for (i, w) in list.iter().enumerate() {
                if i == self.widget_ids.len() {
                    self.widget_ids.push(fresh(WIDGET));
                } else if self.widgets[i].action != w.action
                    || self.widgets[i].name != w.name
                    || self.widgets[i].hint != w.hint
                    || self.widgets[i].owner != w.owner
                {
                    self.widget_ids[i] = fresh(WIDGET);
                }
            }
            for id in [
                PanelId::Sidebar,
                PanelId::Tabs,
                PanelId::Status,
                PanelId::Picker,
                PanelId::Outline,
                PanelId::Recovery,
            ] {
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
    pub(crate) fn widget(&self, id: u64) -> Option<&Widget> {
        self.widget_ids
            .iter()
            .position(|n| n.0 == id)
            .map(|i| &self.widgets[i])
    }
    pub(super) fn controls(&self, tree: &mut TreeUpdate) {
        let px = |v: f32| f64::from(v * self.scale);
        let mut outline = Node::new(Role::Tree);
        outline.set_label(crate::msg::tree::title(self.lang));
        for (index, w) in self.widgets.iter().enumerate() {
            let mut n = Node::new(w.role);
            n.set_label(w.name.as_str());
            if w.action == Action::Field
                && let Some(line) = &self.line
            {
                n.add_action(accesskit::Action::SetValue);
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
            if w.bold {
                n.set_font_weight(700.)
            }
            if w.disabled {
                n.set_disabled()
            }
            if matches!(w.role, Role::TreeItem | Role::Tab | Role::ListBoxOption) {
                n.set_selected(w.selected)
            }
            if !matches!(w.action, Action::Label | Action::Field) {
                n.add_action(accesskit::Action::Click)
            }
            if !w.hint.is_empty() {
                n.set_description(w.hint.as_str());
            }
            let id = self.widget_ids[index];
            if w.focus {
                tree.focus = id
            }
            if w.role == Role::TreeItem {
                n.set_level(((w.indent - 8.) / 14.) as usize);
                outline.push_child(id)
            } else {
                tree.nodes[0].1.push_child(id);
            }
            tree.nodes.push((id, n))
        }
        if !outline.children().is_empty() {
            tree.nodes[0].1.push_child(NodeId(super::WIDGET - 1));
            tree.nodes.push((NodeId(super::WIDGET - 1), outline));
        }
    }
}
pub(super) fn paint(
    theme: Theme,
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
    if id == PanelId::Picker {
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            let x = i % width as usize;
            let y = i / width as usize;
            if x == 0 || x + 1 == width as usize || y == 0 || y + 1 == height as usize {
                p.copy_from_slice(&theme.body.rule)
            }
        }
    }
    if id == PanelId::Sidebar {
        for p in pixels.chunks_exact_mut(4) {
            p.copy_from_slice(&theme.bar)
        }
    }
    for w in widgets.iter().filter(|w| w.layer() == id) {
        let r = w.rect;
        let x = r.x - frame.x;
        let y = r.y - frame.y;
        if let Action::Mark(level) = w.action {
            let start = (5. + f32::from(level) * 2.) * scale;
            let end = (34. - f32::from(level)) * scale;
            let color = if w.bold {
                theme.body.accent
            } else {
                theme.body.faint
            };
            for j in ((y + 2.) * scale) as usize
                ..(((y + 3.5) * scale).ceil() as usize).min(height as usize)
            {
                for i in start as usize..(end as usize).min(width as usize) {
                    let k = (j * width as usize + i) * 4;
                    pixels[k..k + 4].copy_from_slice(&color);
                }
            }
            continue;
        }
        if w.selected || w.focus || w.field_bg {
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
                        theme.body.accent
                    } else if w.field_bg {
                        theme.bar
                    } else {
                        theme.chosen
                    };
                    pixels[k..k + 4].copy_from_slice(&ink);
                }
            }
        }
        let icon = icons::draw(
            w,
            x,
            y,
            theme.body.faint,
            Target {
                width,
                height,
                scale,
                pixels,
                layer: Layer::Content,
            },
        );
        if icon && w.role != Role::TreeItem {
            continue;
        }
        // Reserve the entire closing instruction before truncating a name.
        let suffix = if w.status && !w.hint.is_empty() {
            caption(&w.hint, r.width, res).natural_width() + 3.
        } else {
            0.
        };
        let mut write = |text: &str, left: f32, space: f32, ink: Color| {
            if space <= 0. {
                return Ok(());
            }
            let label = weighted(text, space, res, if w.bold { 700 } else { 400 });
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
        if icon {
            start += 20.;
        }
        let mut end = r.width - 5.;
        if !w.hint.is_empty() {
            let width = if suffix > 0. {
                suffix
            } else if id == PanelId::Picker {
                286.
            } else {
                68.
            };
            end -= width;
            write(
                &w.hint,
                end,
                width,
                if w.status {
                    theme.body.text
                } else {
                    theme.body.faint
                },
            )?;
        }
        if w.action != Action::Field {
            write(
                if w.status {
                    w.name.strip_suffix(&w.hint).unwrap_or(&w.name)
                } else {
                    &w.name
                },
                start,
                end - start,
                if w.disabled || w.secondary {
                    theme.body.faint
                } else {
                    theme.body.text
                },
            )?;
        }
    }
    Ok(())
}
