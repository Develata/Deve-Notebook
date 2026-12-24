//! P7 part 1: how a command finds its branch, version and node at a real host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    host::{command, run},
    reads::{committed, make, node, refused},
};
use deve_app::{
    cli::path,
    session::{self, Branch, CallError, Node, Version},
};
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind,
    code::Code,
    request::{Command, CommandBase},
    wire::{self, At, Call, Reply, TreeRoot},
};
use deve_protocol::client::Response;

#[test]
fn a_branch_is_an_id_or_an_alias_of_this_host() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut client, _) = host.client().await;
        let other = BranchId([0x42; 16]);
        let put = Command::BranchAliasPut {
            name: "work",
            expected: None,
            to: other,
            intent: IntentId([9; 16]),
        };
        let put = Call::Command(command(&f, 9, put));
        assert!(matches!(
            client.call(&put).await.unwrap(),
            Response::Result(Reply::Command(_))
        ));
        let work = Branch::Alias("work".to_owned());
        assert_eq!(session::branch(&mut client, &work).await.unwrap(), other);
        // An ID needs no alias, and none is asked for.
        let unnamed = BranchId([0x43; 16]);
        let found = session::branch(&mut client, &Branch::Id(unnamed)).await;
        assert_eq!(found.unwrap(), unnamed);
        // The text of an ID is a name like any other.
        for name in ["Work", "42424242424242424242424242424242"] {
            let missing = session::branch(&mut client, &Branch::Alias(name.to_owned())).await;
            assert!(matches!(missing, Err(CallError::NoBranch(found)) if found == name));
        }
    });
}

#[test]
fn a_node_and_a_version_as_the_user_names_them() {
    run(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut client, _) = host.client().await;
        let main = BranchId::MAIN;
        let dir = make(
            &f,
            &mut client,
            2,
            NodeKind::Dir,
            NodeId::ROOT,
            "lit%2F",
            &[],
        )
        .await;
        let doc = make(
            &f,
            &mut client,
            3,
            NodeKind::Doc,
            node(dir),
            "100%25",
            &[dir],
        )
        .await;
        let anchor = Command::AnchorCreate {
            base: CommandBase {
                branch: main,
                base: [dir].into(),
                intent: IntentId([4; 16]),
            },
            name: "before",
            message: "",
        };
        let anchor = Call::Command(command(&f, 4, anchor));
        let anchor = committed(client.call(&anchor).await.unwrap());

        // Both spellings are one path, and one node.
        let literal = path::literal("/lit%2F/100%25").unwrap();
        let encoded = path::encoded("/lit%252F/100%2525").unwrap();
        assert_eq!(literal, encoded);
        let wanted = Node::Path(TreeRoot::Root, literal);
        let (id, kind, tip) = session::node(&mut client, main, &mut At::Tip.into(), &wanted)
            .await
            .unwrap();
        assert_eq!((id, kind), (node(doc), Some(NodeKind::Doc)));
        let heads = session::heads(&mut client, &tip).await.unwrap();
        assert!(heads.iter().any(|&head| head == doc), "{heads:?}");

        // Every way to name a version: at the first ones the document is not there yet.
        for (version, there) in [
            (Version::Tip, true),
            (Version::Heads(heads), true),
            (Version::Ref(tip.frontier_ref), true),
            (Version::Heads([dir].into()), false),
            (Version::Anchor(anchor), false),
        ] {
            let at = session::at(&mut client, &version).await.unwrap();
            match session::node(&mut client, main, &mut at.into(), &wanted).await {
                Ok((id, ..)) => assert!(there && id == node(doc), "{version:?}"),
                Err(CallError::Refused(refusal)) => {
                    assert!(!there, "{version:?}: {refusal:?}");
                    assert_eq!(refusal.code.name(), Code::PathNotFound.name());
                }
                Err(error) => panic!("{version:?}: {error}"),
            }
        }

        // An ID that nothing has is not looked up as a name, though the name is there.
        let unknown = NodeId([0xab; 32]);
        let name: &'static str = "ab".repeat(32).leak();
        make(
            &f,
            &mut client,
            5,
            NodeKind::Doc,
            NodeId::ROOT,
            name,
            &[dir],
        )
        .await;
        let named = Node::Path(TreeRoot::Root, vec![name.to_owned()]);
        let (id, kind, version) =
            session::node(&mut client, main, &mut At::Tip.into(), &Node::Id(unknown))
                .await
                .unwrap();
        assert_eq!((id, kind), (unknown, None), "nobody says what an ID is");
        assert_eq!(version.heads.unwrap().len(), version.count as usize);
        let (by_name, ..) = session::node(&mut client, main, &mut At::Tip.into(), &named)
            .await
            .unwrap();
        assert_ne!(by_name, unknown);

        // `--trash` starts elsewhere, and what is under the root is not there.
        let trashed = Node::Path(TreeRoot::Trash, vec![name.to_owned()]);
        let error = session::node(&mut client, main, &mut At::Tip.into(), &trashed)
            .await
            .unwrap_err();
        assert!(matches!(error, CallError::Refused(_)), "{error}");

        // The connection still serves after the refusals.
        let ask = Call::FrontierHeads(wire::FrontierHeads {
            frontier_ref: [0; 16],
            page: 0,
        });
        refused(
            &mut client,
            &ask,
            wire::Error::FrontierRefExpired(wire::Empty {}),
        )
        .await;
    });
}
