//! A layout has no authority over the recovery directory or the local pin.
use deve_shell::{Mode, Tab, Workspace};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
    },
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

type Id = [u8; 32];
const LIMIT: u64 = 1 << 20;
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    version: u64,
    pub windows: Vec<Window>,
    pub recent: Vec<(Id, Vec<u8>, u64)>,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            version: 1,
            windows: vec![],
            recent: vec![],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub repo: Id,
    pub path: Vec<u8>,
    pub frame: [f64; 4],
    pub mini: bool,
    pub sidebar: bool,
    pub pinned: bool,
    pub folders: Vec<Id>,
    pub tabs: Vec<SavedTab>,
    pub front: Option<Id>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SavedTab {
    id: Id,
    mode: u8,
    names: [Option<(Id, u32)>; 6],
    backward: bool,
}
const MODES: [Mode; 4] = [Mode::Live, Mode::Source, Mode::Preview, Mode::Split];
impl Window {
    pub fn new(repo: Id, path: &Path, frame: [f64; 4], mini: bool, w: Workspace) -> Self {
        Self {
            repo,
            path: path.as_os_str().as_bytes().to_vec(),
            frame,
            mini,
            sidebar: w.sidebar,
            pinned: w.pinned,
            folders: w.folders,
            front: w.front,
            tabs: w
                .tabs
                .into_iter()
                .map(|t| SavedTab {
                    id: t.id,
                    mode: MODES.iter().position(|m| *m == t.mode).unwrap() as u8,
                    names: t.names,
                    backward: t.backward,
                })
                .collect(),
        }
    }
    pub fn workspace(&self) -> Workspace {
        Workspace {
            sidebar: self.sidebar,
            pinned: self.pinned,
            folders: self.folders.clone(),
            front: self.front,
            tabs: self
                .tabs
                .iter()
                .map(|t| Tab {
                    id: t.id,
                    mode: MODES[t.mode as usize],
                    names: t.names,
                    backward: t.backward,
                })
                .collect(),
        }
    }
}

pub fn path(bytes: &[u8]) -> PathBuf {
    std::ffi::OsString::from_vec(bytes.to_vec()).into()
}
fn valid_path(bytes: &[u8]) -> bool {
    let p = path(bytes);
    p.is_absolute()
        && p.parent().is_some()
        && bytes.len() <= 4096
        && !bytes.contains(&0)
        && !bytes.split(|b| *b == b'/').any(|c| c == b".." || c == b".")
}
impl Layout {
    pub fn newer(&self) -> bool {
        self.version > 1
    }
    fn valid(&self) -> bool {
        let mut repos = BTreeSet::new();
        let mut recent = BTreeSet::new();
        self.version == 1
            && self.recent.len() <= 10
            && self
                .recent
                .iter()
                .all(|(r, p, _)| recent.insert(*r) && valid_path(p))
            && self.windows.len() <= 64
            && self.windows.iter().all(|w| {
                let mut ids = BTreeSet::new();
                let mut node = |id: Id| !deve_model::NodeId(id).is_reserved() && ids.insert(id);
                repos.insert(w.repo)
                    && valid_path(&w.path)
                    && w.frame.iter().all(|x| x.is_finite() && x.abs() < 1e6)
                    && (640.0..=16384.).contains(&w.frame[2])
                    && (400.0..=16384.).contains(&w.frame[3])
                    && w.folders.len() <= 4096
                    && w.folders.iter().all(|&id| node(id))
                    && w.tabs.len() <= 1024
                    && w.tabs.iter().all(|t| node(t.id) && t.mode < 4)
                    && w.front
                        .map_or(w.tabs.is_empty(), |id| w.tabs.iter().any(|t| t.id == id))
            })
    }
    pub fn read(dir: &Path) -> Self {
        let file = dir.join("layout.json");
        let load = || {
            let meta = file.symlink_metadata().ok()?;
            if !meta.is_file() || meta.len() > LIMIT {
                return None;
            }
            let mut buf = Vec::new();
            fs::File::open(&file)
                .ok()?
                .take(LIMIT + 1)
                .read_to_end(&mut buf)
                .ok()?;
            if buf.len() as u64 > LIMIT {
                return None;
            }
            // Probe the envelope before applying v1's strict field rules.
            #[derive(Deserialize)]
            struct Header {
                version: u64,
            }
            if let Ok(Header { version }) = serde_json::from_slice(&buf)
                && version > 1
            {
                return Some(Self {
                    version,
                    ..Self::default()
                });
            }
            serde_json::from_slice::<Self>(&buf)
                .ok()
                .filter(Self::valid)
        };
        load().unwrap_or_else(|| {
            if !file.is_dir() {
                let _ = fs::rename(file, dir.join("layout.broken.json"));
            }
            Self::default()
        })
    }
    fn write(&self, dir: &Path) -> std::io::Result<()> {
        if !self.valid() {
            return Ok(());
        }
        let buf = serde_json::to_vec(self)?;
        if buf.len() as u64 > LIMIT {
            return Ok(());
        }
        let tmp = dir.join(format!(".layout-{}", std::process::id()));
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = f
            .write_all(&buf)
            .and_then(|_| f.sync_all())
            .and_then(|_| fs::rename(&tmp, dir.join("layout.json")));
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

/// Coalesce even if the disk stops answering. The UI never joins this worker.
pub struct Writer {
    slot: std::sync::Arc<std::sync::Mutex<Option<Layout>>>,
    tx: mpsc::Sender<bool>,
}
impl Writer {
    pub fn new(dir: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let writer = Self {
            slot: Default::default(),
            tx,
        };
        let slot = writer.slot.clone();
        let _ = std::thread::Builder::new()
            .name("desktop-layout".into())
            .spawn(move || {
                while let Ok(mut flush) = rx.recv() {
                    while !flush {
                        match rx.recv_timeout(Duration::from_secs(1)) {
                            Ok(now) => flush = now,
                            Err(_) => break,
                        }
                    }
                    let next = slot.lock().unwrap().take();
                    if let Some(layout) = next {
                        let _ = layout.write(&dir);
                    }
                }
            });
        writer
    }
    pub fn save(&self, layout: Layout, flush: bool) {
        if layout.newer() {
            return;
        }
        *self.slot.lock().unwrap() = Some(layout);
        let _ = self.tx.send(flush);
    }
}

#[test]
fn desktop_layout() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!(
        "layout-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let mut l = Layout::default();
    let id = [7; 32];
    l.windows.push(Window::new(
        [1; 32],
        Path::new("/notes"),
        [5., 2., 940., 640.],
        false,
        Workspace {
            front: Some(id),
            tabs: vec![Tab {
                id,
                mode: Mode::Split,
                ..Default::default()
            }],
            ..Default::default()
        },
    ));
    l.write(&dir).unwrap();
    assert_eq!(Layout::read(&dir), l);
    let file = dir.join("layout.json");
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    let b = fs::read(&file).unwrap();
    let mut duplicate = l.clone();
    duplicate.windows.push(l.windows[0].clone());
    let mut many = l.clone();
    many.windows[0]
        .tabs
        .resize(1025, l.windows[0].tabs[0].clone());
    for bytes in [
        br#"{"version":2,"new":true}"#.as_slice(),
        br#"{"version":300,"windows":{}}"#,
    ] {
        fs::write(&file, bytes).unwrap();
        let later = Layout::read(&dir);
        assert!(later.windows.is_empty());
        later.write(&dir).unwrap();
        assert_eq!(fs::read(&file).unwrap(), bytes);
        assert!(!dir.join("layout.broken.json").exists());
    }
    let mut unsafe_path = l.clone();
    unsafe_path.windows[0].path = b"/../x".to_vec();
    for bytes in (0..b.len())
        .map(|i| b[..i].to_vec())
        .chain([duplicate, many, unsafe_path].map(|bad| serde_json::to_vec(&bad).unwrap()))
        .chain([vec![0; LIMIT as usize + 1], b"true".to_vec()])
    {
        fs::write(&file, &bytes).unwrap();
        assert_eq!(Layout::read(&dir), Layout::default());
        assert_eq!(fs::read(dir.join("layout.broken.json")).unwrap(), bytes);
    }
    fs::remove_dir_all(dir).unwrap();
}
