//! Command byte vectors from 821a4ecce. Keep this file runnable on that revision.
#[path = "../../deve-ledger/tests/common/mod.rs"]
mod common;
#[path = "../../deve-ledger/tests/support/mod.rs"]
mod support;

use deve_core::{CommandAnswer, DeviceSignError, DeviceSigner, Engine};
use deve_ledger::store::{CommandSettlement, Options, ReceiptState, Settlement, Store};
use deve_ledger::{Descriptor, Response, State, encode_frame, op_id, parse_frame, sign_op};
use deve_model::{
    BranchId, Frontier, IntentId, NodeId, SignerKey,
    request::{Command, CommandBase, EditInput, RequestV1, Splice},
};
use support::{World, actor, hex, key, repo, seed, unhex};

struct Device;
impl DeviceSigner for Device {
    fn public_key(&self) -> SignerKey {
        key("K")
    }
    fn sign_op_body(&self, body: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        Ok(sign_op(&seed("K"), body))
    }
}

#[test]
fn command_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let clock = || Some(1000);
    let mut store = Store::create(
        dir.path(),
        &Descriptor {
            root_key: key("R"),
            nonce: [0; 16],
        },
        repo("R1"),
        Options::default(),
        &clock,
    )
    .unwrap();
    let world = World::build();
    let g1 = world.get("g1");
    let v: serde_json::Value = serde_json::from_str(include_str!(
        "../../../docs/research/2026-12-15-p5-vectors/vectors.json"
    ))
    .unwrap();
    let grant = unhex(v["p5_fixture_ops"]["gH"]["body"].as_str().unwrap());
    for frame in [
        encode_frame(&g1.body, &g1.signature),
        encode_frame(&grant, &sign_op(&seed("R"), &grant)),
    ] {
        assert_eq!(
            store.deliver(&frame, &clock).unwrap(),
            Response::New(State::Admitted)
        );
    }
    let mut engine = Engine::new(store, dir.path(), 0, Box::new(Device), Box::new(clock)).unwrap();
    let session = engine.open_session(key("K")).unwrap();
    let mut ids = Vec::new();
    let mut fingerprints = Vec::new();
    let mut heads = Frontier::root();
    let mut doc = NodeId::ROOT;
    for (n, count) in [(1u8, 1), (2, 1), (3, 3), (4, 2), (5, 2), (6, 1)] {
        let base = CommandBase {
            branch: BranchId::MAIN,
            base: heads,
            intent: IntentId::from_u64(n.into()),
        };
        let edit = |splices| Command::DocEdit {
            doc,
            base: base.clone(),
            merge: false,
            input: EditInput::Splices(splices),
        };
        let splice = |pos, len, text| Splice { pos, len, text };
        let command = match n {
            1 => Command::DocCreate {
                base,
                parent: NodeId::ROOT,
                name: "notes",
            },
            2 => edit(vec![splice(0, 0, "abcd")]),
            3 => edit(vec![
                splice(0, 0, "X"),
                splice(1, 0, "Y"),
                splice(3, 0, "Z"),
            ]),
            4 => edit(vec![splice(2, 2, "λ")]),
            5 => {
                // Two parents after the replace. The first scalar fills G9 exactly.
                engine.test_set_chunk_bound(281);
                edit(vec![splice(1, 0, "🙂!")])
            }
            _ => {
                engine.test_set_chunk_bound(deve_ledger::MAX_BODY_LEN);
                Command::UndoIntent {
                    base,
                    target_author: actor("P"),
                    target_intent: IntentId::from_u64(5),
                }
            }
        };
        let request = RequestV1::command(repo("R1"), actor("P"), command.clone()).unwrap();
        let answer = engine.command(&session, [n; 16], &request).unwrap();
        let CommandAnswer::Settled(CommandSettlement::Settled {
            settlement: Settlement::Receipt(r),
            ..
        }) = answer
        else {
            panic!("{answer:?}")
        };
        assert_eq!(r.state, ReceiptState::Committed);
        assert_eq!(r.op_count, count);
        assert_eq!(r.inline_ops.len() as u64, count);
        if n == 1 {
            doc = NodeId(r.inline_ops[0].id.0);
        }
        fingerprints.push(hex(&r.fingerprint));
        let added = r.inline_ops.iter().map(|op| op.id);
        heads = engine.next_base(&command, added.clone()).unwrap().unwrap();
        ids.extend(added);
    }
    engine.close().unwrap();
    let store = Store::open(dir.path(), repo("R1"), Options::default(), &clock).unwrap();
    let log = store.table_rows("dag_log").unwrap();
    let frames: std::collections::BTreeMap<_, _> = log
        .iter()
        .map(|(_, row)| {
            let wire = &row[1..];
            (op_id(parse_frame(wire).unwrap().body), wire)
        })
        .collect();
    assert_eq!(frames.len(), ids.len() + 2);
    assert_eq!(parse_frame(frames[&ids[7]]).unwrap().body.len(), 281);
    assert_eq!(fingerprints, FINGERPRINTS);
    assert_eq!(ids.len(), FRAMES.len());
    for (id, (expected, wire)) in ids.iter().zip(FRAMES) {
        assert_eq!(hex(&id.0), expected);
        assert_eq!(frames[id], unhex(wire));
    }
}

const FINGERPRINTS: [&str; 6] = [
    "a5efb558cf2c0601468654e5e1d2114b7612b7df379291a1211fee42720347de",
    "c60a7675da4b8696edc1318458259ac48fa8c5eb7d117931624b4075be4177aa",
    "c73800272f85f4eb19daa58413098cc295e58467b55b391b68d0b982f019cd01",
    "c8cda784cc02acffa14eb96b777c6897d3b82a89a95d0bf4cd6330a47ab1b3b8",
    "563a99118369d5353520ea9a0f7e34f680d77bc428b3080b700e1de3e798203d",
    "dd6614f0290ffb42c4f7f79f44429bd81907ba412209f2cb4d70a1a55707286e",
];

// OpId and the complete wire frame (length, canonical body, signature) in receipt order.
const FRAMES: [(&str, &str); 10] = [
    (
        "d1e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97",
        concat!(
            "000000f80001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b790100",
            "000000000000000000000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636",
            "c14614ac8737d1500000000000000000000000000000000000000000000000000000000000000001",
            "176cb959c071d0b67fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a0000000000000000",
            "00000000000000010000000000000001176cb959c071d0b67fbaca94e521fd6b44c7330cd0ace9bc",
            "d1542905c6fed73a0300020000000000000000000000000000000000000000000000000000000000",
            "000000000000056e6f746573350fe36c7a8795280d77fc921201a9fc143cb114d95027a563b8c5c2",
            "db31662f6da634d53208b7e1d29cfb5080bd54c580204cac52f75c1a8783eac3ccfc2303",
        ),
    ),
    (
        "0cc9000c4fc1781e2f3f7bd9d99105ce346cb771b53f15851ea05c1aac66fd3e",
        concat!(
            "000000f90001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000002",
            "0000000000000001d1e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97",
            "0100000000000000046162636484fb6f97f77bfaef4cc2490f3f8a9df0f2e981f0fa5680cf3fdf31",
            "10792f8d579873f94364fc553f23ac6a0aa848b89e8ce66d06134fcb83ec7550fbdabf710e",
        ),
    ),
    (
        "76749f856df66742a07912935a293486e3f10b42795efb23297082648acf5a16",
        concat!(
            "000000f60001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000003",
            "000000010cc9000c4fc1781e2f3f7bd9d99105ce346cb771b53f15851ea05c1aac66fd3e00000000",
            "0100000003000000015a94ee1951d8bf5a81fffb73492ad82203b768a546ce8c2905a7e3795fa1aa",
            "c8fe560c412c317436c76ac4a682bb09a54beda2bf9b15beec12e06e2047170ae703",
        ),
    ),
    (
        "8bbbe560fa7a6915f4ff2e7d7852d2ba91eed5203ef5f959c85a77a5d52195c3",
        concat!(
            "000000f60001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000003",
            "0000000176749f856df66742a07912935a293486e3f10b42795efb23297082648acf5a1600000000",
            "01000000010000000159a090d550dd5f53c7586148556482891666d6a62fd592630f36f915577844",
            "19f1c142905251e9a0c7b203c9f0eac742a9c519918f4875855b1dbcb87f7f0f2500",
        ),
    ),
    (
        "f43d71f210e047e729cb50de29bc5e69c6cbf784292789bb31c94e9b7dc7da63",
        concat!(
            "000000f60001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000003",
            "000000018bbbe560fa7a6915f4ff2e7d7852d2ba91eed5203ef5f959c85a77a5d52195c300000000",
            "010000000000000001589a668593704c2183b2fbacb5433002154111859f41ba2ae936304da6a067",
            "3fa2825aec4d37108353de28e4cec4229386a44c1735e2b4d8485751413129a5c206",
        ),
    ),
    (
        "64d23cc5d94d9d2788482e196fac669bc9ce9d0bd07c6601bd8bef5ba4362f9d",
        concat!(
            "000000f50001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000004",
            "00000001f43d71f210e047e729cb50de29bc5e69c6cbf784292789bb31c94e9b7dc7da6300000000",
            "020000000200000002ad38c64f5c84136152e8f8498e54bc3bc60abc20826091074e83a5e88d3121",
            "f63de1e8ebc863bf8f6f27fd5162e49a3338ad5d71b6e78015d926ca7041b18906",
        ),
    ),
    (
        "c63448e29963aef5ac34f1a3586e7dbc4e90d845d148dc5656c78a1d7a4d081b",
        concat!(
            "000000f70001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000004",
            "00000001f43d71f210e047e729cb50de29bc5e69c6cbf784292789bb31c94e9b7dc7da6300000000",
            "010000000300000002cebb1e29cc0ea6849b7eaddb1d95a82daa3d7aaa4f15ed6bf7bde9b430b565",
            "c6b8909250bd15cc105de8abcfdc017bddc889bc3efba0944eb261287ca37ca13bd20a",
        ),
    ),
    (
        "1ffd208cb52f2fe3d5b228a41c84fbbe35064feb8362ebfafdad9cf8a809da40",
        concat!(
            "000001190001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000005",
            "0000000264d23cc5d94d9d2788482e196fac669bc9ce9d0bd07c6601bd8bef5ba4362f9dc63448e2",
            "9963aef5ac34f1a3586e7dbc4e90d845d148dc5656c78a1d7a4d081b000000000100000001000000",
            "04f09f998249154c5210278d93d4207567100aba9b06f5d01fbf65c0ef5abb7bc508df20ff0670dc",
            "90783373f558f4ed9f84607fa584a54c47f248fcae042f52a323086d07",
        ),
    ),
    (
        "56f3c41f202bacc4c883bc90b7f894af8348fa66d58a293fe1818a77a27b676f",
        concat!(
            "000000f60001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000005",
            "000000011ffd208cb52f2fe3d5b228a41c84fbbe35064feb8362ebfafdad9cf8a809da4000000000",
            "010000000200000001216884329ff82af4c44b7f130d8442adaa46c7e2e9bcfb8bdb97ebd788084c",
            "8350aff7d71853baed5268c3feb1788ef9bf145830c6096c4a8587cd4db5c7dda305",
        ),
    ),
    (
        "2bfdcb5a547ee42a3375969f393bb1009fcf8d3a24126b7898f50fa2df40a33e",
        concat!(
            "0000011d0001eaeef6fd567c6e27ad54d9418c2902375613c0042d02e349401936ad8f057b7902d1",
            "e199b5f6ee9cd5e65e518a6aa83201bd8fee3ac5dfc65ea8b343e81411fc97000000000000000000",
            "00000000000000ed4928c628d1c2c6eae90338905995612959273a5c63f93636c14614ac8737d150",
            "0000000000000000000000000000000000000000000000000000000000000001176cb959c071d0b6",
            "7fbaca94e521fd6b44c7330cd0ace9bcd1542905c6fed73a00000000000000000000000000000006",
            "0000000156f3c41f202bacc4c883bc90b7f894af8348fa66d58a293fe1818a77a27b676f00000000",
            "04500000000000000000000000000000000000000000000000000000000000000000000000000000",
            "000000000000000005d57b8303b6666571acafefd5b56ba6a3ca2136d6cf800fb3177218d2ac08d1",
            "0ccabb4a866825434a0737d913cea949967e9f91dd831a61f110826f8ea0aa520c",
        ),
    ),
];
