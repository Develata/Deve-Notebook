use super::spelling::{Rules, markdown, proposals};
use super::*;
use crate::folder_oracle::vectors;
use serde_json::Value;
use std::path::Path;

fn id(i: u64) -> FileId {
    FileId {
        inode: i,
        birth: Some(Time {
            seconds: i as i64,
            nanos: 0,
        }),
    }
}

#[test]
fn a_renamed_link_does_not_take_an_unmoved_links_home() {
    let a = doc(1, "a.md");
    let mut b = doc(2, "b.md");
    b.file = a.file;
    b.hash = a.hash;
    let listing = Listing {
        entries: vec![file(1, "b.md"), file(1, "c.md")],
        times: vec![],
    };
    let pairs = listing.pair(&listing, &[a, b], true).unwrap();
    assert_eq!(pairs.at, [Some((1, false)), Some((0, false))]);
}

#[test]
fn interrupted_publish_owns_the_staged_file_also_without_identity() {
    for identity in [true, false] {
        let mut owner = doc(1, "a");
        owner.staged = Some((id(3), [3; 32]));
        let listing = Listing {
            entries: vec![file(3, "b")],
            times: vec![],
        };
        let records = [doc(2, "b"), owner];
        assert_eq!(
            listing.pair(&listing, &records, identity).unwrap().at,
            [None, Some((0, false))]
        );
    }
}

#[test]
fn non_unique_text_is_not_enough() {
    let mut second = doc(2, "b");
    second.hash = Some([1; 32]);
    let mut changed = file(1, "c");
    changed.file = id(3);
    let listing = Listing {
        entries: vec![changed],
        times: vec![],
    };
    let records = [doc(1, "a"), second];
    for identity in [true, false] {
        assert_eq!(
            listing.pair(&listing, &records, identity).unwrap().at,
            [None, None]
        );
    }
}

fn doc(i: u64, name: &str) -> Record {
    let at = Place {
        parent: NodeId::ROOT,
        name: name.into(),
    };
    Record {
        node: NodeId::from_u64(i),
        kind: NodeKind::Doc,
        chosen_for: Some(at.clone()),
        at,
        file: id(i),
        hash: Some([i as u8; 32]),
        staged: None,
        rename: None,
        gone: false,
    }
}

fn file(i: u64, name: &str) -> Entry {
    Entry {
        parent: None,
        name: name.into(),
        kind: NodeKind::Doc,
        file: id(i),
        hash: Some([i as u8; 32]),
    }
}

#[test]
fn names_vs_model() {
    let n = |v: &Value| v.as_u64().unwrap();
    let place = |v: &Value| Place {
        parent: NodeId::from_u64(n(&v[0])),
        name: v[1].as_str().unwrap().into(),
    };
    let hash = |v: &Value| v.as_u64().map(|i| [u8::try_from(i).unwrap(); 32]);
    let kind = |v: &Value| {
        if v.is_null() {
            NodeKind::Dir
        } else {
            NodeKind::Doc
        }
    };
    let count = vectors("names", |line| {
        let v: Value = serde_json::from_str(line).unwrap();
        let records: Vec<_> = v[1]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| Record {
                node: NodeId::from_u64(n(&r[0])),
                at: place(&r[1]),
                kind: kind(&r[3]),
                file: id(n(&r[2])),
                hash: hash(&r[3]),
                staged: r[4]
                    .as_array()
                    .map(|s| (id(n(&s[0])), hash(&s[1]).unwrap())),
                rename: r[5].as_array().map(|t| Rename {
                    to: place(&t[0]),
                    for_place: place(&t[1]),
                }),
                gone: r[6].as_bool().unwrap(),
                chosen_for: r[7].as_array().map(|_| place(&r[7])),
            })
            .collect();
        let listing = Listing {
            entries: v[2]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| Entry {
                    parent: e[0].as_u64().map(|p| p as usize),
                    name: e[1].as_str().unwrap().into(),
                    file: id(n(&e[2])),
                    kind: kind(&e[3]),
                    hash: hash(&e[3]),
                })
                .collect(),
            times: vec![],
        };
        let pairs = listing
            .pair(&listing, &records, v[0].as_bool().unwrap())
            .unwrap();
        assert_eq!(serde_json::to_value(&pairs.at).unwrap(), v[3], "{line}");
        for (r, owner) in pairs.at.iter().enumerate() {
            if let Some((i, _)) = owner {
                assert_eq!(pairs.owner[*i], Some(r));
            }
        }
    });
    assert!(count >= 19_000, "{count}");
}

#[test]
fn dot_gitignore_and_markdown() {
    let rules = Rules::parse(
        "\u{feff}/root.md\r\nfoo/\n!foo/ok.md\n**/private*\n!**/private1.md\n\\!file\n",
    )
    .unwrap();
    for path in [
        ".deve/a.md",
        "here/.other/ok.md",
        ".a.md",
        "x/foo/ok.md",
        "root.md",
        "x/private.md",
        "!file",
    ] {
        assert!(rules.ignored(Path::new(path), false), "{path}");
    }
    for path in [
        "x/root.md",
        "private1.md",
        "dir/foo",
        "a.MD",
        "f/private1.md",
    ] {
        assert!(!rules.ignored(Path::new(path), false), "{path}");
    }
    assert!(rules.ignored(Path::new("foo"), true));
    assert!(markdown("文.Md") && markdown("x.MD"));
    assert!(!markdown("x.md~") && !markdown("x.txt") && !markdown("ŵ😀"));
}

#[test]
fn portable_names_do_not_encode_a_binding() {
    let who = NodeId([0xab; 32]);
    let choices = |s: &str| {
        proposals(who, NodeKind::Doc, s, false)
            .take(3)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        choices("a.txt"),
        ["a.txt.md", "a.txt (abababab).md", "a.txt (ababababab).md"]
    );
    assert_eq!(choices("x (abcdef00).md")[0], "x (abcdef00).md");
    assert_eq!(choices("文.MD")[0], "文.MD");
    for name in [
        "con", "a\\b.md", "a\u{1f}b", "x.", "x ", "LPT1.bak", "COM².md", "aux.MD", "a?b", "a:b",
        "a/b",
    ] {
        assert!(choices(name)[0].ends_with(" (abababab).md"), "{name}");
    }
    assert_eq!(
        proposals(who, NodeKind::Doc, "x\u{378}", true)
            .next()
            .unwrap(),
        "x_ (abababab).md"
    );
    for s in proposals(who, NodeKind::Dir, &"甲".repeat(200), false) {
        assert!((253..=255).contains(&s.len()));
        assert!(!s.ends_with(".md"));
    }
}

#[test]
fn exact_home_for_hard_links_and_birth_for_reused_numbers() {
    let mut listing = Listing {
        entries: vec![file(1, "a"), file(1, "b")],
        times: vec![],
    };
    let run = |l: &Listing| l.pair(l, &[doc(1, "b")], true).unwrap().at[0];
    assert_eq!(run(&listing), Some((1, false)));
    listing.entries[1].name = "c".into();
    assert_eq!(run(&listing), Some((0, false)));
    for entry in &mut listing.entries {
        entry.hash = None;
        entry.file.birth = id(2).birth;
    }
    assert_eq!(run(&listing), None);
    listing.entries[0].file.birth = id(0).birth;
    assert_eq!(run(&listing).is_some(), cfg!(target_os = "macos"));
    listing.entries[0].file.birth = None;
    assert_eq!(run(&listing), None);
    let again = Listing {
        times: vec![id(5).birth.unwrap()],
        ..Default::default()
    };
    assert!(again.pair(&Listing::default(), &[], true).is_none());
}

#[test]
fn the_place_is_the_one_the_name_was_chosen_for() {
    let mut r = doc(1, "a.md");
    let new = doc(1, "b.md").at;
    let other = doc(1, "c.md").at;
    assert!(r.found(&new, Some(&r.at)).move_node);
    let found = r.found(&new, Some(&other));
    assert!(found.conflict && !found.move_node && found.chosen_for.is_none());
    r.chosen_for = found.chosen_for;
    assert!(!r.found(&new, Some(&r.at)).move_node);
    r.rename = Some(Rename {
        to: new.clone(),
        for_place: r.at.clone(),
    });
    assert_eq!(r.found(&new, Some(&other)).chosen_for, Some(r.at.clone()));
    assert!(!r.found(&other, None).move_node);
    r.gone = true;
    assert!(r.found(&other, None).move_node);
}

#[test]
fn two_observations_and_no_old_file() {
    let check = |sec, done, deleted, pending| {
        missing(Some(Duration::from_secs(sec)), done, deleted, pending)
    };
    assert_eq!(missing(None, true, false, false), Missing::First);
    assert_eq!(check(9, true, false, false), Missing::Wait);
    assert_eq!(check(11, false, false, false), Missing::Wait);
    assert_eq!(check(10, true, false, false), Missing::Trash);
    assert_eq!(check(10, true, false, true), Missing::Keep);
    assert_eq!(check(10, true, true, true), Missing::Forget);
}

#[test]
fn halt_only_once_across_portions() {
    let mut s = Scan {
        same_folder: true,
        cohort: 20,
        missing: 10,
        changes: 2,
        new: 4,
        first_miss: false,
        answered: false,
    };
    assert!(s.portion(2).unwrap().deferred);
    s.missing += 1;
    assert_eq!(s.portion(2), Err(Halt::ManyMissing));
    s.cohort = 9;
    s.missing = 8;
    assert!(s.portion(2).is_ok());
    s.cohort = 2;
    s.missing = 2;
    assert_eq!(s.portion(2), Err(Halt::ManyMissing));
    s.missing = 0;
    s.changes = 3;
    assert_eq!(s.portion(2), Err(Halt::ManyNames));
    s.answered = true;
    assert!(s.portion(2).unwrap().keep_answer);
    s.changes = 0;
    s.new = 0;
    s.first_miss = true;
    assert!(s.portion(2).unwrap().keep_answer);
    s.first_miss = false;
    assert!(!s.portion(2).unwrap().keep_answer);
    s.same_folder = false;
    assert_eq!(s.portion(2), Err(Halt::Folder));
}

#[test]
fn existing_files_then_smaller_id_first() {
    let order = |i| (NodeId([i; 32]), NodeKind::Doc, "计划");
    for input in [[order(2), order(1)], [order(1), order(2)]] {
        let choices = spelling::first_names(input, Default::default());
        assert_eq!(choices[&order(1).0].as_deref(), Some("计划.md"));
        assert_eq!(choices[&order(2).0].as_deref(), Some("计划 (02020202).md"));
        let taken = ["计划.md".into(), "计划 (01010101).md".into()].into();
        let choices = spelling::first_names(input, taken);
        assert_eq!(
            choices[&order(1).0].as_deref(),
            Some("计划 (0101010101).md")
        );
    }
}
