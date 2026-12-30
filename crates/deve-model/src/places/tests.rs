use super::*;

#[test]
fn first_nonempty_stage_keeps_original_coordinates_and_overlaps() {
    let (stage, hits) = find("AA\naaa", "aa", Some(1), 2).unwrap();
    assert_eq!(stage, Stage::Exact);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[1].start, Place { row: 2, column: 2 });
    assert_eq!(hits[1].end, Place { row: 2, column: 4 });
    let (_, hits) = find("a\n\n\n\na\na", "a", Some(5), 2).unwrap();
    assert_eq!((hits[0].start.row, hits[1].start.row), (5, 6));

    let (stage, hits) = find("🙂ß\r\n\t水", "SS 水", None, 1).unwrap();
    assert_eq!(stage, Stage::Folded);
    assert_eq!(hits[0].start, Place { row: 1, column: 2 });
    assert_eq!(hits[0].end, Place { row: 2, column: 3 });
    assert_eq!(find("ß", "S", None, 1).unwrap().0, Stage::None);
    assert!(find("", &"a".repeat(MAX_QUERY + 1), None, 1).is_none());
    assert!(find("", "a", None, MAX_RESULTS + 1).is_none());
}

#[test]
fn near_ranks_cost_before_proximity_and_aligns_both_ends() {
    let (stage, hits) = find("abxxefgh\n🙂abdefgh\nab文cdefgh", "abcdefgh", Some(1), 2).unwrap();
    assert_eq!(stage, Stage::Near);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].start, Place { row: 2, column: 2 });
    assert_eq!(hits[0].end, Place { row: 2, column: 9 });
    assert_eq!(hits[1].start, Place { row: 3, column: 1 });
    assert_eq!(hits[1].end, Place { row: 3, column: 10 });
    assert_eq!(find("abc", "abcd", None, 1).unwrap().0, Stage::Near);
    assert_eq!(find("ab", "abc", None, 1).unwrap().0, Stage::None);
    assert_eq!(find("ab", "abcd", None, 1).unwrap().0, Stage::None);
}

// Independently compute each column of scalar Levenshtein distance.
// Cross full and partial words, including a carry through a repeated run.
#[test]
fn both_myers_boundaries_agree_with_scalar_distance() {
    for m in [1, 4, 63, 64, 65, 127, 128, 129, MAX_QUERY] {
        for unit in ["a", "é水🙂a"] {
            let q: Vec<_> = unit.chars().cycle().take(m).collect();
            let mut pattern = Pattern::new(&q);
            for fixed in [false, true] {
                pattern.reset(m);
                let mut row: Vec<_> = (0..=m).collect();
                let input = "xx".chars().chain(q.iter().copied()).chain("y🙂a".chars());
                for c in input {
                    let mut diagonal = row[0];
                    row[0] += usize::from(fixed);
                    for (i, &letter) in q.iter().enumerate() {
                        let cost =
                            (diagonal + usize::from(letter != c)).min(1 + row[i].min(row[i + 1]));
                        diagonal = row[i + 1];
                        row[i + 1] = cost;
                    }
                    assert_eq!(pattern.step(c, fixed), row[m], "m={m}, fixed={fixed}");
                }
            }
        }
    }
}
