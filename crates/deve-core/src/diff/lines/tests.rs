use super::*;
use crate::allocations::{snapshot, start_peak};

#[test]
fn skipped_scalar_search_needs_no_offset_tables() {
    let n = 131_073;
    let a = format!("先{}尾", "甲".repeat(n));
    let mut peaks = [0; 2];
    for (i, (m, work)) in [
        (n - DiffLimits::V1.d_max as usize - 1, 0),
        (n, DiffLimits::V1.w_max),
    ]
    .into_iter()
    .enumerate()
    {
        let b = format!("先{}尾", "乙".repeat(m));
        let mut budget = Budget {
            work,
            ..Budget::default()
        };
        let start = start_peak();
        let hunks = char_hunks(&a, &b, &mut budget, false).unwrap();
        peaks[i] = snapshot().peak - start;
        assert_eq!(
            hunks,
            [Hunk {
                pos: 1,
                del: n as u32,
                ins: 1..1 + m as u32
            }]
        );
        assert_eq!(
            (budget.work, budget.fallbacks, budget.spent),
            (work, 1, i == 1)
        );
    }
    // One offset table alone would use more than 15 KiB in either case.
    assert!(peaks.iter().all(|&n| n < 1024), "working bytes {peaks:?}");
}

#[test]
fn scalar_table_charges_one_offset_per_block() {
    let s = format!("🦀{}尾", "a".repeat(131_071));
    let n = BaseText::len(s.as_str());
    let start = start_peak();
    let indexed = Middle::new(&s, n);
    let peak = snapshot().peak - start;
    let bytes = (n as usize).div_ceil(32) * size_of::<u32>();
    assert_eq!(peak, bytes);
    for at in [0, 1, 31, 32, 33, n - 1, n] {
        let tail: String = s.chars().skip(at as usize).collect();
        assert_eq!(indexed.at(at), tail);
    }
}

#[test]
fn ascii_matching_counts_the_same_work_as_a_scalar_renaming() {
    let rename = |s: &str| {
        s.chars()
            .map(|c| match c {
                'a' => '甲',
                'b' => '乙',
                'x' => '🙂',
                _ => unreachable!(),
            })
            .collect::<String>()
    };
    for n in [0usize, 1, 7, 8, 9, 15, 16, 31, 32, 33, 4097] {
        let same = "x".repeat(n);
        let (a, b) = (format!("a{same}b"), format!("b{same}a"));
        let (l, r) = (rename(&a), rename(&b));
        for cap in [0, 1, 7, 8, 9, n as u32, u32::MAX] {
            assert_eq!(
                ascii_common(&a.as_bytes()[1..], &b.as_bytes()[1..], cap),
                cap.min(n as u32)
            );
        }
        let compare = |a: &str, b: &str, spare| {
            let mut budget = Budget {
                work: DiffLimits::V1.w_max - spare,
                ..Budget::default()
            };
            let hunks = char_hunks(a, b, &mut budget, false).unwrap();
            (hunks, budget.work, budget.spent, budget.fallbacks)
        };
        let cost = compare(&l, &r, DiffLimits::V1.w_max).1;
        for spare in [0, 1, n as u64, cost - 1, cost, cost + 1] {
            assert_eq!(
                compare(&a, &b, spare),
                compare(&l, &r, spare),
                "n={n}, spare={spare}"
            );
        }
    }
}

#[test]
fn only_older_comparisons_share_the_second_budget() {
    let mut cost = Budget::default();
    lines("Xab", "Yab", &mut cost, false).unwrap();
    assert!(cost.work > 0);
    for spare in [2 * cost.work, 2 * cost.work - 1] {
        let mut work = Comparisons::limited("Aab", "Yab", spare).unwrap();
        assert!(work.earlier("Xab", "Yab").unwrap().is_some());
        assert_eq!(
            work.earlier("Zab", "Yab").unwrap().is_some(),
            spare == 2 * cost.work
        );
    }
}

#[test]
fn lines_vs_model() {
    type Vector = (
        String,
        String,
        String,
        bool,
        u64,
        u64,
        u32,
        u32,
        Vec<(u32, u32, String)>,
    );
    let count = crate::folder_oracle::vectors("lines", |line| {
        let (name, a, b, last, left, w, fell, breaks, expected): Vector =
            serde_json::from_str(line).unwrap();
        let start = DiffLimits::V1.w_max - left;
        let mut budget = Budget {
            work: start,
            ..Budget::default()
        };
        let got = lines(&a, &b, &mut budget, last).unwrap();
        assert_eq!(
            (budget.work - start, budget.fallbacks, budget.searched),
            (w, fell, breaks),
            "{name}"
        );
        assert_eq!(got.len(), expected.len(), "{name}");
        let mut chars = b.chars();
        let mut at = 0;
        for (h, (pos, del, text)) in got.iter().map(|(h, _)| h).zip(expected) {
            assert_eq!((h.pos, h.del), (pos, del), "{name}");
            chars
                .by_ref()
                .take((h.ins.start - at) as usize)
                .for_each(drop);
            assert!(chars.by_ref().take(h.ins.len()).eq(text.chars()), "{name}");
            at = h.ins.end;
        }
    });
    assert_eq!(count, 3982);
}

fn turned(k: usize) -> (String, String) {
    let (cr, lf) = ("\r".repeat(k), "\n".repeat(k));
    (format!("a{cr}{lf}b"), format!("a{lf}{cr}b"))
}

#[test]
fn gap_limit_and_peak() {
    for (k, size, exact) in [
        (3000, 6000, true),
        (5000, 10_000, true),
        (5001, 20_004, true),
        (3000, 12_000, false),
    ] {
        let (a, b) = turned(k);
        let mut budget = Budget::default();
        let start = start_peak();
        let result = lines(&a, &b, &mut budget, exact).unwrap();
        let peak = snapshot().peak - start;
        assert_eq!(result.distance(), size);
        assert!(peak < 7_000_000, "working bytes {peak}");
        if exact {
            assert_eq!(budget.searched, (size as u32).min(10_000));
            assert_eq!(budget.work, 0);
        } else {
            assert!(budget.spent);
            assert_eq!(budget.work, 10_000_000);
        }
    }
}

#[test]
fn sum_limits_are_inclusive_and_skip_direct_conversions() {
    let (cr, lf) = ("\r".repeat(10), "\n".repeat(10));
    let a = format!("\u{feff}\n文{}", format!("{cr}{lf}字").repeat(5000));
    let prefix = format!(
        "\u{feff}{}\n文{}",
        "\r".repeat(100_001),
        format!("{lf}{cr}字").repeat(4999)
    );
    for (last, want) in [(9, 99_999), (10, 100_000), (11, 100_001)] {
        let b = format!("{prefix}{}{cr}字", "\n".repeat(last));
        let mut budget = Budget::default();
        let got = lines(&a, &b, &mut budget, true);
        assert_eq!(budget.searched, want);
        if want > 100_000 {
            assert!(matches!(got, Err(Error::TooManyChanges)));
        } else {
            assert_eq!(got.unwrap().distance(), 100_001 + u64::from(want));
        }
    }
}

#[test]
fn line_table_has_a_fixed_ceiling() {
    assert_eq!(size_of::<Line>(), 16);
    let a = "x\n".repeat(MAX_LINES);
    assert_eq!(Table::new(&a).unwrap().lines.len(), MAX_LINES);
    let b = format!("{a}x");
    assert!(Table::new(&b).is_none());
    let mut budget = Budget::default();
    assert_eq!(lines(&a, &b, &mut budget, true).unwrap().distance(), 1);
    let start = start_peak();
    assert_eq!(
        lines(&a, &a.replace('\n', "\r"), &mut budget, true)
            .unwrap()
            .distance(),
        2 * MAX_LINES as u64
    );
    assert_eq!(budget.work, 0);
    let peak = snapshot().peak - start;
    assert!(peak < 16_000_000, "direct conversion working bytes {peak}");
}
