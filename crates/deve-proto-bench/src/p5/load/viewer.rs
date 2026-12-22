//! Every subscription receives the same atomic event. Drain all copies,
//! apply the batch once, and publish matching heads and shared text to the generators.
use super::super::fixture::MAIN;
use crate::spike2::shared::{Shared, Snapshot};
use anyhow::{Context, Result, bail, ensure};
use deve_core::{At, Engine, Scope, SnapshotPage, Subscription, TextChange, ViewDelta};
use deve_ledger::store::CommitInfo;
use deve_model::{DocId, OpId, Target};
use ropey::Rope;
use std::{
    num::NonZeroUsize,
    sync::{Arc, mpsc::TryRecvError},
    time::Instant,
};

struct Viewer {
    stream: Subscription,
    text: Rope,
    doc: DocId,
}

pub(super) struct Viewers {
    all: Vec<Viewer>,
    /// Live heap bytes added by building the ropes.
    pub build_bytes: usize,
}

fn read(e: &mut Engine, doc: DocId) -> Result<String> {
    let page = e.view_get(
        MAIN,
        &At::Tip,
        Scope::Document(doc),
        None,
        NonZeroUsize::MAX,
    )?;
    let SnapshotPage::Document(d) = page.items else {
        bail!("expected document")
    };
    ensure!(page.next.is_none(), "partial document");
    Ok(d.text)
}

pub(super) fn heads(e: &Engine, doc: DocId) -> Result<Vec<OpId>> {
    Ok(e.test_reader()
        .at_cut(|cut| cut.heads(Target::Doc(doc), MAIN))?
        .iter()
        .copied()
        .collect())
}

impl Viewers {
    pub fn open(e: &mut Engine, hot: &[DocId]) -> Result<Self> {
        let mut all = vec![];
        let mut build_bytes = 0;
        for &doc in hot {
            let stream = e.subscribe(MAIN, Scope::Document(doc))?;
            let flat = read(e, doc)?;
            let live = crate::alloc_count::live_bytes();
            let text = Rope::from_str(&flat);
            // The count is the process's: another thread may have freed more.
            build_bytes += crate::alloc_count::live_bytes().saturating_sub(live);
            all.push(Viewer { stream, text, doc });
        }
        Ok(Self { all, build_bytes })
    }

    pub fn seed(&self, sh: &Shared) {
        for (v, hot) in self.all.iter().zip(&sh.hot) {
            let mut hot = hot.lock().unwrap();
            let mut initial = hot.current.clone();
            initial.text = Some(v.text.clone());
            *hot = crate::spike2::shared::HotView::new(initial);
        }
    }

    pub fn len(&self, i: usize) -> Result<u32> {
        Ok(self.all[i].text.len_chars().try_into()?)
    }

    pub fn check(&self, e: &mut Engine) -> Result<()> {
        for v in &self.all {
            ensure!(
                matches!(v.stream.try_recv(), Err(TryRecvError::Empty)),
                "extra event or closed subscription"
            );
            ensure!(
                v.text == read(e, v.doc)?.as_str(),
                "viewer text differs from engine"
            );
        }
        Ok(())
    }

    // Only a command can touch a hot document. Every import has a new document.
    pub fn apply(
        &mut self,
        commit: &CommitInfo,
        hot: Option<usize>,
        skip: bool,
    ) -> Result<Option<Instant>> {
        let event = self.all[0]
            .stream
            .try_recv()
            .context("missing commit event")?;
        for v in &self.all[1..] {
            ensure!(
                Arc::ptr_eq(&event, &v.stream.try_recv().context("missing event copy")?),
                "subscriptions disagree"
            );
        }
        let mut finish = None;
        let mut seen = 0u64;
        for change in &event.views {
            let Scope::Document(doc) = change.scope else {
                continue;
            };
            let i = self
                .all
                .iter()
                .position(|v| v.doc == doc)
                .context("unknown document event")?;
            ensure!(
                change.branch == MAIN && seen & (1 << i) == 0,
                "wrong or duplicate view"
            );
            seen |= 1 << i;
            let ViewDelta::Text(edits) = &change.delta else {
                bail!("expected text delta")
            };
            if Some(i) != hot {
                ensure!(edits.is_empty(), "unrelated hot change");
                continue;
            }
            if skip {
                continue;
            }
            let text = &mut self.all[i].text;
            for edit in edits {
                match edit {
                    TextChange::Insert { pos, text: s, .. } => {
                        text.try_insert(*pos as usize, s)?;
                    }
                    TextChange::Delete { pos, len } => {
                        let start = *pos as usize;
                        text.try_remove(start..start + *len as usize)?;
                    }
                }
            }
            finish = Some(Instant::now());
            // The viewer is done. The rest checks the event.
            for edit in edits {
                if let TextChange::Insert { run, text, .. } = edit {
                    ensure!(text.chars().count() == run.len as usize, "wrong run length");
                }
            }
        }
        ensure!(
            !event.reset
                && event.position == commit.position()
                && event.admissions == commit.admissions,
            "event differs from commit"
        );
        ensure!(
            seen.count_ones() as usize == self.all.len(),
            "missing subscribed view"
        );
        ensure!(
            finish.is_some() == hot.is_some(),
            "missing viewer completion"
        );
        Ok(finish)
    }

    pub fn publish(&self, e: &Engine, sh: &Shared, i: usize) -> Result<()> {
        let frontier = Arc::new(heads(e, self.all[i].doc)?);
        let len = self.len(i)?;
        sh.hot[i].lock().unwrap().publish(
            Snapshot {
                text: Some(self.all[i].text.clone()),
                frontier,
                len,
                at: Instant::now(),
            },
            sh.clock.warm_end,
        );
        Ok(())
    }
}
