//! Count returns of a short passage, including ones that cross the
//! edge of a change. Non-overlapping matches can carry their phase an
//! arbitrary distance through a periodic passage ("aa" in "aaaa...").
use super::*;
use std::cell::OnceCell;

struct Kept {
    old: u32,
    new: u32,
    len: u32,
}

pub(super) struct Returns<'a> {
    old: Windows<'a>,
    new: Windows<'a>,
    script: &'a Script,
    kept: OnceCell<Vec<Kept>>,
    trace: usize,
}

impl<'a> Returns<'a> {
    pub fn new(n: &'a str, e: &'a str, script: &'a Script, trace: usize) -> Self {
        Self {
            old: Windows::new(n, trace),
            new: Windows::new(e, trace),
            script,
            trace,
            kept: OnceCell::new(),
        }
    }

    fn unchanged(&self) -> Vec<Kept> {
        // One pass through N and E to turn scalar offsets into byte
        // ranges. No second text and no per-character index.
        let mut base = self.old.text.chars();
        let (mut old, mut new, mut pos) = (0u32, 0u32, 0u32);
        let mut kept = Vec::new();
        for (h, _, ins) in self.script.inserted(self.new.text) {
            let before = base.as_str().len();
            base.by_ref().take((h.pos - pos) as usize).for_each(drop);
            let len = (before - base.as_str().len()) as u32;
            if len != 0 {
                kept.push(Kept { old, new, len });
            }
            base.by_ref().take(h.del as usize).for_each(drop);
            old += (before - base.as_str().len()) as u32;
            new += len + ins.len() as u32;
            pos = h.pos + h.del;
        }
        if !base.as_str().is_empty() {
            kept.push(Kept {
                old,
                new,
                len: base.as_str().len() as u32,
            });
        }
        kept
    }

    pub fn brings_back(&self, piece: &str, budget: &mut Budget) -> bool {
        let (n, e) = (self.old.text, self.new.text);
        if piece.len() >= self.trace {
            // Long passages can also come back as an arbitrary run of
            // trace bytes, checked against both complete texts.
            budget.read(n.chars().count() + e.chars().count());
            return !budget.spent && self.new.brings_back(&self.old, piece);
        }
        let (mut x, mut y) = (0, 0);
        let mut extra = 0i64;
        for run in self.kept.get_or_init(|| self.unchanged()) {
            let (a, b, len) = (run.old as usize, run.new as usize, run.len as usize);
            let gap = &n[a..a + len];
            let left = if a == 0 && b == 0 {
                Some(0)
            } else {
                edge(gap, piece, false, budget)
            };
            if budget.spent {
                return false;
            }
            let Some(left) = left else { continue };
            let right = if a + len == n.len() && b + len == e.len() {
                Some(len)
            } else {
                edge(gap, piece, true, budget)
            };
            if budget.spent {
                return false;
            }
            let Some(right) = right else { continue };
            if left >= right {
                continue;
            }
            extra += difference(&n[x..a + left], &e[y..b + left], piece, budget);
            if budget.spent {
                return false;
            }
            // No occurrence crosses either cut. Greedy matching starts
            // afresh at both. The equal middle cancels exactly.
            (x, y) = (a + right, b + right);
        }
        extra + difference(&n[x..], &e[y..], piece, budget) > 0
    }
}

fn difference(n: &str, e: &str, piece: &str, budget: &mut Budget) -> i64 {
    budget.read(n.chars().count() + e.chars().count());
    if budget.spent {
        return 0;
    }
    e.matches(piece).count() as i64 - n.matches(piece).count() as i64
}

fn edge(gap: &str, piece: &str, backwards: bool, budget: &mut Budget) -> Option<usize> {
    let radius = piece.len() - 1;
    if radius == 0 {
        return Some(if backwards { gap.len() } else { 0 });
    }
    // Every match crossing a cut has at most radius bytes on either
    // side. Extend the search when the text repeats across the cut.
    let width = gap.len();
    for distance in (radius..width).step_by(radius) {
        let cut = if backwards {
            gap.floor_char_boundary(width - distance)
        } else {
            gap.ceil_char_boundary(distance)
        };
        if cut < radius || cut + radius > width {
            break;
        }
        let region =
            &gap[gap.floor_char_boundary(cut - radius)..gap.ceil_char_boundary(cut + radius)];
        budget.read(region.chars().count());
        if budget.spent {
            break;
        }
        if !region.contains(piece) {
            return Some(cut);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    #[test]
    fn repeated_runs_and_crossing_the_change() {
        let original = "abc ".repeat(12_500);
        let changed = format!("{original}end");
        let mut budget = Budget::default();
        let script = lines(&original, &changed, &mut budget, true).unwrap();
        let returns = Returns::new(&original, &changed, &script, 24);
        let before = budget.work;
        for _ in 0..120 {
            assert!(!returns.brings_back("xyz", &mut budget));
        }
        assert!(budget.work - before < 2_000);
        for n in 1..101 {
            let a = format!("x{}b", "a".repeat(n));
            let b = format!("xa{}b", "a".repeat(n));
            let mut budget = Budget::default();
            let script = lines(&a, &b, &mut budget, true).unwrap();
            let delta = Returns::new(&a, &b, &script, 24);
            assert_eq!(delta.brings_back("aa", &mut budget), n % 2 == 1);
        }
    }

    #[test]
    fn charge_the_changed_scalars_exactly_at_the_limit() {
        let script = lines("ab", "a文文文b", &mut Budget::default(), true).unwrap();
        let r = Returns::new("ab", "a文文文b", &script, 24);
        for spare in [3, 2] {
            let mut budget = Budget::default();
            budget.read(10_000_000 - spare);
            r.brings_back("x", &mut budget);
            assert_eq!(budget.spent, spare < 3);
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn short_counts_agree_with_whole_strings(
            a in "[abé文\\r\\n]{0,96}", b in "[abé文\\r\\n]{0,96}",
            middle in "[abé文]{0,32}", piece in "[abé文\\r\\n]{1,7}") {
            let n = format!("{a}{middle}{b}{middle}{a}");
            let e = format!("{a}{b}{middle}{a}");
            let mut budget = Budget::default();
            let script = lines(&n, &e, &mut budget, true).unwrap();
            let delta = Returns::new(&n,&e,&script,24);
            let got = delta.brings_back(&piece, &mut budget);
            prop_assert!(!budget.spent);
            prop_assert_eq!(got, e.matches(&piece).count() > n.matches(&piece).count());
        }
    }
}
