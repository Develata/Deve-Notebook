//! The projection to durable .bak files. A dirty temporary name is
//! invisible on recovery however many of its bytes survive. Publishing
//! without first forcing those bytes would expose a possible torn image.
use super::*;

type Disk = BTreeMap<FileId, Backup>;

fn initial() -> Disk {
    [
        (1, "a", &[][..]),
        (2, "a", &[1, 8]),
        (3, "a", &[1, 2, 8]),
        (4, "b", &[]),
    ]
    .into_iter()
    .map(|(id, word, old)| {
        let mut b = text(word);
        b.takes.extend(old.iter().map(|&n| [n; 16]));
        ([id; 16], b)
    })
    .collect()
}

fn visible(disk: &Disk) -> Vec<String> {
    let files = inventory(disk.clone(), vec![], |_| unreachable!());
    words(&joined(files.roots).offline().collect::<Vec<_>>())
}

#[derive(Default)]
struct Model {
    stable: Disk,
    committed: bool,
    // A rename changes one visible name atomically. Unlinks are independent.
    pending: Vec<(FileId, Option<Backup>)>,
    temp: Option<Backup>,
    forced: bool,
}

impl Model {
    fn surviving(&self, mask: usize) -> Disk {
        let mut image = self.stable.clone();
        for (i, (id, b)) in self.pending.iter().enumerate() {
            if mask & (1 << i) == 0 {
                continue;
            }
            match b {
                Some(b) => {
                    image.insert(*id, b.clone());
                }
                None => {
                    image.remove(id);
                }
            }
        }
        image
    }

    fn run(mut self, id: FileId, replacement: Option<Backup>, mut crash: impl FnMut(Disk)) -> Disk {
        let files = inventory(self.stable.clone(), vec![], |_| unreachable!());
        let found = if replacement.is_some() {
            &[][..]
        } else {
            &files.found[..]
        };
        let mut new = replacement.unwrap_or_else(|| joined(files.roots));
        if self.committed {
            new.entries.clear();
        }
        let empty = new.entries.is_empty();
        let mut names_durable = false;
        let mut retired = found.is_empty();
        crash(self.stable.clone());
        replace(id, found, empty, |step| {
            use Step::*;
            match step {
                Create => {
                    self.temp = None;
                    self.forced = false;
                }
                Write { covers } => {
                    let mut b = new.clone();
                    if covers {
                        b.takes.clone_from(&files.takes);
                    }
                    self.temp = Some(b);
                }
                Flush => self.forced = true,
                Publish => {
                    assert!(self.forced, "torn publication");
                    let b = self.temp.take().unwrap();
                    if !retired {
                        assert!(b.takes.is_superset(&files.takes));
                    }
                    self.pending.push((id, Some(b)));
                }
                Remove(file) => {
                    if file == id {
                        assert!(retired, "discarded an empty successor too early");
                    } else {
                        assert!(names_durable, "no durable successor");
                    }
                    self.pending.push((file, None));
                }
                Barrier => {
                    self.stable = self.surviving(usize::MAX);
                    self.pending.clear();
                    names_durable |= self.stable.contains_key(&id);
                    retired |= found.iter().all(|old| !self.stable.contains_key(old));
                }
            }
            assert!(self.pending.len() <= 7);
            for mask in 0..(1 << self.pending.len()) {
                crash(self.surviving(mask));
            }
            Ok(())
        })
        .unwrap();
        assert!(
            self.pending.is_empty(),
            "returned before the directory sync"
        );
        self.stable
    }
}

#[test]
fn two_kills_with_independent_namespace_losses() {
    let mut cases = 0;
    for empty in [false, true] {
        // Prior generations still contain the actual text even if status
        // now says the entire file is committed.
        let verify = |disk: &Disk| {
            let offered = visible(disk);
            if empty && (disk.is_empty() || disk.values().any(|b| b.entries.is_empty())) {
                assert!(offered.is_empty(), "resurrected {offered:?}");
            } else {
                assert_eq!(offered, ["a", "b"]);
            }
        };
        let first = Model {
            stable: initial(),
            committed: empty,
            ..Default::default()
        };
        let end = first.run([5; 16], None, |after_one| {
            verify(&after_one);
            let gone = visible(&after_one).is_empty();
            let second = Model {
                stable: after_one,
                committed: empty,
                ..Default::default()
            };
            let end = second.run([6; 16], None, |after_two| {
                cases += 1;
                verify(&after_two);
                if gone {
                    assert!(visible(&after_two).is_empty());
                }
            });
            assert_eq!(end.len(), usize::from(!empty));
            verify(&end);
        });
        assert_eq!(end.len(), usize::from(!empty));
    }
    assert!(cases > 1000);
    println!("two-kill outcomes {cases}");
}

#[test]
fn a_replacement_offers_one_complete_generation_or_an_empty_file_disappears() {
    let old = initial();
    for new in [text("next"), joined(vec![])] {
        let expected = words(&new.clone().offline().collect::<Vec<_>>());
        let mut disk = old.clone();
        disk.insert([5; 16], text("old"));
        let home = Model {
            stable: disk,
            ..Default::default()
        };
        let end = home.run([5; 16], Some(new), |after| {
            let value = after
                .get(&[5; 16])
                .map(|b| words(&b.clone().offline().collect::<Vec<_>>()))
                .unwrap_or_default();
            assert!(value == ["old"] || value == expected);
        });
        assert_eq!(end.contains_key(&[5; 16]), !expected.is_empty());
        assert_eq!(end.len(), old.len() + usize::from(!expected.is_empty()));
    }
}

// Exercise the public reader on real file images. The same directory
// image can result from several cuts, including cuts in a temporary file.
#[test]
fn the_overview_offers_each_text_once_at_every_takeover_cut() {
    let mut cuts = 0;
    let mut distinct = Vec::new();
    let mut check = |disk: &Disk| {
        cuts += 1;
        if distinct.contains(disk) {
            return;
        }
        let tmp = Scratch::new();
        let files = Files::open(&tmp.0).unwrap();
        let b = example();
        let stem = prefix(b.repo, b.address);
        for (file, backup) in disk {
            let path = files.path().join(format!("{stem}{}.bak", hex(file)));
            let mut bytes = vec![];
            backup.write_with(&mut bytes, &backup.takes).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let page = files.overview().unwrap();
        assert!(page.unreadable.is_empty() && !page.more);
        let saved = files.saved(b.repo, b.address).unwrap();
        if disk.is_empty() || disk.values().any(|backup| backup.entries.is_empty()) {
            assert!(page.documents.is_empty());
            assert!(saved.texts.is_empty());
        } else {
            let [row] = page.documents.as_slice() else {
                panic!("expected one document")
            };
            assert_eq!(row.texts.len(), 2, "duplicate or lost word in {disk:?}");
            assert!(row.texts.iter().all(|t| t.perhaps && t.come == 1));
            assert_eq!(words(&saved.texts), ["a", "b"]);
        }
        distinct.push(disk.clone());
    };
    for committed in [false, true] {
        let first = Model {
            stable: initial(),
            committed,
            ..Default::default()
        };
        first.run([5; 16], None, |one| {
            check(&one);
            let second = Model {
                stable: one,
                committed,
                ..Default::default()
            };
            second.run([6; 16], None, |two| check(&two));
        });
    }
    assert!(cuts > 1000);
    println!(
        "checked {cuts} cuts in {} distinct file images",
        distinct.len()
    );
}
