//! Three independent writers. Each round starts from the same version
//! on both screens, then all three work before either screen is polled.
use super::*;
use common::{cli::ask, writes::told};
use deve_model::json::Encode;
use std::process::Command as Process;

fn id(n: NodeId) -> String {
    n.to_json().trim_matches('"').into()
}

fn cli(f: &Fixture, action: &Action) -> Process {
    let target = id(action.target().unwrap());
    match action {
        Action::Rename { name, .. } => {
            ask(f, &["tree", "rename"], &["--id", &target, "--name", name])
        }
        Action::Move { dst, .. } => ask(
            f,
            &["tree", "move"],
            &["--id", &target, "--to-id", &id(*dst)],
        ),
        Action::Delete { .. } => ask(f, &["tree", "delete"], &["--id", &target]),
        Action::Restore { dst, .. } => ask(
            f,
            &["tree", "restore"],
            &["--id", &target, "--to-id", &id(*dst)],
        ),
        _ => unreachable!(),
    }
}

fn random(seed: &mut u64, choices: usize) -> usize {
    *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (*seed >> 32) as usize % choices
}

fn pick(seed: &mut u64, node: NodeId, parent: NodeId, dir: NodeId, name: String) -> Action {
    if parent == NodeId::TRASH {
        let dst = [dir, NodeId::ROOT][random(seed, 2)];
        return Action::Restore { node, dst };
    }
    match random(seed, 3) {
        0 => Action::Rename { node, name },
        1 => Action::Move {
            node,
            dst: if parent == dir { NodeId::ROOT } else { dir },
        },
        _ => Action::Delete { node },
    }
}

async fn settled(t: &mut Tree, id: RequestId) -> TreeState {
    given(t, id).await;
    let end = ended(t, id).await;
    t.shown(id).unwrap();
    end.state
}

#[test]
fn client_tree_follows() {
    // Each round starts an actual CLI with its own journal and process limit.
    common::host::run_within(Duration::from_secs(180), async {
        let mut seed = 0xd156_6b04_eed3_1957;
        let f = Fixture::initialized();
        let host = f.start();
        let mut p = peer(&host).await;
        let dir = node(make(&f, &mut p, 1, NodeKind::Dir, NodeId::ROOT, "d", &[]).await);
        let mut pool = Vec::new();
        for (i, name) in ["a", "b", "c", "e", "f", "g"].into_iter().enumerate() {
            pool.push(node(
                make(
                    &f,
                    &mut p,
                    i as u16 + 2,
                    NodeKind::Doc,
                    NodeId::ROOT,
                    name,
                    &[],
                )
                .await,
            ));
        }
        let a = Shell::new(&f);
        let b = Shell::at(&f, f.base.path().join("second"));
        let mut left = open(&a).await;
        let mut right = open(&b).await;
        let mut trashed = false;
        for round in 0..12 {
            let mut available = pool.clone();
            let [one, two, three] = std::array::from_fn(|i| {
                let n = available.swap_remove(random(&mut seed, available.len()));
                let parent = left.node(n).unwrap().parent;
                assert_eq!(right.node(n).unwrap().parent, parent);
                pick(&mut seed, n, parent, dir, format!("名{round}-{i}"))
            });
            let command = cli(&f, &three);
            let other = tokio::task::spawn_blocking(move || told(command));
            let l = left.submit(one.clone()).unwrap();
            let r = right.submit(two.clone()).unwrap();
            assert_eq!(
                settled(&mut left, l).await,
                TreeState::Done(one.target().unwrap())
            );
            assert_eq!(
                settled(&mut right, r).await,
                TreeState::Done(two.target().unwrap())
            );
            let told = other.await.unwrap();
            assert_eq!(told.exit, 0, "{told:?}");
            assert_eq!(told.own()["receipt"]["state"], "committed");
            let expected = read_tree(&mut p).await;
            for command in [one, two, three] {
                let (_, parent, name) = &expected.nodes[&command.target().unwrap()];
                match command {
                    Action::Delete { .. } => assert_eq!(*parent, NodeId::TRASH),
                    Action::Rename { name: new, .. } => assert_eq!(name, &new),
                    Action::Move { dst, .. } | Action::Restore { dst, .. } => {
                        assert_eq!(*parent, dst)
                    }
                    _ => unreachable!(),
                }
            }
            trashed |= expected.nodes.values().any(|n| n.1 == NodeId::TRASH);
            for t in [&mut left, &mut right] {
                converge(t, &expected).await;
            }
        }
        assert!(trashed);
        for t in [&mut left, &mut right] {
            t.close().await.unwrap();
        }
        for app in [a, b] {
            assert_eq!(app.attempts(), 1);
            assert!(app.files.commands(f.repo).unwrap().entries.is_empty());
            app.stop().await;
        }
    });
}
