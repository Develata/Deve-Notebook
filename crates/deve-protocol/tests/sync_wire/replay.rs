//! Reviewer's replay of transcripts.py's transcripts through Push::parse and Lane.
use deve_model::{
    OpId, RepoId,
    json::Encode,
    wire::{Digest, sync::*},
};
use deve_protocol::sync::{Lane, Scratch};
use std::collections::{BTreeMap, BTreeSet};

struct Set {
    seen: BTreeSet<(Option<u64>, OpId)>,
    inferred: BTreeMap<u8, (String, u64)>,
}
impl Scratch for Set {
    fn inferred(&self, g: u8, d: Digest) -> Result<u64, Abort> {
        let hex = d.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write;
            write!(s, "{b:02x}").unwrap();
            s
        });
        match self.inferred.get(&g) {
            Some((h, n)) if h == &hex => Ok(*n),
            _ => Err(Abort::Protocol),
        }
    }
    fn insert(&mut self, p: Option<u64>, id: OpId) -> Result<(), Abort> {
        self.seen
            .insert((p, id))
            .then_some(())
            .ok_or(Abort::Protocol)
    }
}

pub(super) fn replay() {
    for line in include_str!("../../../../experiments/sync-model/transcripts.jsonl").lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap();
        let inferred = v["inferred"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, x)| {
                (
                    k.parse().unwrap(),
                    (x[0].as_str().unwrap().into(), x[1].as_u64().unwrap()),
                )
            })
            .collect();
        let mut lane = Lane::new(
            [8; 32],
            EndPoint::Dialler,
            RepoId([9; 32]),
            Set {
                seen: BTreeSet::new(),
                inferred,
            },
        );
        let mut failed = None;
        for (i, s) in v["steps"].as_array().unwrap().iter().enumerate() {
            let by = if s[0] == "dialler" {
                EndPoint::Dialler
            } else {
                EndPoint::Acceptor
            };
            let other = if s[0] == "dialler" {
                EndPoint::Acceptor
            } else {
                EndPoint::Dialler
            };
            let text = s[1].as_str().unwrap();
            let r = Push::parse(text).and_then(|p| {
                assert_eq!(p.encoded_len(), text.len());
                lane.receive(&by, &p)?;
                let c = lane.credit(&other).unwrap();
                lane.receive(&other, &c)
            });
            if let Err(e) = r {
                failed = Some((i, e));
                break;
            }
        }
        let ours = (failed.is_none(), failed.is_none() && lane.between_units());
        let model = (v["fail"].is_null(), v["done"].as_bool().unwrap());
        assert_eq!(ours, model, "{} {:?} {}", v["name"], failed, v["note"]);
    }
}
