use super::{Budget, Error, Hunk, Raw, char_hunks};

pub(super) fn alone(a: &str, b: &str) -> bool {
    let text = |c: &u8| !matches!(c, b'\r' | b'\n');
    a.bytes().filter(text).eq(b.bytes().filter(text))
}

pub(super) fn compare(
    a: &str,
    b: &str,
    raw: &mut Raw,
    budget: &mut Budget,
    exact: bool,
) -> Result<(), Error> {
    let other = |c| !matches!(c, '\r' | '\n');
    let (mut x, mut y) = (0, 0);
    for (old, new) in a.split(other).zip(b.split(other)) {
        if old != new {
            let (l, r) = (old.as_bytes(), new.as_bytes());
            if l.is_empty()
                || r.is_empty()
                || !l.iter().any(|c| c == &r[0]) && !r.iter().any(|c| c == &l[0])
            {
                raw.push(Hunk {
                    pos: x,
                    del: l.len() as u32,
                    ins: y..y + r.len() as u32,
                });
            } else if l.len() < r.len() && contained(l, r) {
                direct(l, r, x, y, raw, false);
            } else if r.len() < l.len() && contained(r, l) {
                direct(r, l, y, x, raw, true);
            } else {
                raw.append(char_hunks(old, new, budget, exact)?, x, y);
            }
        }
        x += old.len() as u32 + 1;
        y += new.len() as u32 + 1;
    }
    Ok(())
}

fn contained(short: &[u8], long: &[u8]) -> bool {
    let mut iter = long.iter();
    short.iter().all(|x| iter.any(|y| x == y))
}

/// Greedy subsequence, as in the model. Prove containment before emitting
/// any hunk, so a long failed attempt needs no scratch buffer.
fn direct(short: &[u8], long: &[u8], a: u32, b: u32, raw: &mut Raw, delete: bool) {
    let mut i = 0;
    for (j, c) in long.iter().enumerate() {
        if short.get(i) == Some(c) {
            i += 1;
        } else {
            let (x, y) = (a + i as u32, b + j as u32);
            raw.push(if delete {
                Hunk {
                    pos: y,
                    del: 1,
                    ins: x..x,
                }
            } else {
                Hunk {
                    pos: x,
                    del: 0,
                    ins: y..y + 1,
                }
            });
        }
    }
}

/// A matched break is a byte. Compare eight at once on long diagonals.
pub(super) fn common(a: &[u8], b: &[u8]) -> u32 {
    let mut count = 0;
    for (l, r) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        if l != r {
            break;
        }
        count += 8;
    }
    count += a[count..]
        .iter()
        .zip(&b[count..])
        .take_while(|(l, r)| l == r)
        .count();
    count as u32
}
