//! Run under run.py, with a disposable store per route and an external kill supervisor.
#[allow(dead_code, reason = "The shared v1 fixtures also serve other studies")]
#[path = "../refactor/fixture.rs"]
mod fixture;
mod peers;
#[path = "../continuation/signed.rs"]
mod signed;
#[allow(
    dead_code,
    reason = "Use the comparison workers, not the previous route tests"
)]
#[path = "../refactor/transfer.rs"]
mod transfer;
mod witness;

use deve_core::{At, Engine, Point, with_point_observer};
use deve_ledger::{
    State, public_key,
    store::{Receipt, RequestStatus, codec::RequestKey},
};
use deve_model::{NodeId, OpId, Target, request::Command};
use fixture::*;
use signed::{page, pair, parents, read};
use std::{
    env, fs,
    io::{self, Write},
};

// One process per observation. Never rely on destructors at the stop point.
fn stopped<T>(cut: String, run: impl FnOnce() -> T) -> T {
    let stamp = move |p: Point, n| {
        let name = format!("{p:?}-{n}");
        if cut == "trace" {
            println!("{name}");
        } else if cut == name {
            println!("blocked {name}");
            io::stdout().flush().unwrap();
            io::stdin().read_line(&mut String::new()).unwrap();
            panic!("supervisor released a stopped process");
        }
    };
    with_point_observer(stamp, run)
}

fn save(name: &str, rows: &[[u8; 32]]) {
    fs::write(name, rows.concat()).unwrap();
}

fn load<const N: usize>(name: &str) -> [[u8; 32]; N] {
    let raw = fs::read(name).unwrap();
    assert_eq!(raw.len(), N * 32);
    std::array::from_fn(|i| raw[i * 32..][..32].try_into().unwrap())
}

struct Plan {
    nodes: [NodeId; 4],
    old: [OpId; 3],
    new: [OpId; 3],
    pin: OpId,
    digest: [u8; 32],
    fingerprint: [u8; 32],
}

fn state_of(e: &Engine, id: OpId) -> Option<State> {
    e.test_reader().at_cut(|c| c.record_state(id)).unwrap()
}

fn anchor(e: &mut Engine, heads: [OpId; 3]) -> OpId {
    let cmd = Command::AnchorCreate {
        base: base(115, heads),
        name: "edition",
        message: "",
    };
    submit(e, 6, cmd).inline_ops[0].id
}

fn seed() {
    let (e, nodes, heads) = pair("base");
    e.close().unwrap();
    let (mut e, again, past) = pair("oracle");
    assert_eq!((again, past), (nodes, heads));
    let r = submit(&mut e, 5, undo(base(114, heads), 101));
    assert_eq!(r.op_count, 3);
    let [d, other, _, _] = nodes;
    let new = [Target::Doc(d), Target::Doc(other), Target::Tree].map(|target| {
        r.inline_ops
            .iter()
            .map(|op| op.id)
            .find(|&i| read(&e, i).target == target)
            .unwrap()
    });
    let pin = anchor(&mut e, new);
    save("nodes", &nodes.map(|x| x.0));
    save("old", &heads.map(|x| x.0));
    save("new", &new.map(|x| x.0));
    save("expected", &[pin.0, r.digest, r.fingerprint]);
    Plan::load().check(&mut e, At::Anchor(pin), 7);
    e.close().unwrap();
    peers::sources(&Plan::load());
    peers::partitions(&Plan::load());
    peers::plans(&Plan::load());
    witness::check();
}

impl Plan {
    fn load() -> Self {
        let [a, digest, fingerprint] = load("expected");
        Self {
            nodes: load("nodes").map(NodeId),
            old: load("old").map(OpId),
            new: load("new").map(OpId),
            pin: OpId(a),
            digest,
            fingerprint,
        }
    }

    fn check(&self, e: &mut Engine, at: At, mask: u8) {
        let [d, other, a, b] = self.nodes;
        page(
            e,
            d,
            at.clone(),
            if mask & 1 == 0 { "仍" } else { "" },
            self.old[0],
        );
        page(
            e,
            other,
            at.clone(),
            if mask & 2 == 0 { "乙" } else { "" },
            self.old[1],
        );
        parents(e, at, a, b, mask & 4 != 0);
    }

    fn status(&self, e: &Engine) -> Option<Receipt> {
        let key = RequestKey {
            creating_key: public_key(&[3; 32]),
            request_id: [5; 16],
        };
        let mut different = self.digest;
        different[0] ^= 1;
        let alt = e.request_status(key, different).unwrap();
        match e.request_status(key, self.digest).unwrap() {
            RequestStatus::Unknown => {
                assert_eq!(alt, RequestStatus::Unknown);
                None
            }
            RequestStatus::Receipt(r) => {
                assert_eq!(alt, RequestStatus::RequestConflict);
                assert_eq!(
                    (r.key, r.digest, r.fingerprint, r.op_count),
                    (key, self.digest, self.fingerprint, 3)
                );
                Some(r)
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    fn write(&self, e: &mut Engine) -> Receipt {
        let receipt = submit(e, 5, undo(base(114, self.old), 101));
        assert_eq!(receipt.fingerprint, self.fingerprint);
        receipt
    }

    fn resume(&self, e: &mut Engine) {
        let prior = self.status(e);
        let done = prior.is_some();
        for id in self.new {
            assert_eq!(state_of(e, id), done.then_some(State::Admitted));
        }
        self.check(e, At::Tip, if done { 7 } else { 0 });
        println!("{}", if done { "new" } else { "old" });
        let r = self.write(e);
        if let Some(original) = prior {
            assert_eq!(r, original);
        }
        assert_eq!(self.status(e).as_ref(), Some(&r));
        self.check(e, At::Tip, 7);
        self.check(e, At::Frontier(self.old.into()), 0);
        let redo = submit(e, 7, redo(base(116, self.new), &self.new));
        assert_eq!(redo.op_count, 3);
        self.check(e, At::Tip, 0);
        let pos = e.test_reader().live_tip(&[]).unwrap();
        let no_signing = |p: Point, _| assert_ne!(p, Point::SignBegin);
        assert_eq!(with_point_observer(no_signing, || self.write(e)), r);
        assert_eq!(e.test_reader().live_tip(&[]).unwrap(), pos);
        self.check(e, At::Tip, 0);
        self.check(e, At::Frontier(self.new.into()), 7);
    }
}

fn main() {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap();
    if mode == "seed" {
        return seed();
    }
    let plan = Plan::load();
    let mut e = open("work", false);
    match mode.as_str() {
        "command" => {
            stopped(args.next().unwrap(), || plan.write(&mut e));
        }
        "resume" => plan.resume(&mut e),
        _ => peers::run(&plan, &mut e, &mode, args),
    }
    e.close().unwrap();
}
