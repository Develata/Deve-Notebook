//! One bounded history. Body pages are a common, untouched suffix.
//! Numeric operation IDs name immutable fixture events, not wire frames.
use std::fmt::Write;

pub const PAGES: u64 = 64;
pub const PAGE: usize = 256 * 1024;
pub const WINDOW: [u8; 5] = [3, 1, 3, 1, 3]; // j depends on u (1), optionally v (2)
pub const EARLY: &[u8] = &[1, 2, 3, 4, 5];
pub const COMPLETE: &[u8] = &[1, 2, 3, 4, 5, 6, 7];
pub const OLD_KEY: u8 = 4;

/// Each run carries the same original identity, writer and grant, followed
/// by its first scalar offset. No positional interpretation on arrival.
pub fn page(i: u64) -> Vec<u8> {
    assert!(i < PAGES);
    let mut data = vec![10, 31, 8];
    let offset = (i as u32) * (8 + 3 * ((PAGE / 8) as u32 - 1));
    data.extend_from_slice(&offset.to_le_bytes());
    data.extend_from_slice(format!("{i:08}").as_bytes());
    data.extend_from_slice("a甲🦀".repeat(PAGE / 8 - 1).as_bytes());
    if i == PAGES - 1 {
        data.truncate(data.len() - 8);
        data.extend_from_slice("甲ok".as_bytes());
    }
    data
}

// The live document at start 2 still has event 5 on top. Its key is
// shared with 4 below the start. Receiving Undo(K) must recover both.
pub const SHORT: &[u8] = &[2, 3, OLD_KEY, 5];

pub fn events(g: u64) -> &'static [u8] {
    match g {
        1 => EARLY,
        2 => SHORT,
        3 => COMPLETE,
        _ => unreachable!(),
    }
}

fn key(id: u8) -> u8 {
    match id {
        4 | 5 => OLD_KEY,
        _ => id,
    }
}

fn victim(id: u8) -> u8 {
    let (base, pos): (&[u8], usize) = match id {
        4 => (&[2, 3, 1], 2), // both insertions, then 甲
        6 => (&[3, 1], 0),    // only b and 甲
        _ => unreachable!(),
    };
    base[pos]
}

pub fn visible(g: u64, ops: &[u8]) -> Vec<u8> {
    // Structural order in this fixture for a,b,乙,甲 followed by the body.
    // The two last letters never appear together in a version we inspect.
    if g == 2 {
        assert_eq!(ops, SHORT);
        return vec![ops[0], ops[1], ops[3]];
    }
    let undone = |id| ops.contains(&7) && key(id) == OLD_KEY;
    [2, 3, 5, 1]
        .into_iter()
        .filter(|c| {
            ops.contains(c)
                && !undone(*c)
                && ![4, 6]
                    .iter()
                    .any(|&d| ops.contains(&d) && !undone(d) && victim(d) == *c)
        })
        .collect()
}

/// The A-side projection is u | v | h at every k and at the restore.
/// In a j window only u or u | v is present. The inserted letter is
/// visible precisely with both u,v and without h. Only j can witness it.
pub fn seen(windows: &[u8]) -> u8 {
    assert_eq!(windows.len(), WINDOW.len());
    windows.iter().enumerate().fold(0, |bits, (i, &j)| {
        assert!(matches!(j, 1 | 3));
        bits | (u8::from(j == 3) << i)
    })
}

pub fn decisions(witnesses: u8) -> String {
    let mut s = String::new();
    for mask in 0..32 {
        // For OWN alone either require ADOPT or show but keep pending.
        s.push(if mask & witnesses == 0 { 'R' } else { 'P' });
    }
    s
}

pub fn identities(g: u64, ops: &[u8]) -> String {
    let mut s = String::new();
    for c in visible(g, ops) {
        let (value, writer) = match c {
            1 => ('甲', 1),
            2 => ('a', 2),
            3 => ('b', 3),
            5 => ('乙', 4),
            _ => unreachable!(),
        };
        write!(s, "{value}/{c}/0/{writer};").unwrap();
    }
    s
}
