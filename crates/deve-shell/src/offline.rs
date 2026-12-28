use super::*;
use deve_client::{Files, Overview};
use deve_model::RepoId;
use std::{path::PathBuf, sync::Arc};

/// The worker gets an exact published record name or a document address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scan {
    /// Rebuild the index without claiming files.
    Refresh,
    /// Read with a fresh inventory, omitting held texts.
    Read(RepoId, Address),
    /// The filename contains the checked request identity and digest.
    Dismiss(PathBuf),
}
/// Immutable worker reply, shared by the windows.
pub struct Inventory {
    pub(super) list: Overview,
    pub(super) read_at: u64,
    pub(super) read: Option<(RepoId, Address, Arc<[deve_editor::Kept]>)>,
}
impl Scan {
    /// Called on the inventory thread only.
    pub fn run(&self, files: &Files) -> Inventory {
        let mut list = files.overview().unwrap_or_else(|_| Overview {
            changing: true,
            ..Default::default()
        });
        let mut read = None;
        match self {
            Scan::Refresh => {}
            Scan::Dismiss(path) => {
                if let Some(r) = list.rejected.iter().find(|r| r.record.path() == path)
                    && r.record.read().is_ok()
                    && files.dispose(&r.record).is_ok()
                {
                    list.rejected.retain(|r| r.record.path() != path)
                } else {
                    list.changing = true
                }
            }
            Scan::Read(repo, address) => {
                if let Some(row) = list
                    .documents
                    .iter()
                    .find(|d| d.repo == *repo && d.address == *address)
                    && let Ok(saved) = files.saved(*repo, *address)
                    && row.texts.len() == saved.texts.len()
                    && let Ok(next) = files.overview()
                    && !next.changing
                    && next.documents.contains(row)
                {
                    let texts = saved
                        .texts
                        .into_iter()
                        .zip(&row.texts)
                        .filter(|(_, t)| !t.open)
                        .map(|(mut k, _)| {
                            k.perhaps = true;
                            k
                        })
                        .collect();
                    read = Some((*repo, *address, texts))
                } else {
                    list.changing = true
                }
            }
        }
        Inventory {
            list,
            read,
            read_at: std::time::UNIX_EPOCH
                .elapsed()
                .unwrap_or_default()
                .as_secs(),
        }
    }
}

#[test]
fn late_inventory_keeps_closed_drawer_idle() {
    fixture::window(|s| {
        for layer in s.panels().to_vec() {
            if layer.frame.is_some() {
                fixture::present(s, layer.id);
            } else {
                s.presented(layer);
            }
        }
        assert!(!s.marked());
        s.inventory(
            None,
            Arc::new(Inventory {
                list: Overview::default(),
                read_at: 0,
                read: None,
            }),
        );
        assert!(!s.kept.open);
        assert!(!s.marked(), "empty reply requested another frame");
    })
}
#[test]
fn read_survives_refresh() {
    use deve_client::{Overview, SavedDocument, TextSize};
    fixture::window(|s| {
        let repo = deve_model::RepoId([5; 32]);
        let address = Address {
            branch: s.branch,
            doc: Id([3; 32]),
        };
        let data = |come, read| {
            std::sync::Arc::new(Inventory {
                read_at: 0,
                read,
                list: Overview {
                    documents: vec![SavedDocument {
                        repo,
                        address,
                        open: false,
                        texts: vec![TextSize {
                            open: false,
                            gone: 0,
                            come,
                            perhaps: true,
                            modified: std::time::UNIX_EPOCH,
                        }],
                    }],
                    ..Default::default()
                },
            })
        };
        let text = deve_editor::Kept {
            edit: None,
            perhaps: true,
            words: vec![deve_editor::Swap {
                gone: String::new(),
                come: "notes".into(),
            }],
        };
        s.inventory(None, data(5, Some((repo, address, Arc::from([text])))));
        let shown = |s: &Shell| s.active.panel.widgets.iter().any(|w| w.name == "notes");
        assert!(shown(s));
        s.inventory(None, data(5, None));
        assert!(shown(s));
        s.inventory(None, data(6, None));
        assert!(!shown(s));
    })
}

type DocumentKey = (RepoId, deve_model::BranchId, Id);
struct Reading {
    stamps: Vec<deve_client::TextSize>,
    words: Arc<[deve_editor::Kept]>,
}
#[derive(Default)]
pub(super) struct Offline {
    readings: std::collections::BTreeMap<DocumentKey, Reading>,
    pub repo: Option<RepoId>,
    pub inventory: Option<Arc<Inventory>>,
    pub dirty: bool,
    pub requested: Option<Scan>,
    pub offered: bool,
}
impl Offline {
    pub fn reading(&self, repo: RepoId, at: Address) -> Option<&[deve_editor::Kept]> {
        self.readings
            .get(&(repo, at.branch, at.doc))
            .map(|r| r.words.as_ref())
    }
    pub fn close(&mut self) {
        self.readings.clear()
    }
    fn refresh(&mut self, data: &Inventory) {
        let mut old = std::mem::take(&mut self.readings);
        for d in &data.list.documents {
            if d.open || self.repo.is_some_and(|r| r != d.repo) {
                continue;
            }
            let key = (d.repo, d.address.branch, d.address.doc);
            if let Some((repo, at, words)) = &data.read
                && (*repo, *at) == (d.repo, d.address)
            {
                self.readings.insert(
                    key,
                    Reading {
                        stamps: d.texts.clone(),
                        words: words.clone(),
                    },
                );
            } else if let Some(read) = old.remove(&key)
                && read.stamps == d.texts
            {
                self.readings.insert(key, read);
            }
        }
    }
}
impl Shell {
    /// Associate an inventory with the pinned repository, or all repositories on the start page.
    pub fn inventory(&mut self, repo: Option<RepoId>, data: Arc<Inventory>) {
        self.offline.repo = repo;
        let show = !self.offline.offered
            && (data.list.more
                || data.list.changing
                || data
                    .list
                    .documents
                    .iter()
                    .any(|d| !d.open && repo.is_none_or(|r| d.repo == r))
                || data
                    .list
                    .rejected
                    .iter()
                    .any(|d| repo.is_none_or(|r| d.repo == r))
                || !data.list.unreadable.is_empty()
                || data
                    .list
                    .commands
                    .iter()
                    .any(|d| repo.is_none_or(|r| d.repo == r)));
        // Only the opening inventory can raise the drawer. A newly
        // submitted command must not steal keys from its own name field.
        self.offline.offered = true;
        if self.kept.open || show {
            self.offline.refresh(&data);
            self.active.panel.damage(PanelId::Recovery);
        }
        self.offline.inventory = Some(data);
        if show {
            self.drawer(true)
        }
        self.sync_ui()
    }
    /// A disk change or an explicit request, never a clock deadline.
    pub fn scan(&mut self) -> Option<Scan> {
        let dirty = std::mem::take(&mut self.offline.dirty);
        self.offline
            .requested
            .take()
            .or_else(|| dirty.then_some(Scan::Refresh))
    }
}
