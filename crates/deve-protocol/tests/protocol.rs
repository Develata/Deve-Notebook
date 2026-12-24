//! Public server API with a recording host and an explicit millisecond clock.
use deve_model::{
    ActorId, RepoId, SignerKey,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{
    limits::HostLimits,
    parts::{Identity, Payload},
    server::*,
};
use serde_json::{Value, json};

#[path = "protocol/session.rs"]
mod session;
#[path = "protocol/streams.rs"]
mod streams;
#[path = "protocol/uploads.rs"]
mod uploads;

const DEVICE: SignerKey = SignerKey([1; 32]);
const ROOT: SignerKey = SignerKey([2; 32]);
const OTHER: SignerKey = SignerKey([3; 32]);
const AUTHOR: ActorId = ActorId([4; 32]);

#[derive(Default)]
struct Fake {
    pending: Option<Ticket>,
    switch: Option<SignerKey>,
    proof: Option<(SignerKey, [u8; 99], Signature)>,
    verdict: bool,
    jobs: Vec<Ticket>,
    payloads: Vec<Payload>,
    free: usize,
    closed: usize,
    pulls: Vec<Pull>,
    /// Cursors that are live ones of the subscription asked about.
    live: Vec<(Token, u64)>,
    /// The store's fatal cause.
    failed: Option<ErrorCode>,
}

impl Host for Fake {
    fn verify(&mut self, key: SignerKey, m: &[u8; 99], sig: &Signature) -> bool {
        assert!(self.proof.replace((key, *m, sig.clone())).is_none());
        self.verdict
    }
    fn open(&mut self, t: Ticket) {
        assert!(self.pending.replace(t).is_none());
    }
    fn bind(&mut self, t: Ticket, key: SignerKey) {
        self.switch = Some(key);
        assert!(self.pending.replace(t).is_none());
    }
    fn call(&mut self, t: Ticket, text: &str, c: Call<'_>) {
        assert_eq!(t.bytes(), text.len());
        assert_eq!(t.method(), Some(c.method()));
        assert_eq!(serde_json::from_str::<Value>(text).unwrap()["id"], t.id());
        self.jobs.push(t);
    }
    fn finish(&mut self, t: Ticket, p: Payload) {
        self.jobs.push(t);
        self.payloads.push(p);
    }
    fn pull(&mut self, pull: Pull) {
        self.pulls.push(pull);
    }
    fn applied(&mut self, cursor: &Token, _: deve_model::BranchId, _: StreamScope) -> Option<u64> {
        self.live.iter().find(|(c, _)| c == cursor).map(|&(_, n)| n)
    }
    fn reply_free(&mut self) {
        self.free += 1;
    }
    fn closed(&mut self) {
        self.closed += 1;
    }
    fn failed(&self) -> Option<ErrorCode> {
        self.failed
    }
}
type S = Session<Fake>;

fn limits() -> HostLimits {
    HostLimits {
        wire: Limits {
            message_bytes: 1024,
            part_bytes: 4,
            parts: 9,
            request_bytes: 36,
            assembly_ms: 10,
            assemblies_bytes: 40,
            read_deadline_ms: 88,
            snapshot_bytes: 77,
            window_min_bytes: 1024,
        },
        ..HostLimits::default()
    }
}
fn context() -> Context {
    Context {
        repo: RepoId([9; 32]),
        instance: Bytes(vec![255]),
        host_key: DEVICE,
        root_key: ROOT,
        challenge: Bytes32([8; 32]),
    }
}
fn start(a: &Admission) -> S {
    Session::new(
        a.reserve().unwrap(),
        context(),
        Fake {
            verdict: true,
            ..Fake::default()
        },
    )
    .unwrap()
}
fn msg(id: &str, method: &str, params: Value) -> String {
    json!({"jsonrpc":"2.0","method":method,"id":id,"params":params}).to_string()
}
fn hello() -> String {
    msg(
        "h",
        "hello",
        json!({"client":{"name":"","version":""},"version":1,"required_capabilities":[]}),
    )
}
fn send(s: &mut S, text: &str) {
    s.receive(0, Input::Text(text)).unwrap();
}
fn reply(s: &mut S) -> Value {
    serde_json::from_str(&s.take_reply().expect("reply")).unwrap()
}
fn opened(s: &mut S, author: Option<ActorId>) {
    let t = s.host_mut().pending.take().unwrap();
    s.opened(t, author).unwrap();
}
fn ready(a: &Admission) -> S {
    let mut s = start(a);
    send(&mut s, &hello());
    opened(&mut s, Some(AUTHOR));
    assert_eq!(reply(&mut s)["result"]["version"], 1);
    s
}
fn fresh() -> S {
    ready(&Admission::new(limits()).unwrap())
}
fn local(s: &mut S, method: &str, p: Value) -> Value {
    send(s, &msg("q", method, p));
    assert!(!s.can_read());
    let v = reply(s);
    assert_eq!(v["id"], "q");
    v
}
fn error(v: Value, code: &str) -> Value {
    assert_eq!(v["error"]["message"], code, "{v}");
    assert_eq!(v["error"]["data"]["code"], code);
    v["error"]["data"]["detail"].clone()
}
fn refused(s: &mut S, method: &str, p: Value, code: &str) -> Value {
    let detail = error(local(s, method, p), code);
    assert!(s.can_read());
    detail
}
fn next(s: &mut S) {
    send(s, &msg("next", "repo.status", json!({})));
    let t = s.host_mut().jobs.pop().unwrap();
    assert_eq!(t.id(), "next");
    assert_eq!(t.method(), Some(Method::RepoStatus));
}
fn closed(s: &mut S, reason: ErrorCode) {
    assert_eq!(s.take_close(), Some(reason));
    assert_eq!(s.take_close(), None);
    assert!(s.take_reply().is_none());
    assert_eq!(s.phase(), Phase::Closed);
    assert_eq!(s.deadline(), None);
    assert_eq!(
        s.receive(0, Input::Text(&hello())),
        Err(SessionError::Paused)
    );
    s.disconnect();
    assert_eq!(s.host_mut().closed, 1);
}
fn key(k: SignerKey) -> Value {
    serde_json::from_str(&k.to_json()).unwrap()
}
fn wrapper() -> Value {
    json!({"creating_key":key(DEVICE),"request_id":"00".repeat(16),"digest":"00".repeat(32)})
}
fn entry(k: SignerKey) -> Value {
    let mut v = wrapper();
    v["creating_key"] = key(k);
    v["repo"] = json!("00".repeat(32));
    v["frames"] = json!([""]);
    v
}
fn begin(size: u64, count: u32) -> Value {
    let mut v = wrapper();
    v["total_bytes"] = json!(size.to_string());
    v["part_count"] = json!(count);
    v
}
fn frontier(size: u64, count: u32) -> Value {
    json!({"digest":"00".repeat(32),"total_bytes":size.to_string(),"part_count":count})
}
fn upload(id: u32) -> Value {
    let mut v = wrapper();
    v["upload_id"] = json!(id);
    v
}
fn part(id: u32, index: u32, data: &str) -> Value {
    let mut v = upload(id);
    v["index"] = json!(index);
    v["data"] = json!(data);
    v
}
