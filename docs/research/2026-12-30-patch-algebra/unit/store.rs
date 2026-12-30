//! Tiny independent redb store. Rebuild on every read to test that no private
//! request list, inbox, or materialized snapshot is required by a receiving site.
use super::{cuts::*, wire::*};
use redb::{Database, Durability, ReadableDatabase, ReadableTable, TableDefinition};
use std::{
    env,
    io::{self, Write},
};

const LOG: TableDefinition<u64, &[u8]> = TableDefinition::new("decisions");
const LOCAL: TableDefinition<u128, &[u8]> = TableDefinition::new("answers");

fn stop(stage: &str) {
    if env::var("STUDY_STOP").is_ok_and(|s| s == stage) {
        println!("stopped {stage}");
        io::stdout().flush().unwrap();
        io::stdin().read_line(&mut String::new()).unwrap();
        panic!("stop point released")
    }
}

pub struct Site {
    db: Database,
    context: Id,
}

pub struct Snapshot {
    pub history: History,
    pub frames: Vec<Vec<u8>>,
}

impl Snapshot {
    fn load(t: &impl ReadableTable<u64, &'static [u8]>, context: Id) -> Self {
        let mut history = History::default();
        let mut frames = Vec::new();
        for entry in t.iter().unwrap() {
            let (seq, raw) = entry.unwrap();
            assert_eq!(seq.value(), frames.len() as u64);
            let (id, record) = decode(context, raw.value()).unwrap();
            history.add(id, record).unwrap();
            frames.push(raw.value().to_owned());
        }
        Self { history, frames }
    }

    // A subscriber can resume from a local log length. The frontier returned
    // for a commit is the entire line at that prefix, including concurrent heads.
    pub fn since(&self, next: usize, line: Line, context: Id) -> Vec<(usize, Version, u8)> {
        assert!(next <= self.frames.len());
        let mut h = History::default();
        let mut events = Vec::new();
        for (i, wire) in self.frames.iter().enumerate() {
            let (id, r) = decode(context, wire).unwrap();
            h.add(id, r).unwrap();
            if i >= next
                && let Ok(v) = h.tip(line)
                && v.heads.contains(&id)
            {
                events.push((i + 1, v.clone(), h.image(&v).unwrap()));
            }
        }
        events
    }
}

impl Site {
    pub fn open(path: &str, context: Id) -> Self {
        let db = Database::create(path).unwrap();
        let tx = db.begin_write().unwrap();
        tx.open_table(LOG).unwrap();
        tx.open_table(LOCAL).unwrap();
        tx.commit().unwrap();
        Self { db, context }
    }

    pub fn read(&self) -> Snapshot {
        let tx = self.db.begin_read().unwrap();
        let log = tx.open_table(LOG).unwrap();
        Snapshot::load(&log, self.context)
    }

    pub fn answer(&self, nonce: u128) -> Option<Id> {
        let tx = self.db.begin_read().unwrap();
        let local = tx.open_table(LOCAL).unwrap();
        local
            .get(nonce)
            .unwrap()
            .map(|r| r.value().try_into().unwrap())
    }

    // Missing inputs return to the sender without acknowledgment. On error the
    // writer is dropped. No independently readable part is ever staged in LOG.
    pub fn submit(&self, wire: &[u8], local: bool) -> Result<Id> {
        let (id, r) = decode(self.context, wire)?;
        let nonce = r.nonce;
        let mut tx = self.db.begin_write().unwrap();
        tx.set_durability(Durability::Immediate).unwrap();
        {
            let mut receipts = tx.open_table(LOCAL).unwrap();
            if local && let Some(a) = receipts.get(nonce).unwrap() {
                return if a.value() == id {
                    Ok(id)
                } else {
                    Err("request conflict")
                };
            }
            let mut log = tx.open_table(LOG).unwrap();
            let Snapshot {
                mut history,
                frames,
            } = Snapshot::load(&log, self.context);
            if let Some(i) = history.order.iter().position(|x| *x == id) {
                if deve_ledger::parse_frame(&frames[i]).unwrap().body
                    != deve_ledger::parse_frame(wire).unwrap().body
                {
                    return Err("identity");
                }
                if !local {
                    return Ok(id);
                }
            } else {
                history.add(id, r)?;
                stop("verified");
                log.insert(frames.len() as u64, wire).unwrap();
                stop("log");
            }
            if local {
                receipts.insert(nonce, id.as_slice()).unwrap();
                stop("answer");
            }
        }
        stop("before");
        tx.commit().unwrap();
        stop("committed");
        Ok(id)
    }
}
