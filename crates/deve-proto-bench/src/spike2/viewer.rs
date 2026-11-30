//! B6.7 (D41, `docs/work/1b-b6.md`, "B6.7"): the viewer text of a hot
//! document, a [`Rope`] of its visible characters, kept by the writer from
//! the changes the kernel reports (`EgWalkerText::apply_reporting`).
//!
//! The rope is built from `visible()` at hot load and checked against it
//! then and at the end of the run; a mismatch is a correctness failure.
//! The keystroke interval ends when the op's commit has returned and its
//! changes have been applied to its document's rope.

use anyhow::{Result, bail};
use deve_crdt::text::{VisibleChange, VisibleChar};
use ropey::Rope;

/// The viewer text of `visible`.
pub fn rope_of(visible: &[VisibleChar]) -> Rope {
    let s: String = visible.iter().map(|c| c.value).collect();
    Rope::from_str(&s)
}

/// Whether `rope` holds exactly the characters of `visible`, in order.
pub fn rope_equals(rope: &Rope, visible: &[VisibleChar]) -> bool {
    rope.len_chars() == visible.len() && rope.chars().zip(visible).all(|(a, b)| a == b.value)
}

/// Applies `changes` to `rope` in order, each at positions in the text as
/// it stands after the ones before it (the kernel's contract). A position
/// out of range is an error: the kernel's report and the rope disagree.
pub fn apply_changes(rope: &mut Rope, changes: &[VisibleChange]) -> Result<()> {
    for c in changes {
        match c {
            VisibleChange::Insert { pos, chars } => {
                let pos = *pos as usize;
                if pos > rope.len_chars() {
                    bail!(
                        "an insert at {pos} in a viewer text of {} characters",
                        rope.len_chars()
                    );
                }
                if let [one] = chars.as_slice() {
                    rope.insert_char(pos, one.value);
                } else {
                    let s: String = chars.iter().map(|c| c.value).collect();
                    rope.insert(pos, &s);
                }
            }
            VisibleChange::Delete { pos, len } => {
                let (pos, len) = (*pos as usize, *len as usize);
                if pos + len > rope.len_chars() {
                    bail!(
                        "a delete of {pos}..{} in a viewer text of {} characters",
                        pos + len,
                        rope.len_chars()
                    );
                }
                rope.remove(pos..pos + len);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{ActorId, CharId, OpId};

    fn vc(value: char, n: u8) -> VisibleChar {
        VisibleChar {
            id: CharId {
                op: OpId([n; 32]),
                offset: 0,
            },
            value,
            author: ActorId([0; 32]),
        }
    }

    fn ins(pos: u32, s: &str) -> VisibleChange {
        VisibleChange::Insert {
            pos,
            chars: s.chars().map(|c| vc(c, 1)).collect(),
        }
    }

    #[test]
    fn changes_apply_in_order() {
        let mut r = Rope::from_str("hello world");
        // An empty list changes nothing.
        apply_changes(&mut r, &[]).unwrap();
        assert_eq!(r.to_string(), "hello world");
        // Several deletes, each at positions after the ones before it.
        apply_changes(
            &mut r,
            &[
                VisibleChange::Delete { pos: 0, len: 1 },
                VisibleChange::Delete { pos: 3, len: 2 },
                VisibleChange::Delete { pos: 4, len: 4 },
            ],
        )
        .unwrap();
        assert_eq!(r.to_string(), "ellw");
        // Inserts, one character and several, with a multi-byte character.
        apply_changes(&mut r, &[ins(0, "h"), ins(4, "o "), ins(7, "örld")]).unwrap();
        assert_eq!(r.to_string(), "hello wörld");
        // Out of range: an error, never a silent clamp.
        assert!(apply_changes(&mut r, &[VisibleChange::Delete { pos: 11, len: 1 }]).is_err());
        assert!(apply_changes(&mut r, &[ins(99, "x")]).is_err());
    }

    #[test]
    fn a_rope_is_built_from_and_compared_with_visible() {
        let v: Vec<VisibleChar> = "añb\nc".chars().map(|c| vc(c, 2)).collect();
        let r = rope_of(&v);
        assert!(rope_equals(&r, &v));
        assert!(!rope_equals(&r, &v[..4]));
        let mut w = v.clone();
        w[1] = vc('n', 2);
        assert!(!rope_equals(&r, &w));
    }
}
