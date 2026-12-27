//! The user's commands in the random sessions.

use super::{Draw, Ident, World};
use crate::commands::line_break;
use deve_editor::{Byte, CaretTo, Changes, Direction, Editor, InputError, Pos, Selection, Unit};
use std::ops::Range;

const UNITS: [Unit; 4] = [Unit::Cluster, Unit::Word, Unit::Line, Unit::Document];

impl World {
    /// One of the other events, or a command: three out of eight.
    pub fn command(&mut self, (kind, a, b): Draw) {
        if let Some(kind) = kind.checked_sub(96) {
            return self.run((kind, a, b));
        }
        let unit = UNITS[usize::from(a % 4)];
        let direction = match b % 2 {
            0 => Direction::Back,
            _ => Direction::Forward,
        };
        match kind % 12 {
            0 | 1 => self.select_by("go", |editor, now| editor.go(now, unit, direction)),
            2 | 3 => self.select_by("extend", |editor, now| editor.extend(now, unit, direction)),
            4 if b % 8 < 6 => self.select_by("select lines", Editor::select_lines),
            4 => self.select_by("select all", Editor::select_all),
            // Not often everything, or there would never be much.
            5 | 6 if unit == Unit::Document && b % 8 > 1 => {}
            5 | 6 => {
                let editor = &self.session.editor;
                let edge = editor.view().step(Pos(0), Unit::Document, direction);
                let idle = editor.selection() == Selection::caret(edge);
                let erase = |editor: &mut Editor, now| editor.erase(now, unit, direction);
                self.act("erase", a / 4, (!idle).then_some(""), erase);
            }
            7 => {
                let selection = self.session.editor.selection();
                let gap = selection.start().0 as usize..selection.end().0 as usize;
                let (text, _) = line_break(&self.session.view(), gap);
                self.act("break a line", a, Some(&text), Editor::break_line);
            }
            8 => {
                let text = ["\n", "a\rb", "数\u{301}", "\r\n"][usize::from(b % 4)];
                let paste = |editor: &mut Editor, now| editor.paste(now, text);
                self.act("paste", a, Some(text), paste);
            }
            9 => {
                let idle = self.session.editor.view().is_empty();
                self.act(
                    "delete lines",
                    a,
                    (!idle).then_some(""),
                    Editor::delete_lines,
                );
            }
            _ => self.wrap(a, b),
        }
    }

    fn select_by(&mut self, what: &'static str, act: impl FnOnce(&mut Editor, u64)) {
        self.follow = None;
        self.session.call(act);
        self.settle();
        self.note(what);
    }

    /// The renderer wants two texts around what is selected. The first comes
    /// now and then in place of a cluster.
    fn wrap(&mut self, a: u16, b: u16) {
        let editor = &self.session.editor;
        let (view, selection) = (editor.view(), editor.selection());
        let next = view.next_grapheme(selection.start());
        let places = [selection.start(), next, selection.end()];
        let [from, next, to] = places.map(|at| view.byte_of(at).unwrap());
        let first = match b.is_multiple_of(3) && next < to {
            true => from..next,
            false => from..from,
        };
        let edits: [(Range<Byte>, &str); 2] = [(first, "数"), (to..to, "b")];
        let version = editor.version();
        let caret = match b % 2 {
            0 => CaretTo::Carried,
            _ => CaretTo::Behind,
        };
        let apply = |editor: &mut Editor, now| editor.apply(now, version, &edits, caret);
        self.act("apply", a, Some("数b"), apply);
    }

    /// A command that changes the text. `text` is what comes in, or none if the
    /// command has nothing to do.
    fn act(
        &mut self,
        what: &'static str,
        draw: u16,
        text: Option<&str>,
        act: impl FnOnce(&mut Editor, u64) -> Result<Changes, InputError>,
    ) {
        let before = self.session.view();
        if !self.session.can_type() {
            let expected = match (self.session.is_closed(), self.session.is_paused()) {
                (true, _) => InputError::Closed,
                (_, true) => InputError::Paused,
                _ => InputError::ReadOnly,
            };
            assert_eq!(self.session.call(act), Err(expected));
            assert_eq!(self.session.view(), before);
            return self.settle();
        }
        let Some(text) = text else {
            let pending = self.session.editor.pending().count();
            assert!(self.session.call(act).unwrap().is_identity());
            assert_eq!(self.session.view(), before);
            assert_eq!(self.session.editor.pending().count(), pending);
            return self.settle();
        };
        let ids = self.letters_of(text);
        self.write(draw, ids, |editor, now| act(editor, now).unwrap());
        self.note(what);
    }

    fn letters_of(&mut self, text: &str) -> Vec<Ident> {
        let first = self.letters.len() as Ident;
        self.letters.extend(text.chars());
        let ids: Vec<_> = (first..self.letters.len() as Ident).collect();
        self.typed.extend(ids.iter().map(|id| (*id, self.now)));
        ids
    }
}
