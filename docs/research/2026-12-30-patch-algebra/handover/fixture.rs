//! Values in the two middle chunks repeat, but their insertions do not.
//! Each eight-byte unit is three Unicode scalars.
pub const BYTES: usize = 256 * 1024;
pub const SCALARS: usize = BYTES / 8 * 3;
pub const N: u64 = 64;
pub const PROOF: u64 = 80;
pub const SEEN: u64 = 81;

// Two chunks per insertion (512 KiB of text). 1..=32: initial document,
// 33: delete insertion 5, 34: replace it, 35: delete again, 36: undo 35.
pub fn origin(i: u64, early: bool) -> (u8, u32) {
    assert!(i < N);
    let op = match (i, early) {
        (8..10, false) => 34,
        _ => 1 + (i / 2) as u8,
    };
    (op, (i % 2) as u32 * SCALARS as u32)
}

pub fn text(i: u64) -> Vec<u8> {
    let mut b = "a甲🦀".repeat(BYTES / 8).into_bytes();
    b[0] = b'!' + i as u8;
    b
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plan {
    First,
    Same,
    Earlier,
}

impl Plan {
    pub fn early(self) -> bool {
        self == Self::Earlier
    }

    pub fn length(self) -> u64 {
        if self.early() { N + 2 } else { N }
    }

    /// Slots 64 and 65 are two parts of the original insertion 34. No
    /// previous start cell is an independently admitted original frame.
    pub fn payload(self, i: u64) -> Vec<u8> {
        assert!(i < self.length());
        let original = i >= N;
        let slot = if original { i - N + 8 } else { i };
        let (op, off) = origin(slot, self.early() && !original);
        // role, repository, document, rules, op, author, grant, scalar offset
        let mut v = vec![u8::from(original), 23, 17, 1, op, 13, 22];
        v.extend_from_slice(&off.to_le_bytes());
        v.extend_from_slice(&text(slot));
        v
    }

    pub fn proof(self) -> &'static [u8] {
        // Complete ordinal prefixes and ordered suffixes in this fixture.
        if self.early() {
            &[32, 33, 34, 35, 36]
        } else {
            &[34, 35, 36]
        }
    }

    pub fn evidence(self) -> &'static [u8] {
        // Exact window ID and the past of j, followed by k's joined past.
        // The first source only has a different, positive review window.
        if self == Self::First {
            &[11, 3, 7]
        } else {
            &[12, 1, 7]
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "A" => Self::First,
            "B" => Self::Same,
            "C" => Self::Earlier,
            _ => unreachable!(),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::First => "A",
            Self::Same => "B",
            Self::Earlier => "C",
        }
    }
}
