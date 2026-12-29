//! Crash attribution. This is a hint for automatic opens, never a condition
//! of a transaction. Only a kill leaves other openers suspect.
use crate::key_file::Publish;
use deve_local::key_file::{Directory, check_private_file};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    os::unix::ffi::OsStrExt,
    path::Path,
    sync::{Arc, Mutex, TryLockError},
    time::{Duration, Instant},
};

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

const NAME: &std::ffi::CStr = c".deve-suspects.json";
const TEMP: &[u8] = b".deve-suspects-";
const LIMIT: u64 = 1024 * 1024;

/// The lock on the directory lives as long as the process. Openers and the
/// panic hook must serialize replacement of *this file alone*. No commit,
/// read, peer exchange or comparison ever consults it.
pub(super) struct File {
    directory: Directory,
    state: Mutex<Suspects>,
}

impl File {
    pub fn open(directory: Directory) -> Arc<Self> {
        let _ = directory.clean_temps(TEMP);
        let state = match Self::read(&directory) {
            Ok(mut s) => {
                if s.0.iter().any(|e| e.opening) {
                    s.restart();
                    let _ = Self::save(&directory, &s);
                }
                s
            }
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    let _ = directory.unlink(NAME);
                }
                Suspects::default()
            }
        };
        Arc::new(Self {
            directory,
            state: Mutex::new(state),
        })
    }

    fn read(directory: &Directory) -> io::Result<Suspects> {
        let file = directory.open_read(NAME)?;
        check_private_file(&file)?;
        let mut bytes = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > LIMIT {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    fn save(directory: &Directory, state: &Suspects) -> io::Result<()> {
        if state.0.is_empty() {
            return directory.unlink(NAME);
        }
        let bytes = serde_json::to_vec(state)?;
        if bytes.len() as u64 > LIMIT {
            return directory.unlink(NAME);
        }
        let (temp, mut file) = directory.create_temp(TEMP)?;
        check_private_file(&file)?;
        file.write_all(&bytes)?;
        // Deliberately no durability barrier. Losing a hint can only
        // change when the user needs to ask for a store by name.
        directory.rename(temp.name(), NAME)
    }

    pub fn begin(&self, path: &Path, manual: bool) -> bool {
        let mut state = self.state.lock().expect("crash record");
        if !state.begin(path, manual) {
            return false;
        }
        let _ = Self::save(&self.directory, &state);
        true
    }

    pub fn finished(&self, path: &Path) -> bool {
        let mut state = self.state.lock().expect("crash record");
        let watch = state.finished(path);
        let _ = Self::save(&self.directory, &state);
        watch
    }

    pub fn stable(&self, path: &Path) {
        let mut state = self.state.lock().expect("crash record");
        state.stable(path);
        let _ = Self::save(&self.directory, &state);
    }

    pub fn abort(&self, owner: Option<&Path>) -> ! {
        // Let a concurrent replacement finish. Never wait indefinitely
        // for a thread that may itself be panicking. Hold through abort:
        // no other opener can overwrite the last attribution.
        let until = Instant::now() + Duration::from_millis(100);
        loop {
            match self.state.try_lock() {
                Ok(mut s) => {
                    s.panic(owner);
                    let _ = Self::save(&self.directory, &s);
                    std::process::abort();
                }
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::yield_now(),
                _ => std::process::abort(),
            }
        }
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
