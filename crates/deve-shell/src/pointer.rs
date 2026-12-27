use super::*;
use deve_editor::Pointer;
use deve_render::{Point, Rect};

impl Opening {
    pub(super) fn release(&mut self) {
        self.edge = None;
        if let Some(editor) = &mut self.editor {
            editor.release_pointer();
        }
    }
    fn pane(&self) -> Rect {
        self.panel.layers[usize::from(self.panel.in_right)]
            .frame
            .unwrap()
    }

    pub(super) fn press(&mut self, x: f32, y: f32, count: u8, shift: bool) {
        let Some(r) = self.panel.layers[0].frame else {
            return;
        };
        if y < r.y || y >= r.y + r.height || x < r.x || !x.is_finite() {
            return;
        }
        self.panel.in_right = self.panel.mode == Mode::Split && x >= r.x + r.width;
        let action = match count {
            2 => Pointer::Word,
            1 if shift => Pointer::Extend,
            _ => Pointer::Press,
        };
        if self.point(x, y, action)
            && count >= 3
            && let Some(e) = &mut self.editor
        {
            e.select_lines(self.now);
        }
        self.flush();
    }

    fn point(&mut self, x: f32, y: f32, action: Pointer) -> bool {
        let pane = self.pane();
        let Some(point) = Point::new(x - pane.x, y - pane.y) else {
            return false;
        };
        let Some(editor) = &mut self.editor else {
            return false;
        };
        let now = self.now;
        self.panel
            .visual(editor, now, |e, v, s| e.pointer(now, v, s, point, action))
            .is_ok()
    }

    pub(super) fn drag(&mut self, x: f32, y: f32) {
        if !self.panel.pointer_down {
            return;
        }
        let pane = self.pane();
        self.edge = None;
        if self.point(x, y, Pointer::Drag) && (y < pane.y || y >= pane.y + pane.height) {
            self.edge = Some((self.now.saturating_add(32), x, y));
        }
        self.flush();
    }

    pub(super) fn scroll_edge(&mut self) {
        if let Some((at, x, y)) = self.edge
            && at <= self.now
        {
            let dy = if y < self.pane().y { -26. } else { 26. };
            self.refresh(Scroll::By(Delta::new(0., dy).unwrap()), false);
            self.drag(x, y);
            self.refresh(Scroll::Keep, false);
        }
    }
}
