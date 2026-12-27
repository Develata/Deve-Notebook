//! Two independent buffers save in place, replace by rename or
//! keep a descriptor across one or more publishes.
use super::{P, Rng};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write as _},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

struct Handle {
    file: File,
    age: usize,
    // An editor itself replaced or unlinked this name. A later
    // write through its old handle has no remaining name to save.
    unlinked: bool,
}

fn tags(text: &str) -> BTreeSet<u64> {
    text.split("(a")
        .skip(1)
        .filter_map(|s| s.split([' ', ')']).next()?.parse().ok())
        .collect()
}

pub(super) struct Outside {
    // An editor removed this passage from its own loaded buffer.
    pub(super) deleted: BTreeSet<u64>,
    root: PathBuf,
    rng: Rng,
    buffers: [Option<String>; 2],
    held: Vec<Handle>,
    // Exclude only saves that another editor removed or wrote over.
    pub(super) live: BTreeSet<String>,
    number: usize,
    pub(super) log: Vec<String>,
}
impl Outside {
    pub(super) fn new(root: &Path, seed: u64) -> Self {
        Self {
            root: root.to_path_buf(),
            deleted: BTreeSet::new(),
            rng: Rng(seed ^ 0x00ab_cdef),
            buffers: [None, None],
            held: vec![],
            live: BTreeSet::new(),
            number: 0,
            log: vec![],
        }
    }

    pub(super) fn release(&mut self) {
        self.held.clear()
    }

    pub(super) fn step(&mut self, ask: bool, edits: usize) {
        // Without an open-file query release within the ten minute
        // interval in the contract. One step is 31 seconds.
        for handle in &mut self.held {
            handle.age += 1;
        }
        if !ask {
            self.held.retain(|h| h.age < 10);
        }
        for _ in 0..edits {
            self.act();
        }
    }
    fn content(p: &Path) -> Option<String> {
        match std::fs::read_to_string(p) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("cannot load {}: {e}", p.display()),
        }
    }
    fn overwritten(&mut self, p: &Path) {
        if let Some(text) = Self::content(p) {
            self.live.remove(&text);
        }
        if let Ok(m) = std::fs::symlink_metadata(p)
            && m.nlink() == 1
        {
            for held in &mut self.held {
                if held.file.metadata().unwrap().ino() == m.ino() {
                    held.unlinked = true;
                }
            }
        }
    }
    fn token(&mut self) -> String {
        self.number += 1;
        if self.rng.chance(50) {
            format!("[s{}]", self.number)
        } else {
            format!("[s{} {}]", self.number, self.rng.words())
        }
    }
    fn change(&mut self, text: &str) -> String {
        let token = self.token();
        let mut lines: Vec<_> = text.split('\n').map(str::to_owned).collect();
        if lines.len() > 2 && self.rng.chance(25) {
            let i = self.rng.below(lines.len() - 1);
            lines.remove(i);
        }
        let i = self.rng.below(lines.len());
        if self.rng.chance(50) {
            lines.insert(i, token);
        } else {
            lines[i].push_str(&token);
        }
        lines.join("\n")
    }
    fn save(&mut self, p: &Path, b: usize, way: usize) {
        if self.rng.chance(50) || self.buffers[b].is_none() {
            self.buffers[b] = Self::content(p);
        }
        let Some(old) = self.buffers[b].clone() else {
            return;
        };
        let text = self.change(&old);
        if way < 3 {
            // In place. Truncate and write the whole text.
            if let Some(was) = Self::content(p) {
                self.live.remove(&was);
            }
            std::fs::write(p, &text).unwrap();
            self.log.push(format!("in place {b} {text:?}"));
        } else if way < 5 {
            let t = self.root.join(".tmp-save");
            std::fs::write(&t, &text).unwrap();
            self.overwritten(p);
            std::fs::rename(&t, p).unwrap();
            self.log.push(format!("rename {b} {text:?}"));
        } else {
            let back = self.root.join("notes.md~");
            if std::fs::rename(p, &back).is_err() {
                return;
            }
            std::fs::write(p, &text).unwrap();
            self.overwritten(&back);
            std::fs::remove_file(&back).unwrap();
            self.log.push(format!("backup {b} {text:?}"));
        }
        self.deleted.extend(tags(&old).difference(&tags(&text)));
        self.live.insert(text.clone());
        self.buffers[b] = Some(text);
    }
    fn late(&mut self) {
        if self.held.is_empty() {
            return;
        }
        let i = self.rng.below(self.held.len());
        let token = self.token();
        let Handle {
            file: f, unlinked, ..
        } = &mut self.held[i];
        let mut was = String::new();
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_to_string(&mut was).unwrap();
        let text = format!("{token}\n{was}");
        f.seek(SeekFrom::Start(0)).unwrap();
        f.set_len(0).unwrap();
        f.write_all(text.as_bytes()).unwrap();
        let m = f.metadata().unwrap();
        self.live.remove(&was);
        if m.nlink() == 0 && *unlinked {
            return;
        }
        self.log
            .push(format!("late write, links {} {text:?}", m.nlink()));
        self.live.insert(text);
    }
    pub(super) fn act(&mut self) {
        let p = self.root.join(P);
        let kind = self.rng.below(12);
        let b = self.rng.below(self.buffers.len());
        match kind {
            0 | 1 => {
                self.buffers[b] = Self::content(&p);
                self.log.push(format!("load {b}"));
            }
            2..=7 => self.save(&p, b, kind - 2),
            8 | 9 => {
                if self.held.len() < 2
                    && let Ok(f) = OpenOptions::new().read(true).write(true).open(&p)
                {
                    self.held.push(Handle {
                        file: f,
                        age: 0,
                        unlinked: false,
                    });
                    self.log.push("hold".into());
                }
            }
            10 => self.late(),
            _ => {
                if self.rng.chance(40) && p.exists() {
                    self.overwritten(&p);
                    std::fs::remove_file(&p).unwrap();
                    self.log.push("remove".into());
                } else {
                    self.held.pop();
                    self.log.push("close".into());
                }
            }
        }
    }
}
