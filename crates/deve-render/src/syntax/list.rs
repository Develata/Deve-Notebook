//! Structural line edits. The caller chooses whether a gesture asks for one.

use super::{Plan, SyntaxError, block_at};
use crate::{
    Document,
    source::model::{Kind, MarkKind, Within},
};

/// What an Enter does at a list marker or a gap in its first line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListAction {
    /// Put a break and a fresh marker at this gap, each time anew: an Enter is
    /// a click and no target state.
    Continue,
    /// Leave a plain empty line in place of an empty item.
    Exit,
}

/// The greatest number of an item. A marker has at most nine digits.
const LAST: u32 = 999_999_999;

impl Document {
    /// Plan a structural Enter on an item whose marker begins a line,
    /// possibly indented. The caret is at or after the end of its marker.
    /// Continue copies the written prefix, clearing a check. An ordered item
    /// gets the number after the one that is written here, with its zeros. It
    /// leaves other numbers and the text following the caret alone.
    ///
    /// # Errors
    ///
    /// [SyntaxError::Range] for invalid offsets. [SyntaxError::NotItem] for
    /// positions inside a CRLF, before a marker ends, outside the first line
    /// of a supported item, or in an item with content on exit.
    pub fn list_enter(&self, at: usize, action: ListAction) -> Result<Plan, SyntaxError> {
        let text = self.text();
        let left = text.get(..at).ok_or(SyntaxError::Range)?;
        let right = &text[at..];
        if left.ends_with('\r') && right.starts_with('\n') {
            return Err(SyntaxError::NotItem);
        }
        let start = left.rfind(['\r', '\n']).map_or(0, |i| i + 1);
        let end = at + right.find(['\r', '\n']).unwrap_or(right.len());
        let mut plan = Plan::new(self);
        let first = if start == 0 && text.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            start
        };
        if first == end && action == ListAction::Exit && at == first {
            return Ok(plan);
        }
        let block = block_at(self, start);
        let body = &block.body;
        let item = body.path.last().filter(|c| c.opens).map(|c| c.kind);
        if block.at as usize != start
            || !matches!(item, Some(Within::Item { .. }))
            || body.path.iter().rev().skip(1).any(|c| c.opens)
            || !matches!(body.kind, Kind::Blank { .. } | Kind::Paragraph)
        {
            return Err(SyntaxError::NotItem);
        }
        // Read the marker from the source. The path's ordered number is
        // for display and can differ from the digits that were typed.
        let line = &text[first..end];
        let base = marker(line).ok_or(SyntaxError::NotItem)?;
        let rest = &line[base..];
        let task = body
            .marks
            .iter()
            .any(|m| m.kind == MarkKind::Task && (block.at + m.start) as usize == first + base);
        let after = if task {
            let tail = rest.get(3..).ok_or(SyntaxError::NotItem)?;
            if !matches!(rest.get(..3), Some("[ ]" | "[x]" | "[X]"))
                || !tail.starts_with([' ', '\t'])
            {
                return Err(SyntaxError::NotItem);
            }
            tail.trim_start_matches([' ', '\t'])
        } else {
            rest
        };
        let content = end - after.len();
        if at < content {
            return Err(SyntaxError::NotItem);
        }
        match action {
            ListAction::Continue => {
                let preferred = text
                    .find(['\r', '\n'])
                    .and_then(|i| break_at(&text[i..]))
                    .unwrap_or("\n");
                let mut insertion = format!("{preferred}{}", &text[first..content]);
                if task {
                    let at = preferred.len() + base + 1;
                    insertion.replace_range(at..at + 1, " ");
                }
                let indent = line.len() - line.trim_start_matches([' ', '\t']).len();
                let digits = line[indent..].bytes().take_while(u8::is_ascii_digit);
                let digits = indent..indent + digits.count();
                if let Ok(number) = line[digits.clone()].parse::<u32>() {
                    let next = (number + 1).min(LAST);
                    let next = format!("{next:0width$}", width = digits.len());
                    let at = preferred.len() + digits.start;
                    insertion.replace_range(at..at + digits.len(), &next);
                }
                plan.replace(at..at, insertion);
            }
            ListAction::Exit => {
                // A blank first line need not mean an empty item.
                let next = self.blocks().partition_point(|b| b.at <= block.at);
                let more = self.blocks().get(next).is_some_and(|b| {
                    b.body
                        .path
                        .get(body.path.len() - 1)
                        .is_some_and(|c| !c.opens)
                });
                let rest = &text[end..start + body.len as usize];
                if content != end || more || !rest.trim_matches([' ', '\t', '\r', '\n']).is_empty()
                {
                    return Err(SyntaxError::NotItem);
                }
                // Keep two logical breaks if the surviving CR and LF would
                // otherwise coalesce. The inserted LF completes the old CR.
                let joins = text[..first].ends_with('\r') && right.starts_with('\n');
                plan.replace(first..end, if joins { "\n" } else { "" });
            }
        }
        Ok(plan)
    }
}

fn break_at(text: &str) -> Option<&'static str> {
    ["\r\n", "\r", "\n"]
        .into_iter()
        .find(|br| text.starts_with(br))
}

fn marker(line: &str) -> Option<usize> {
    let start = line.trim_start_matches([' ', '\t']);
    let rest = if start.starts_with(['-', '*', '+']) {
        &start[1..]
    } else {
        let rest = start.trim_start_matches(|c: char| c.is_ascii_digit());
        if !(1..=9).contains(&(start.len() - rest.len())) || !rest.starts_with(['.', ')']) {
            return None;
        }
        &rest[1..]
    };
    rest.starts_with([' ', '\t'])
        .then(|| line.len() - rest.trim_start_matches([' ', '\t']).len())
}
