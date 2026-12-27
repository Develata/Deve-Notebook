//! Hold an already bound write in transit. The IPC suite also orders
//! both requests inside the host's writer queue.
use super::*;
use common::{
    owner::{founded, ledger},
    writes::{Gate, created},
};

#[test]
fn the_owner_changes_authority_during_a_call() {
    common::writes::with_cli_within(common::owner::LONG, async {
        let (mut f, first) = founded().await;
        let gate = Gate::new(&mut f, "doc.create");
        agent(&f);
        let key = DeviceKey::open(&f.device.join("agents/bot"))
            .unwrap()
            .public_key();
        let host = f.start();
        let grant = rights(&f, &id(key), "new:agent:bot", "7776000");
        let grants = done(ask(&f, &["identity", "grants"], &["--grantee", &id(key)]));
        let actor = grants
            .split_once("  author ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap();
        assert!(grants.contains(&grant));
        let mut m = Mcp::open(&f);
        let made = m.call("create", create(&json!("heads:"), "/first"));
        assert!(made["id"].is_string(), "{made}");
        let mut pending = Mcp::open(&gate.front);
        pending.ask(1, "create", create(&made["version"], "/revoked"));
        gate.arrived();
        signed_cli(&f, &["revoke", "grant"], &[&grant]);
        gate.open();
        assert_eq!(pending.answer()["code"], "AuthorNotBound");
        drop((pending, m, host));
        let gate = Gate::new(&mut f, "doc.create");
        let host = f.start();
        let next = done(ask_agent(&f, "next"));
        let next = next.trim();
        assert_ne!(next, id(key));
        rights(&f, next, &format!("{actor}:agent:bot"), "7776000");
        let mut m = Mcp::named(&f, "next", false);
        let rotated = m.call("create", create(&made["version"], "/second"));
        assert!(rotated["id"].is_string(), "{rotated}");
        drop(m);
        let mut m = Mcp::named(&gate.front, "next", false);
        m.ask(1, "create", create(&rotated["version"], "/mixed"));
        gate.arrived();
        let other = common::owner::device(99).1;
        let mixed = rights(&f, &other, &format!("{actor}:person:P"), "7776000");
        gate.open();
        assert_eq!(m.answer()["code"], "AuthorNotBound");
        signed_cli(&f, &["revoke", "grant"], &[&mixed]);
        let mut fresh = Mcp::named(&f, "next", false);
        assert_eq!(
            fresh.call("create", create(&rotated["version"], "/again"))["code"],
            "AuthorNotBound"
        );
        signed_cli(&f, &["revoke", "device"], &[next]);
        let mine = created(&commits(&f, &["doc", "create"], &["--path", "/owner"]));
        drop((m, fresh, host));
        let ops = ledger(&f);
        for (doc, signer) in [(made, id(key)), (rotated, next.to_owned())] {
            let op = ops
                .iter()
                .find(|(key, _)| id(**key) == doc["id"])
                .unwrap()
                .1;
            assert_eq!(id(op.author), actor);
            assert_eq!(id(op.signer), signer);
        }
        assert_eq!(id(ops[&deve_model::OpId(mine.0)].author), first["person"]);
        assert_eq!(ops.values().filter(|op| id(op.author) == actor).count(), 2);
    });
}
