//! The input method sees UTF-16. Internally every endpoint is a UTF-8 boundary.
use crate::{Command, Direction, Motion, Unit};
use std::ops::Range;
type Span = Range<usize>;

/// One opening, independent of which control currently has focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetId(u64);
impl TargetId {
    pub(crate) fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("target IDs exhausted"),
        )
    }
}

/// Calls in logical window points and UTF-16 ranges, including the key boundary.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "probe", derive(serde::Serialize, serde::Deserialize))]
pub enum Call {
    /// A new physical key permits input after our own end.
    Key,
    /// Commit text with an optional replacement.
    Insert(String, Option<Span>),
    /// Preedit, selection relative to it, and optional replacement.
    Mark(String, Span, Option<Span>),
    /// Keep the current preedit as ordinary text.
    Unmark,
    /// Ask for the composing range.
    Marked,
    /// Ask whether any text is marked.
    HasMark,
    /// Ask for the selection.
    Selected,
    /// Read a substring.
    Text(Span),
    /// Locate a range or the caret.
    Rect(Option<Span>),
    /// Hit test a point.
    At(f32, f32),
    /// A system editing selector.
    Command(String),
    /// Ask which marking attributes are supported.
    Attributes,
}

/// None means there is no answer for this target or range.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// Absent target or result.
    None,
    /// Accepted action.
    Done,
    /// Whether there is a mark.
    Flag(bool),
    /// Marked or selected range.
    Range(Span),
    /// Substring and actual range.
    Text(String, Span),
    /// Window rectangle and actual range.
    Rect(deve_render::Rect, Option<Span>),
    /// Nearest UTF-16 index.
    Index(usize),
}

pub(super) fn units(s: &str, r: Span) -> Span {
    let a = s[..r.start].encode_utf16().count();
    a..a + s[r].encode_utf16().count()
}

fn boundary(s: &str, i: usize, round: Option<bool>) -> Option<usize> {
    let mut n = 0;
    for (b, c) in s.char_indices() {
        if i == n {
            return Some(b);
        }
        n += c.len_utf16();
        if i < n {
            return Some(if round? { b + c.len_utf8() } else { b });
        }
    }
    (i == n).then_some(s.len())
}

pub(super) fn bytes(s: &str, r: Span, query: bool) -> Option<Span> {
    if r.start > r.end {
        return None;
    }
    Some(boundary(s, r.start, query.then_some(false))?..boundary(s, r.end, query.then_some(true))?)
}

#[derive(Default, Debug, Clone, PartialEq)]
pub(super) struct Field {
    pub text: String,
    pub anchor: usize,
    pub head: usize,
    // Until commit, the replaced text and selection can be restored on cancel.
    mark: Option<(Span, String, usize, usize)>,
}

impl Field {
    pub fn selection(&self) -> Span {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    pub fn marked(&self) -> Option<Span> {
        self.mark.as_ref().map(|m| m.0.clone())
    }
    #[cfg(feature = "probe")]
    pub(super) fn interleave(&mut self, act: &str) {
        let at = match act {
            "before" => 0,
            "after" => self.text.len(),
            _ => self
                .marked()
                .map_or(self.head, |m| self.text.ceil_char_boundary(m.start + 1)),
        };
        self.text.insert(at, '!');
        let shift = |p: &mut usize| {
            if *p > at || (*p == at && act != "after") {
                *p += 1;
            }
        };
        shift(&mut self.anchor);
        shift(&mut self.head);
        if let Some((r, _, a, b)) = &mut self.mark {
            shift(&mut r.start);
            shift(&mut r.end);
            if act == "before" {
                shift(a);
                shift(b);
            }
        }
    }
    pub(super) fn replace(&mut self, r: Span, word: &str) {
        self.head = r.start + word.len();
        self.anchor = self.head;
        self.text.replace_range(r, word);
    }
    pub fn accept(&mut self) {
        self.mark = None;
    }
    fn cancel(&mut self) {
        if let Some((r, old, a, b)) = self.mark.take() {
            self.text.replace_range(r, &old);
            self.anchor = a;
            self.head = b;
        }
    }
    pub fn change(
        &mut self,
        word: &str,
        select: Option<Span>,
        range: Option<Span>,
        limit: usize,
    ) -> bool {
        if word.len() > limit {
            return false;
        }
        let r = match range {
            Some(r) => match bytes(&self.text, r, false) {
                Some(r) if self.marked().is_none_or(|m| m == r) => r,
                _ => return false,
            },
            None => self.marked().unwrap_or_else(|| self.selection()),
        };
        let word = word.replace(['\r', '\n', '\u{2028}', '\u{2029}'], " ");
        if let Some(sel) = select {
            if word.is_empty() {
                self.cancel();
                return true;
            }
            let start = r.start;
            let selected = bytes(&word, sel, false).unwrap_or(0..0);
            let mark = self.mark.get_or_insert_with(|| {
                (
                    r.clone(),
                    self.text[r.clone()].to_owned(),
                    self.anchor,
                    self.head,
                )
            });
            mark.0 = start..start + word.len();
            self.replace(r, &word);
            self.anchor = start + selected.start;
            self.head = start + selected.end;
        } else {
            self.accept();
            self.replace(r, &word);
        }
        true
    }
    pub fn query(&self, call: &Call) -> Answer {
        match call {
            Call::Selected => Answer::Range(units(&self.text, self.selection())),
            Call::HasMark => Answer::Flag(self.mark.is_some()),
            Call::Marked => self
                .marked()
                .map_or(Answer::None, |r| Answer::Range(units(&self.text, r))),
            Call::Text(r) => bytes(&self.text, r.clone(), true).map_or(Answer::None, |r| {
                Answer::Text(self.text[r.clone()].to_owned(), units(&self.text, r))
            }),
            _ => Answer::None,
        }
    }
    pub fn command(&mut self, c: Command) {
        use Direction::*;
        use Motion::*;
        let (unit, dir, extend, delete) = match c {
            Command::SelectAll => {
                self.anchor = 0;
                self.head = self.text.len();
                return;
            }
            Command::Delete(u, d) => (u, d, false, true),
            Command::Edge(d, e) => (Unit::Document, d, e, false),
            Command::Move(m, e) => {
                let (u, d) = match m {
                    Left | Previous => (Unit::Cluster, Back),
                    Right | Next => (Unit::Cluster, Forward),
                    Word(d) => (Unit::Word, d),
                    LineStart | Up => (Unit::Line, Back),
                    LineEnd | Down => (Unit::Line, Forward),
                };
                (u, d, e, false)
            }
            _ => return,
        };
        let sel = self.selection();
        if !extend && !sel.is_empty() && (delete || unit == Unit::Cluster) {
            if delete {
                self.replace(sel, "");
            } else {
                self.head = if dir == Back { sel.start } else { sel.end };
                self.anchor = self.head;
            }
            return;
        }
        let Ok(t) = deve_editor::Text::try_from(self.text.as_str()) else {
            return;
        };
        let p = t.pos_of(deve_editor::Byte(self.head)).unwrap();
        let dest = if delete {
            t.reach(p, unit, dir)
        } else {
            t.step(p, unit, dir)
        };
        self.head = t.byte_of(dest).unwrap().0;
        if delete {
            self.replace(self.selection(), "");
        } else if !extend {
            self.anchor = self.head
        }
    }
}

/// The single-line control can also be the focused target in its own right.
pub struct Control {
    pub(crate) id: TargetId,
    pub(crate) field: Field,
    pub(crate) blocked: bool,
    pub(crate) pending: bool,
}
impl Control {
    /// Stable identity during this opening.
    pub fn id(&self) -> TargetId {
        self.id
    }
    /// Displayed string, including marked text.
    pub fn text(&self) -> &str {
        &self.field.text
    }
    /// Open with the caret at the end.
    pub fn new(text: &str) -> Self {
        let mut field = Field::default();
        field.change(text, None, None, usize::MAX);
        Self {
            id: TargetId::new(),
            field,
            blocked: false,
            pending: false,
        }
    }
    /// Apply a call with the editor byte limit.
    pub fn input(&mut self, call: Call, limit: usize) -> Answer {
        if matches!(call, Call::Key) {
            self.blocked = false;
            self.pending = self.field.marked().is_some();
            return Answer::Done;
        }
        if self.blocked {
            return Answer::None;
        }
        let f = &mut self.field;
        let ok = match call {
            Call::Mark(w, s, r) => {
                if !f.change(&w, Some(s), r, limit) {
                    return Answer::None;
                }
                self.pending = true;
                return Answer::Done;
            }
            Call::Insert(w, r) => f.change(&w, None, r, limit),
            Call::Command(name) => {
                if f.marked().is_some() {
                    return Answer::None;
                }
                if let Some(c) = selector(&name) {
                    f.command(c)
                }
                true
            }
            Call::Unmark => {
                f.accept();
                true
            }
            _ => return f.query(&call),
        };
        if ok {
            self.pending = false;
            Answer::Done
        } else {
            Answer::None
        }
    }
}

pub(super) fn selector(name: &str) -> Option<Command> {
    use Command::*;
    use Direction::*;
    use Motion::*;
    let name = name.strip_suffix(':')?;
    let extend = name.ends_with("AndModifySelection");
    let base = name.strip_suffix("AndModifySelection").unwrap_or(name);
    Some(match base {
        "moveLeft" => Move(Left, extend),
        "moveRight" => Move(Right, extend),
        "moveBackward" => Move(Previous, extend),
        "moveForward" => Move(Next, extend),
        "moveUp" => Move(Up, extend),
        "moveDown" => Move(Down, extend),
        "moveWordLeft" | "moveWordBackward" => Move(Word(Back), extend),
        "moveWordRight" | "moveWordForward" => Move(Word(Forward), extend),
        "moveToBeginningOfLine"
        | "moveToLeftEndOfLine"
        | "moveToBeginningOfParagraph"
        | "moveParagraphBackward" => Move(LineStart, extend),
        "moveToEndOfLine"
        | "moveToRightEndOfLine"
        | "moveToEndOfParagraph"
        | "moveParagraphForward" => Move(LineEnd, extend),
        "moveToBeginningOfDocument" => Edge(Back, extend),
        "moveToEndOfDocument" => Edge(Forward, extend),
        "pageUp" | "scrollPageUp" => Page(Back),
        "pageDown" | "scrollPageDown" => Page(Forward),
        _ if extend => return None,
        "insertNewline" | "insertNewlineIgnoringFieldEditor" | "insertLineBreak" => Enter,
        "deleteBackward" | "deleteBackwardByDecomposingPreviousCharacter" => {
            Delete(Unit::Cluster, Back)
        }
        "deleteForward" => Delete(Unit::Cluster, Forward),
        "deleteWordBackward" => Delete(Unit::Word, Back),
        "deleteWordForward" => Delete(Unit::Word, Forward),
        "deleteToBeginningOfLine" | "deleteToBeginningOfParagraph" => Delete(Unit::Line, Back),
        "deleteToEndOfLine" | "deleteToEndOfParagraph" => Delete(Unit::Line, Forward),
        "selectAll" => SelectAll,
        "copy" => Copy,
        "cut" => Cut,
        "paste" => Paste,
        "undo" => Undo,
        "redo" => Redo,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = "中a😀be\u{301}文";
    #[test]
    fn utf16_every_endpoint() {
        let raw: Vec<_> = SAMPLE.encode_utf16().collect();
        for i in 0..=raw.len() {
            for j in i..=raw.len() {
                let mut f = Field::default();
                let valid = i != 3 && j != 3;
                assert!(f.change(SAMPLE, Some(i..j), None, 100));
                assert_eq!(f.query(&Call::Marked), Answer::Range(0..8));
                assert_eq!(f.query(&Call::HasMark), Answer::Flag(true));
                assert_eq!(
                    f.query(&Call::Selected),
                    Answer::Range(if valid { i..j } else { 0..0 })
                );
                let wide = (if i == 3 { 2 } else { i })..(if j == 3 { 4 } else { j });
                assert_eq!(
                    f.query(&Call::Text(i..j)),
                    Answer::Text(String::from_utf16(&raw[wide.clone()]).unwrap(), wide)
                );
                assert!(!f.change("long", Some(0..0), None, 3));
                assert_eq!(f.text, SAMPLE);
                f.accept();
                assert_eq!(f.change("x", Some(1..1), Some(i..j), 100), valid);
                if valid {
                    assert_eq!(f.query(&Call::Marked), Answer::Range(i..i + 1));
                    assert!(f.change("", Some(0..0), None, 100));
                    assert_eq!(f.text, SAMPLE);
                }
                assert_eq!(f.change("\n", None, Some(i..j), 100), valid);
                if valid {
                    assert_eq!(
                        f.text,
                        format!(
                            "{} {}",
                            String::from_utf16(&raw[..i]).unwrap(),
                            String::from_utf16(&raw[j..]).unwrap()
                        )
                    )
                }
            }
        }
    }
    #[test]
    fn field_keys() {
        let mut f = Field::default();
        f.change(SAMPLE, None, None, 100);
        f.command(Command::Move(Motion::Left, false));
        f.command(Command::Move(Motion::Left, true));
        assert_eq!(f.query(&Call::Selected), Answer::Range(5..7));
        f.command(Command::Delete(Unit::Cluster, Direction::Back));
        assert_eq!(f.text, "中a😀b文");
        f.command(Command::SelectAll);
        f.change("abc", Some(2..2), None, 100);
        f.change("好", None, Some(0..3), 100);
        assert_eq!(f.text, "好");
    }
}
