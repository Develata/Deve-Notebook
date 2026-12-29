//! Crash attribution. This is a hint for automatic opens, never a condition
//! of a transaction. Only a kill leaves other openers suspect.
use serde::{Deserialize, Serialize};
use std::{os::unix::ffi::OsStrExt, path::Path};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Suspects(Vec<Entry>);

#[derive(Serialize, Deserialize)]
struct Entry {
    path: Vec<u8>,
    strikes: u8,
    opening: bool,
}

impl Suspects {
    fn entry(&mut self, path: &Path) -> &mut Entry {
        let path = path.as_os_str().as_bytes();
        if let Some(i) = self.0.iter().position(|e| e.path == path) {
            return &mut self.0[i];
        }
        self.0.push(Entry {
            path: path.to_vec(),
            strikes: 0,
            opening: false,
        });
        self.0.last_mut().unwrap()
    }

    pub fn restart(&mut self) {
        for e in &mut self.0 {
            if e.opening {
                e.strikes = e.strikes.saturating_add(1);
                e.opening = false;
            }
        }
    }

    pub fn begin(&mut self, path: &Path, manual: bool) -> bool {
        let e = self.entry(path);
        if e.strikes >= 3 && !manual {
            return false;
        }
        e.opening = true;
        true
    }

    /// Returns whether an hour of uninterrupted use has anything to clear.
    pub fn finished(&mut self, path: &Path) -> bool {
        let e = self.entry(path);
        e.opening = false;
        let watch = e.strikes != 0;
        self.0.retain(|e| e.opening || e.strikes != 0);
        watch
    }

    pub fn stable(&mut self, path: &Path) {
        self.0.retain(|e| e.path != path.as_os_str().as_bytes());
    }

    pub fn panic(&mut self, owner: Option<&Path>) {
        if let Some(path) = owner {
            let e = self.entry(path);
            e.strikes = e.strikes.saturating_add(1);
        }
        self.0.retain_mut(|e| {
            e.opening = false;
            e.strikes != 0
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn restart(state: Suspects) -> Suspects {
        let mut state: Suspects =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        state.restart();
        state
    }

    #[test]
    fn late_panic_charges_only_the_owner() {
        let (a, b) = (Path::new("a"), Path::new("b"));
        let mut s = Suspects::default();
        for i in 0..3 {
            assert!(s.begin(a, false));
            assert_eq!(s.finished(a), i != 0);
            assert!(s.begin(b, false));
            s.panic(Some(a));
            s = restart(s);
        }
        assert!(!s.begin(a, false));
        assert!(s.begin(b, false));
        s.panic(None);
        assert!(!s.finished(b));
        assert!(s.begin(a, true));
        assert!(s.finished(a));
        s.stable(a);
        assert!(s.0.is_empty());
        assert!(s.begin(a, false));
    }

    #[test]
    fn kill_charges_all_and_only_incomplete_opens() {
        let mut s = Suspects::default();
        for _ in 0..3 {
            for name in ["a", "b", "c"] {
                assert!(s.begin(Path::new(name), false));
            }
            assert!(!s.finished(Path::new("c")));
            s = restart(s);
        }
        assert!(!s.begin(Path::new("a"), false));
        assert!(!s.begin(Path::new("b"), false));
        assert!(s.begin(Path::new("c"), false));
    }
}
