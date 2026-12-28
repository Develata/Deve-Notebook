use super::*;
use deve_ledger::State;
use deve_model::{IntentId, OpId, Payload, SignerKey, wire::sync::Abort};

fn device(h: &Host) -> DeviceKey {
    DeviceKey::open(&h.dir.path().join("device")).unwrap()
}
fn signed(op: deve_model::Op) -> (OpId, Vec<u8>) {
    let body = deve_ledger::encode(&op);
    (
        deve_ledger::op_id(&body),
        deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&support::seed("R"), &body)),
    )
}
fn grant(key: SignerKey, n: u64, end: u64) -> (OpId, Vec<u8>) {
    let mut op = support::World::build().get("g1").op.clone();
    op.intent = IntentId::from_u64(n);
    let Payload::Grant(g) = &mut op.payload else {
        unreachable!()
    };
    g.grantee = key;
    g.lease_term = end;
    signed(op)
}
fn revoke(id: OpId, past: OpId) -> (OpId, Vec<u8>) {
    let mut op = support::World::build().get("rv1").op.clone();
    op.parents = [past].into();
    let Payload::Revocation(r) = &mut op.payload else {
        unreachable!()
    };
    r.grant = id;
    signed(op)
}
async fn deliver(h: &Host, data: Vec<u8>) {
    h.worker
        .queue
        .visit(&Default::default(), false, move |e| {
            e.deliver_product_slice(&[&data], Default::default(), &|| Some(1))?;
            Ok(())
        })
        .await
        .unwrap()
}

#[test]
fn waiting_withdrawal() {
    run(async {
        let h = Host::new(&[]);
        let me = device(&h).public_key();
        let peer = support::key("D1");
        let (id, data) = grant(peer, 2, 0);
        h.append(grant(me, 1, 0).1).await;
        h.append(data).await;
        let (s, _) = h.session(EndPoint::Dialler, 1);
        let a = &s.follower.attempt;
        let auth = h.worker.sync.as_ref().unwrap().authority.as_ref().unwrap();
        auth.attach(a, peer).unwrap();
        assert!(a.allowed(|| ()).is_ok());
        let tip = *h.worker.tip.borrow();
        let (rev, data) = revoke(id, OpId([77; 32]));
        let mut bad = data.clone();
        bad[10] ^= 1;
        deliver(&h, bad).await;
        assert!(a.allowed(|| ()).is_ok());
        deliver(&h, data).await;
        assert_eq!(
            h.reader.at_cut(|v| v.record_state(rev)).unwrap(),
            Some(State::Parked)
        );
        assert_eq!(*h.worker.tip.borrow(), tip);
        assert!(a.cancelled());
        assert_eq!(a.allowed(|| ()), Err(Abort::Authority));
        drop(s);
        h.close()
    })
}
