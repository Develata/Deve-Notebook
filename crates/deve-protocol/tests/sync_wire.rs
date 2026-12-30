//! Two independent transcripts per lane over actual WebSocket upgrades.
#[path = "sync_wire/replay.rs"]
mod replay;
use deve_model::{
    OpId, RepoId,
    json::Encode,
    wire::{
        Bytes, Digest,
        sync::{Body::*, EndPoint::*, *},
    },
};
use deve_protocol::{
    limits::HostLimits,
    server::Admission,
    sync::{Assembly, Lane, Scratch, Socket},
};
use futures_util::future::join;
use proptest::prelude::*;
use std::{collections::BTreeSet, future::poll_fn};
use tokio::io::{AsyncRead, AsyncWrite};

#[test]
fn ping_then_start() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .start_paused(true)
        .build()
        .unwrap()
        .block_on(async {
            let (a, b) = tokio::io::duplex(4096);
            let [mut x, mut y] = sockets(a, b).await;
            x.ping().unwrap();
            poll_fn(|cx| x.poll_flush(cx)).await.unwrap();
            poll_fn(|cx| {
                assert!(y.poll_read(cx).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            let ms = HostLimits::default().write_ms;
            tokio::time::advance(std::time::Duration::from_millis(1)).await;
            y.start(&Push::Stop(BIND)).unwrap();
            tokio::time::advance(std::time::Duration::from_millis(u64::from(ms) - 1)).await;
            assert!(matches!(
                poll_fn(|cx| y.poll_flush(cx)).await,
                Err(deve_protocol::transport::Error::Timeout("write"))
            ));
        });
}
#[test]
fn lost_link() {
    run(async {
        let (a, b) = tokio::io::duplex(4096);
        let [x, mut y] = sockets(a, b).await;
        drop(x);
        assert!(matches!(
            poll_fn(|cx| y.poll_read(cx)).await,
            Err(deve_protocol::sync::ReadError::Transport(_))
        ));
    });
}

#[test]
fn missing_answers_need_offers() {
    let mut v = course(Dialler, 70, false, true, true, 0);
    // A deferred original counts too.
    complete(&v).unwrap();
    if let Have { mask } = data(&mut v[6]) {
        mask.0[0] = 0;
    }
    assert!(matches!(walk(&v[..10]), Err(Abort::Protocol)));
    if let Plan {
        skipped_versions, ..
    } = data(&mut v[9])
    {
        skipped_versions.0[0] = 4;
    }
    complete(&v).unwrap();
    if let Have { mask } = data(&mut v[6]) {
        mask.0[0] = 1;
    }
    if let Plan {
        pages,
        slots,
        bytes,
        skipped_versions,
        ..
    } = data(&mut v[9])
    {
        *pages = 0;
        *slots = 0;
        *bytes = 0;
        skipped_versions.0[0] = 0;
    }
    assert!(matches!(walk(&v[..10]), Err(Abort::Protocol)));
}

const BIND: Digest = [8; 32];
const REPO: RepoId = RepoId([9; 32]);
const URI: &str = "ws://localhost/sync";
#[derive(Default)]
struct Set(BTreeSet<(Option<u64>, OpId)>);
impl Scratch for Set {
    fn inferred(&self, i: u8, d: Digest) -> Result<u64, Abort> {
        if Group::new(i).finish() != d {
            return Err(Abort::Protocol);
        }
        Ok(0)
    }
    fn insert(&mut self, p: Option<u64>, id: OpId) -> Result<(), Abort> {
        self.0.insert((p, id)).then_some(()).ok_or(Abort::Protocol)
    }
}

type Action = (EndPoint, Push);
fn lane(source: EndPoint) -> Lane<Set> {
    Lane::new(BIND, source, REPO, Set::default())
}
fn other(e: &EndPoint) -> EndPoint {
    if *e == Dialler { Acceptor } else { Dialler }
}
fn position(number: u64) -> Position {
    Position {
        generation: Bytes(vec![1; 16]),
        number,
        prefix: [2; 32],
    }
}
fn versions() -> Bytes {
    let mut b = vec![0; 8192];
    b[0] = 2;
    Bytes(b)
}
fn hello() -> Body {
    Hello {
        repo: REPO,
        versions: versions(),
        message: MESSAGE as u32,
        part: PART as u32,
        window: WINDOW as u32,
        items: ITEMS as u32,
    }
}
fn slot(id: u8, n: usize) -> Slot {
    Slot {
        id: OpId([id; 32]),
        length: n as u32,
        received: Some(u64::MAX),
    }
}
fn bloom() -> Summary {
    Summary::Bloom(Bloom {
        count: 0,
        salt: Bytes(vec![9; 16]),
        bitmap: Bytes(vec![]),
        exceptions: Exceptions::List(vec![]),
    })
}

fn course(
    source: EndPoint,
    length: usize,
    direct: bool,
    want: bool,
    defer: bool,
    follow: usize,
) -> Vec<Action> {
    let mut steps = Vec::new();
    let mut n = [0, 0];
    let mut push = |body, reply: Option<u64>| {
        let i = usize::from(reply.is_some());
        n[i] += 1;
        steps.push((
            if i == 0 {
                source.clone()
            } else {
                other(&source)
            },
            Push::Data {
                binding: BIND,
                lane: source.clone(),
                m: n[i],
                reply,
                body,
            },
        ));
        n[i]
    };
    push(hello(), None);
    push(
        Cut {
            position: position(0),
            heads: 1,
            digests: None,
        },
        None,
    );
    push(
        Dir {
            targets: 1,
            heads: 1,
        },
        None,
    );
    let h = push(
        Heads {
            target: Bytes(vec![0; 33]),
            total: 1,
            offset: 0,
            ids: vec![OpId([2; 32])],
        },
        None,
    );
    push(
        Have {
            mask: Bytes(vec![0]),
        },
        Some(h),
    );
    let q = push(
        Probe {
            round: 0,
            total: 1,
            offset: 0,
            ids: vec![OpId([3; 32])],
        },
        None,
    );
    push(
        Have {
            mask: Bytes(vec![1]),
        },
        Some(q),
    );
    let b = push(
        Boundary {
            rounds: 1,
            probes: 1,
        },
        None,
    );
    push(
        Hint {
            summary: if direct { bloom() } else { Summary::Exact },
        },
        Some(b),
    );
    let split = length > WINDOW / 2;
    let slots = if split {
        vec![slot(1, length / 2), slot(2, length - length / 2)]
    } else {
        vec![slot(2, length)]
    };
    let count = slots.len() as u64;
    let plan = push(
        Plan {
            position: position(0),
            pages: 1,
            slots: count,
            bytes: length as u64,
            skipped_versions: Bytes(vec![0; 8192]),
        },
        None,
    );
    if length > PART {
        push(Queued { index: 0 }, Some(plan));
        push(Ready { index: 0 }, Some(plan));
    }
    let page = push(
        Page {
            index: 0,
            mode: if direct { Mode::Direct } else { Mode::Exact },
            slots: slots.clone(),
        },
        None,
    );
    if !direct {
        push(
            Want {
                mask: Bytes(vec![if want { (1 << count) - 1 } else { 0 }]),
            },
            Some(page),
        );
    }
    if direct || want {
        let raw: Vec<_> = slots
            .iter()
            .flat_map(|s| std::iter::repeat_n(s.id.0[0], s.length as usize))
            .collect();
        for (i, c) in raw.chunks(PART).enumerate() {
            push(
                Part {
                    page: 0,
                    index: i as u64,
                    bytes: Bytes(c.to_vec()),
                },
                None,
            );
        }
    }
    push(
        if defer {
            Deferred {
                page: 0,
                mask: Bytes(vec![1]),
            }
        } else {
            Recorded { page: 0 }
        },
        Some(page),
    );
    for i in 0..=follow {
        let position = position(i as u64);
        if i != 0 {
            push(
                Plan {
                    position: position.clone(),
                    pages: 0,
                    slots: 0,
                    bytes: 0,
                    skipped_versions: Bytes(vec![0; 8192]),
                },
                None,
            );
        }
        let end = push(
            End {
                pages: u64::from(i == 0),
                slots: if i == 0 { count } else { 0 },
            },
            None,
        );
        push(
            if defer {
                Incomplete { position }
            } else {
                Done {
                    position,
                    states: Bytes(vec![u8::from(i == 0)]),
                    head_gap: (i == 0).then_some(false),
                }
            },
            Some(end),
        );
    }
    steps
}

fn run(f: impl Future<Output = ()>) {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(60), f)
                .await
                .unwrap()
        });
}
async fn sockets<S: AsyncRead + AsyncWrite + Unpin>(a: S, b: S) -> [Socket<S>; 2] {
    let (x, y) = join(
        Socket::upgrade(a, false, URI),
        Socket::upgrade(b, true, URI),
    )
    .await;
    [x.unwrap(), y.unwrap()]
}
async fn cross<S: AsyncRead + AsyncWrite + Unpin>(
    pair: &mut [Socket<S>; 2],
    by: &EndPoint,
    push: &Push,
) -> Push {
    let [a, b] = pair;
    let (tx, rx) = if *by == Dialler { (a, b) } else { (b, a) };
    tx.start(push).unwrap();
    let (sent, got) = join(
        poll_fn(|cx| tx.poll_flush(cx)),
        poll_fn(|cx| rx.poll_read(cx)),
    )
    .await;
    sent.unwrap();
    let got = got.unwrap();
    assert_eq!(&got, push);
    got
}

async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut pair: [Socket<S>; 2],
    courses: [Vec<Action>; 2],
    order: &[bool],
    fill: bool,
) {
    let mut lanes = [
        [lane(Dialler), lane(Acceptor)],
        [lane(Dialler), lane(Acceptor)],
    ];
    let mut i = [0, 0];
    let mut blocked = [false; 2];
    let mut stalled = [false; 2];
    let mut stage = [None, None];
    let admission = Admission::new(HostLimits::default()).unwrap();
    let initial = admission.available_payload();
    let total = courses.iter().map(Vec::len).sum::<usize>();
    for turn in 0..total + 4 {
        if i[0] + i[1] == total {
            break;
        }
        let mut k = usize::from(order[turn % order.len()]);
        if i[k] == courses[k].len()
            || blocked[k]
            || i[k] < 2 && i[k] > i[1 - k]
            || i[k] == 2 && i[1 - k] < 2
        {
            k = 1 - k;
        }
        let (by, push) = &courses[k][i[k]];
        let a = usize::from(*by == Acceptor);
        let b = 1 - a;
        if !lanes[a][k].send(by, push).unwrap() {
            assert!(fill);
            // The independent turns.py/live.py course in wire.py fits 23 full parts.
            assert!(matches!(
                push,
                Push::Data {
                    body: Part { index: 23, .. },
                    ..
                }
            ));
            blocked[k] = true;
            stalled[k] = true;
            // With credit delayed until Recorded, neither W-byte page can finish.
            if blocked == [true, true] {
                for j in 0..2 {
                    let from = if j == 0 { Acceptor } else { Dialler };
                    let ack = lanes[1 - j][j].credit(&from).unwrap();
                    for _ in 0..2 {
                        assert!(lanes[1 - j][j].send(&from, &ack).unwrap());
                        lanes[j][j]
                            .receive(&from, &cross(&mut pair, &from, &ack).await)
                            .unwrap();
                    }
                }
                blocked = [false; 2];
            }
            continue;
        }
        let got = cross(&mut pair, by, push).await;
        lanes[b][k].receive(by, &got).unwrap();
        let Push::Data { body, .. } = got else {
            unreachable!()
        };
        match &body {
            Page {
                mode: Mode::Direct, ..
            }
            | Want { .. }
                if !matches!(&body,Want{mask} if mask.0==[0]) =>
            {
                stage[k] = Some(Assembly::new(&lanes[1 - k][k], &admission, 7).unwrap());
            }
            Part { .. } => {
                let buffer = stage[k].as_mut().unwrap();
                buffer.stage(&body, 8).unwrap();
                assert_eq!(buffer.deadline(), 60_007);
                if !matches!(
                    courses[k][i[k] + 1].1,
                    Push::Data {
                        body: Part { .. },
                        ..
                    }
                ) {
                    let frames = stage[k]
                        .take()
                        .unwrap()
                        .finish(|f| Ok(OpId([f[0]; 32])))
                        .unwrap();
                    for (slot, f) in frames.iter() {
                        assert_eq!(slot.received, Some(u64::MAX));
                        assert!(f.iter().all(|&byte| byte == slot.id.0[0]));
                    }
                    assert!(admission.available_payload() < initial);
                }
            }
            _ => {}
        }
        if !fill || stalled[k] || !matches!(body, Part { .. }) {
            let from = other(by);
            let ack = lanes[b][k].credit(&from).unwrap();
            assert!(lanes[b][k].send(&from, &ack).unwrap());
            lanes[a][k]
                .receive(&from, &cross(&mut pair, &from, &ack).await)
                .unwrap();
        }
        i[k] += 1;
    }
    assert_eq!(i[0] + i[1], total);
    assert_eq!(stalled, [fill; 2]);
    assert!(lanes.iter().flatten().all(Lane::between_units));
    assert_eq!(admission.available_payload(), initial);
}

// Both writes start before either flush. A peer which serializes reading
// behind its flush will exhaust both socket buffers on the full parts.
#[cfg(unix)]
async fn duplex_window() {
    use std::task::Poll;
    use tokio::net::UnixStream;

    async fn both(s: &mut Socket<UnixStream>) -> Push {
        let mut got = None;
        poll_fn(|cx| {
            if got.is_none()
                && let Poll::Ready(p) = s.poll_read(cx)
            {
                got = Some(p.unwrap());
            }
            std::task::ready!(s.poll_flush(cx)).unwrap();
            got.take().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }
    let (a, b) = UnixStream::pair().unwrap();
    let [mut a, mut b] = sockets(a, b).await;
    let mut left = [lane(Dialler), lane(Acceptor)];
    let mut right = [lane(Dialler), lane(Acceptor)];
    let admission = Admission::new(HostLimits::default()).unwrap();
    let mut stage = [None, None];
    for ((by, x), (_, y)) in course(Dialler, WINDOW, true, true, false, 0)
        .into_iter()
        .zip(course(Acceptor, WINDOW, true, true, false, 0))
    {
        let (i, j) = if by == Dialler { (0, 1) } else { (1, 0) };
        let (p, q) = if i == 0 { (x, y) } else { (y, x) };
        assert!(left[i].send(&Dialler, &p).unwrap());
        assert!(right[j].send(&Acceptor, &q).unwrap());
        a.start(&p).unwrap();
        b.start(&q).unwrap();
        let (q, p) = join(both(&mut a), both(&mut b)).await;
        for (l, by, p, k) in [
            (&mut left[j], Acceptor, q, j),
            (&mut right[i], Dialler, p, i),
        ] {
            l.receive(&by, &p).unwrap();
            if let Push::Data { body, .. } = p {
                match body {
                    Page { .. } => stage[k] = Some(Assembly::new(l, &admission, 0).unwrap()),
                    Part { .. } => stage[k].as_mut().unwrap().stage(&body, 1).unwrap(),
                    _ => (),
                }
            }
        }
        let p = left[j].credit(&Dialler).unwrap();
        let q = right[i].credit(&Acceptor).unwrap();
        left[j].send(&Dialler, &p).unwrap();
        right[i].send(&Acceptor, &q).unwrap();
        a.start(&p).unwrap();
        b.start(&q).unwrap();
        let (q, p) = join(both(&mut a), both(&mut b)).await;
        left[i].receive(&Acceptor, &q).unwrap();
        right[j].receive(&Dialler, &p).unwrap();
    }
    assert!(left.iter().chain(&right).all(Lane::between_units));
    for buf in stage {
        buf.unwrap()
            .finish(|frame| Ok(OpId([frame[0]; 32])))
            .unwrap();
    }
}

#[cfg(unix)]
#[test]
fn sync_credit() {
    run(duplex_window());
    replies_and_credit();
    run(async {
        let (a, b) = tokio::net::UnixStream::pair().unwrap();
        exchange(
            sockets(a, b).await,
            [
                course(Dialler, WINDOW, true, true, false, 1),
                course(Acceptor, WINDOW, false, true, false, 1),
            ],
            &[true, false],
            true,
        )
        .await;
    });
}

#[cfg(unix)]
#[test]
fn sync_wire() {
    replay::replay();
    single_faults();
    run(async {
        use tokio::net::UnixStream;
        let (a, b) = UnixStream::pair().unwrap();
        let limits = HostLimits::default();
        let (local, peer) = join(
            deve_protocol::client::Client::connect(a, &limits, REPO, Bytes(vec![])),
            Socket::upgrade(b, true, URI),
        )
        .await;
        assert!(local.is_err() && peer.is_err());
        let (a, b) = UnixStream::pair().unwrap();
        let mut pair = sockets(a, b).await;
        let mut rx = lane(Dialler);
        let steps = course(Dialler, PART, false, true, false, 0);
        for (by, p) in &steps[..5] {
            rx.receive(by, &cross(&mut pair, by, p).await).unwrap();
        }
        let (by, p) = &steps[4];
        assert_eq!(
            rx.receive(by, &cross(&mut pair, by, p).await),
            Err(Abort::Protocol)
        );
        let (a, b) = UnixStream::pair().unwrap();

        exchange(
            sockets(a, b).await,
            [
                course(Dialler, PART, false, true, false, 1),
                course(Acceptor, PART + 1, true, true, false, 0),
            ],
            &[false, true],
            false,
        )
        .await;
    });
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn split_and_rotate(n in 70usize..100000, m in 70usize..90000, cap in 49usize..5000, order in prop::collection::vec(any::<bool>(),1..32),direct in any::<bool>(),want in any::<bool>(),follow in 0usize..4){
        run(async{
            let (a,b)=tokio::io::duplex(cap);
            exchange(sockets(a,b).await,[course(Dialler,n,direct,want,false,follow),course(Acceptor,m,!direct,!want,false,0)],&order,false).await;
        });
    }
}

fn walk(steps: &[Action]) -> Result<Lane<Set>, Abort> {
    let mut l = lane(Dialler);
    for (by, p) in steps {
        l.receive(by, p)?;
    }
    Ok(l)
}
fn complete(steps: &[Action]) -> Result<(), Abort> {
    walk(steps)?
        .between_units()
        .then_some(())
        .ok_or(Abort::Protocol)
}
fn data(action: &mut Action) -> &mut Body {
    let Push::Data { body, .. } = &mut action.1 else {
        unreachable!()
    };
    body
}

#[test]
fn plan_threshold_applies_to_every_page() {
    let mut v = course(Dialler, PART + 1, false, false, false, 0);
    v.truncate(10);
    if let Plan { slots, pages, .. } = data(&mut v[9]) {
        *slots = 2;
        *pages = 2;
    }
    let mut send = |body, m, reply: Option<u64>| {
        v.push((
            if reply.is_some() { Acceptor } else { Dialler },
            Push::Data {
                binding: BIND,
                lane: Dialler,
                m,
                reply,
                body,
            },
        ))
    };
    // Plan is source message 7. Neither individual page exceeds B.
    for i in 0..2 {
        send(Ready { index: i }, 4 + 3 * i, Some(7));
        send(
            Page {
                index: i,
                mode: Mode::Exact,
                slots: vec![slot(i as u8, PART / 2 + i as usize)],
            },
            8 + i,
            None,
        );
        send(
            Want {
                mask: Bytes(vec![0]),
            },
            5 + 3 * i,
            Some(8 + i),
        );
        send(Recorded { page: i }, 6 + 3 * i, Some(8 + i));
    }
    send(End { pages: 2, slots: 2 }, 10, None);
    send(
        Done {
            position: position(0),
            states: Bytes(vec![1]),
            head_gap: Some(false),
        },
        10,
        Some(10),
    );
    complete(&v).unwrap();
    for i in [10, 14] {
        let mut bad = v.clone();
        bad.remove(i);
        renumber(&mut bad);
        assert_eq!(complete(&bad), Err(Abort::Protocol));
    }
    if let Page { slots, .. } = data(&mut v[15]) {
        slots[0].id = OpId([0; 32]);
    }
    assert_eq!(complete(&v), Err(Abort::Protocol));
}

fn renumber(v: &mut [Action]) {
    let mut n = [0, 0];
    let mut refs = std::collections::BTreeMap::new();
    for (by, p) in v {
        let Push::Data { m, reply, lane, .. } = p else {
            unreachable!()
        };
        let i = usize::from(by != lane);
        n[i] += 1;
        if i == 0 {
            refs.insert(*m, n[i]);
        }
        if let Some(r) = reply {
            *r = refs.get(r).copied().unwrap_or(1);
        }
        *m = n[i];
    }
}

#[test]
fn remote_overrun() {
    let v = course(Dialler, WINDOW, true, true, false, 0);
    let mut l = lane(Dialler);
    for (by, p) in v {
        if matches!(
            &p,
            Push::Data {
                body: Part { index: 23, .. },
                ..
            }
        ) {
            assert_eq!(l.receive(&by, &p), Err(Abort::Protocol));
            return;
        }
        l.receive(&by, &p).unwrap();
    }
    panic!("no full window");
}

fn single_faults() {
    let ok = course(Dialler, PART + 1, false, true, false, 0);
    complete(&ok).unwrap();
    for i in 0..ok.len() {
        let mut bad = ok.clone();
        if let Push::Data {
            reply: Some(number),
            ..
        } = &mut bad[i].1
        {
            *number += 1;
            assert_eq!(complete(&bad), Err(Abort::Protocol));
        }
        let mut bad = ok.clone();
        let optional = matches!(data(&mut bad[i]), Queued { .. });
        bad.remove(i);
        renumber(&mut bad);
        assert_eq!(
            complete(&bad),
            if optional {
                Ok(())
            } else {
                Err(Abort::Protocol)
            }
        );
        let mut bad = ok.clone();
        bad.insert(i, ok[i].clone());
        renumber(&mut bad);
        assert_eq!(complete(&bad), Err(Abort::Protocol));
        let mut bad = ok.clone();
        bad.swap(i, (i + 1) % ok.len());
        renumber(&mut bad);
        assert_eq!(complete(&bad), Err(Abort::Protocol));
        let mut bad = ok.clone();
        if let Push::Data { body, .. } = &mut bad[i].1 {
            match body {
                Hello { window, .. } => *window += 1,
                Cut { heads, .. } => *heads += 1,
                Dir { targets, .. } => *targets += 1,
                Heads { offset, .. } => *offset += 1,
                Have { mask } | Want { mask } => mask.0[0] |= 2,
                Probe { ids, .. } => ids[0] = OpId([2; 32]),
                Boundary { probes, .. } => *probes += 1,
                Hint { summary } => {
                    *summary = Summary::Bloom(Bloom {
                        count: u64::MAX,
                        salt: Bytes(vec![0; 16]),
                        bitmap: Bytes(vec![]),
                        exceptions: Exceptions::Overflow,
                    })
                }
                Plan { bytes, .. } => *bytes += 1,
                Queued { index } | Ready { index } => *index += 1,
                Page { slots, .. } => slots[0].length += 1,
                Part { bytes, .. } => bytes.0.push(1),
                Recorded { page } => *page += 1,
                End { pages, .. } => *pages += 1,
                Done { head_gap, .. } => *head_gap = None,
                _ => unreachable!(),
            }
        }
        assert_eq!(complete(&bad), Err(Abort::Protocol), "step {i}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn single_change(n in 70usize..70000, direct in any::<bool>(),want in any::<bool>(),index in 0usize..32,mutation in 0..7){
        let mut v=course(Dialler,n,direct,want,false,0);
        prop_assert_eq!(complete(&v),Ok(()));
        let i=index%v.len();
        let len=v.len();
        match mutation{
            0=>{let optional=matches!(data(&mut v[i]),Queued{..});v.remove(i);if optional{renumber(&mut v);prop_assert_eq!(complete(&v),Ok(()));return Ok(());}}
            1=>v.insert(i,v[i].clone()),
            2=>v.swap(i,(i+1)%len),
            _=>if let Push::Data{binding,lane,m,reply,..}=&mut v[i].1{
                match mutation{3=>*m+=1,4=>binding[0]^=1,5=>*lane=other(lane),_=>*reply=Some(u64::MAX)}
            }
        }
        if mutation<3 {renumber(&mut v);}
        prop_assert_eq!(complete(&v),Err(Abort::Protocol));
    }
}

#[test]
fn gap_is_sticky_and_exact_selection_is_binding() {
    let mut v = course(Dialler, 70, false, true, true, 2);
    complete(&v).unwrap();
    *data(v.last_mut().unwrap()) = Done {
        position: position(2),
        states: Bytes(vec![0]),
        head_gap: None,
    };
    assert_eq!(complete(&v), Err(Abort::Protocol));
    let mut v = course(Dialler, 70, false, false, false, 0);
    complete(&v).unwrap();
    let n = v.len();
    *data(&mut v[n - 3]) = Deferred {
        page: 0,
        mask: Bytes(vec![1]),
    };
    assert!(walk(&v[..n - 2]).is_err());
    let mut v = course(Dialler, 70, true, true, true, 0);
    *data(&mut v[12]) = Deferred {
        page: 0,
        mask: Bytes(vec![0]),
    };
    assert_eq!(complete(&v), Err(Abort::Protocol));
    let mut v = course(Dialler, 70, true, true, false, 1);
    let n = v.len();
    if let Plan { position, .. } = data(&mut v[n - 3]) {
        position.number = 0;
    }
    assert_eq!(complete(&v), Err(Abort::Protocol));
}

fn replies_and_credit() {
    for held in [Acceptor, Dialler] {
        let mut l = lane(Dialler);
        let mut waits = 0;
        for (by, p) in course(Dialler, 70, false, false, false, 72) {
            let Push::Data { m, .. } = &p else {
                unreachable!()
            };
            if !l.send(&by, &p).unwrap() {
                assert_eq!(by, held);
                assert_eq!(*m, 65 + 64 * waits);
                let credit = l.credit(&other(&by)).unwrap();
                l.receive(&other(&by), &credit).unwrap();
                l.receive(&other(&by), &credit).unwrap();
                assert!(l.send(&by, &p).unwrap());
                waits += 1;
            }
            if by != held {
                let credit = l.credit(&other(&by)).unwrap();
                l.receive(&other(&by), &credit).unwrap();
            }
        }
        assert!(waits > 0);
        assert_eq!(
            l.receive(
                &Dialler,
                &Push::Credit {
                    binding: BIND,
                    lane: Dialler,
                    through: u64::MAX
                }
            ),
            Err(Abort::Protocol)
        );
        assert_eq!(l.send(&Dialler, &Push::Stop(BIND)), Err(Abort::Protocol));
    }
}

#[test]
fn empty_and_limits() {
    let mut v = course(Dialler, 70, false, false, false, 0);
    v.truncate(3);
    *data(&mut v[1]) = Cut {
        position: position(0),
        heads: 0,
        digests: None,
    };
    *data(&mut v[2]) = Dir {
        targets: 0,
        heads: 0,
    };
    let mut add = |body, m, reply: Option<u64>| {
        v.push((
            if reply.is_some() { Acceptor } else { Dialler },
            Push::Data {
                binding: BIND,
                lane: Dialler,
                m,
                reply,
                body,
            },
        ))
    };
    add(
        Boundary {
            rounds: 0,
            probes: 0,
        },
        4,
        None,
    );
    add(
        Hint {
            summary: Summary::Exact,
        },
        1,
        Some(4),
    );
    add(
        Plan {
            position: position(0),
            pages: 0,
            slots: 0,
            bytes: 0,
            skipped_versions: Bytes(vec![0; 8192]),
        },
        5,
        None,
    );
    add(End { pages: 0, slots: 0 }, 6, None);
    add(
        Done {
            position: position(0),
            states: Bytes(vec![0]),
            head_gap: Some(false),
        },
        2,
        Some(6),
    );
    complete(&v).unwrap();
    *data(&mut v[4]) = Hint { summary: bloom() };
    assert_eq!(complete(&v), Err(Abort::Protocol));
    let page = |slots| Page {
        index: 0,
        mode: Mode::Exact,
        slots,
    };
    assert_eq!(page(vec![slot(1, WINDOW + 1)]).check(), Err(Abort::Limit));
    assert_eq!(
        page(vec![slot(1, WINDOW - 69), slot(2, 70)]).check(),
        Err(Abort::Protocol)
    );
    assert_eq!(page(vec![slot(1, 69)]).check(), Err(Abort::Protocol));
    assert_eq!(
        page(vec![slot(1, 70); ITEMS + 1]).check(),
        Err(Abort::Protocol)
    );
}

#[test]
fn charge_copy_and_fixed_clock() {
    let v = course(Dialler, PART + 1, false, true, false, 0);
    let l = walk(&v[..14]).unwrap();
    let admission = Admission::new(HostLimits::default()).unwrap();
    let initial = admission.available_payload();
    // Local slots and peer places are separate. Both charge the same bytes.
    let local: Vec<_> = (0..HostLimits::default().connections)
        .map_while(|_| admission.reserve())
        .collect();
    assert!(!local.is_empty() && admission.reserve().is_none());
    let new = || Assembly::new(&l, &admission, 10).unwrap();
    let mut a = new();
    assert_eq!(admission.available_payload(), initial - (PART + 1) as u64);
    let mut v = v;
    let first = data(&mut v[14]).clone();
    let last = data(&mut v[15]).clone();
    assert_eq!(new().stage(&last, 11), Err(Abort::Protocol));
    let mut wrong = first.clone();
    if let Part { page, .. } = &mut wrong {
        *page += 1;
    }
    assert_eq!(new().stage(&wrong, 11), Err(Abort::Protocol));
    a.stage(&first, 60009).unwrap();
    assert_eq!(a.stage(&last, 60010), Err(Abort::Timeout));
    assert!(matches!(a.finish(|_| unreachable!()), Err(Abort::Protocol)));
    let mut a = new();
    a.stage(&first, 11).unwrap();
    a.stage(&last, 12).unwrap();
    assert!(matches!(a.finish(|_| Ok(OpId([0; 32]))), Err(Abort::Copy)));
    assert_eq!(admission.available_payload(), initial);
}

#[test]
fn large_cut_and_digest_end() {
    let ids: Vec<_> = (0u64..257)
        .map(|i| {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&i.to_be_bytes());
            OpId(id)
        })
        .collect();
    let target = Bytes(vec![0; 33]);
    let mut groups: Vec<_> = (0..=255).map(|i| Group::new(i).finish()).collect();
    let mut g = Group::new(0);
    g.target(&target.0, 257);
    g.heads(&ids);
    groups[0] = g.finish();
    let mut mask = Bytes(vec![0; 32]);
    mask.0[0] = 1;
    let mut v = Vec::new();
    let mut add = |body, m, reply: Option<u64>| {
        v.push((
            if reply.is_some() { Acceptor } else { Dialler },
            Push::Data {
                binding: BIND,
                lane: Dialler,
                m,
                reply,
                body,
            },
        ))
    };
    add(hello(), 1, None);
    add(
        Cut {
            position: position(0),
            heads: 257,
            digests: Some(groups),
        },
        2,
        None,
    );
    add(Diff { mask }, 1, Some(2));
    add(
        Dir {
            targets: 1,
            heads: 257,
        },
        3,
        None,
    );
    add(
        Heads {
            target: target.clone(),
            total: 257,
            offset: 0,
            ids: ids[..256].to_vec(),
        },
        4,
        None,
    );
    add(
        Have {
            mask: Bytes(vec![0; 32]),
        },
        2,
        Some(4),
    );
    add(
        Heads {
            target,
            total: 257,
            offset: 256,
            ids: ids[256..].to_vec(),
        },
        5,
        None,
    );
    add(
        Have {
            mask: Bytes(vec![0]),
        },
        3,
        Some(5),
    );
    add(
        Boundary {
            rounds: 0,
            probes: 0,
        },
        6,
        None,
    );
    walk(&v).unwrap();
    for i in [0, 1] {
        let mut bad = v.clone();
        if let Cut {
            digests: Some(ds), ..
        } = data(&mut bad[1])
        {
            ds[i][0] ^= 1;
        }
        assert!(matches!(walk(&bad), Err(Abort::Protocol)));
    }
    if let Heads { ids, .. } = data(&mut v[6]) {
        ids[0] = OpId([0; 32]);
    }
    assert!(matches!(walk(&v), Err(Abort::Protocol)));
}

#[test]
fn independent_byte_accounting() {
    let mut l = lane(Dialler);
    let mut used = 0;
    let mut blocked = false;
    for (by, p) in course(Dialler, WINDOW, true, true, false, 0) {
        if by == Dialler {
            used += p.encoded_len();
            assert_eq!(l.send(&by, &p).unwrap(), used <= WINDOW);
            if used > WINDOW {
                blocked = true;
                let partial = Push::Credit {
                    binding: BIND,
                    lane: Dialler,
                    through: 1,
                };
                l.receive(&Acceptor, &partial).unwrap();
                l.receive(&Acceptor, &partial).unwrap();
                assert!(!l.send(&by, &p).unwrap());
                break;
            }
        } else {
            l.receive(&by, &p).unwrap();
        }
    }
    assert!(blocked);
    assert!(l.send(&Dialler, &Push::Stop(BIND)).unwrap());
    assert!(l.send(&Dialler, &Push::Stop(BIND)).is_err());
}
