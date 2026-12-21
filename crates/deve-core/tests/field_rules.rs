//! Differential checks against the public engine's P5-0 field gate.
use deve_core::{CommandAnswer, DeviceSignError, DeviceSigner, Engine, diff::DiffLimits};
use deve_ledger::{
    Descriptor, public_key, repo_id,
    store::{Options, Store},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};

use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, SignerKey,
    code::InvalidParamsReason::*,
    request::{
        Command,
        Command::*,
        CommandBase, EditInput,
        FieldError::{self, *},
        RequestV1, Splice,
    },
};

struct UnusedSigner;
impl DeviceSigner for UnusedSigner {
    fn public_key(&self) -> SignerKey {
        public_key(&[2; 32])
    }
    fn sign_op_body(&self, _: &[u8]) -> Result<[u8; 64], DeviceSignError> {
        panic!("no command may sign on an uninitialized store")
    }
}

fn base() -> CommandBase {
    CommandBase {
        branch: BranchId::MAIN,
        base: Frontier::root(),
        intent: IntentId::from_u64(1),
    }
}

#[test]
fn field_rules_match_engine() {
    for whole in [false, true] {
        let refused = Arc::new(AtomicBool::new(false));
        let clock = {
            let refused = refused.clone();
            move || {
                assert!(!refused.load(Relaxed), "a refused command read the clock");
                Some(1)
            }
        };
        let dir = tempfile::tempdir().unwrap();
        let root_key = public_key(&[1; 32]);
        let nonce = [0; 16];
        let repo = repo_id(&root_key, &nonce);
        let store = Store::create(
            dir.path(),
            &Descriptor { root_key, nonce },
            repo,
            Options::default(),
            &|| Some(1),
        )
        .unwrap();
        let mut engine = if whole {
            Engine::with_diff_limits(
                store,
                dir.path(),
                0,
                Box::new(UnusedSigner),
                Box::new(clock),
                DiffLimits::for_tests(100, 100),
            )
        } else {
            Engine::new(
                store,
                dir.path(),
                0,
                Box::new(UnusedSigner),
                Box::new(clock),
            )
        }
        .unwrap();
        let session = engine.open_session(UnusedSigner.public_key()).unwrap();
        let mut check = |command: Command<'_>, want: Option<FieldError>| {
            let model = command.fields(whole).err();
            assert_eq!(model, want, "{command:?}");
            let request = RequestV1::command(repo, ActorId::from_u64(3), command).unwrap();
            refused.store(want.is_some(), Relaxed);
            let actual = match engine.command(&session, [3; 16], &request).unwrap() {
                CommandAnswer::FieldError(err) => Some(err),
                CommandAnswer::Settled(_) => None,
            };
            assert_eq!(actual, model, "{request:?}");
        };
        let id = NodeId::from_u64(42);
        for node in [NodeId::ROOT, NodeId::TRASH, id] {
            let want = (node != id).then_some(InvalidParams(ReservedNode));
            check(
                TreeRename {
                    node,
                    base: base(),
                    name: ".",
                },
                want.or(Some(InvalidParams(InvalidName))),
            );
            check(TreeDelete { node, base: base() }, want);
            for dst in [NodeId::ROOT, NodeId::TRASH] {
                check(
                    TreeMove {
                        node,
                        base: base(),
                        dst,
                    },
                    want,
                );
                check(
                    TreeRestore {
                        node,
                        base: base(),
                        dst,
                    },
                    want,
                );
            }
        }
        let exact = format!("{}a", "é".repeat(127));
        let long = "é".repeat(128);
        for name in ["", ".", "..", "a/b", "a\0", "a", "...", &exact, &long] {
            let want = matches!(name, "" | "." | ".." | "a/b" | "a\0")
                .then_some(InvalidParams(InvalidName))
                .or((name == long).then_some(InvalidParams(InvalidName)));
            check(
                DocCreate {
                    parent: NodeId::ROOT,
                    base: base(),
                    name,
                },
                want,
            );
            check(
                DirCreate {
                    parent: NodeId::TRASH,
                    base: base(),
                    name,
                },
                want,
            );
            check(
                TreeRename {
                    node: id,
                    base: base(),
                    name,
                },
                want,
            );
            let anchor = (name.is_empty() || name == long).then_some(InvalidParams(InvalidName));
            check(
                AnchorCreate {
                    base: base(),
                    name,
                    message: "",
                },
                anchor,
            );
        }
        let message = "🙂".repeat(4096);
        check(
            AnchorCreate {
                base: base(),
                name: "\0",
                message: &message,
            },
            None,
        );
        let over = message + "x";
        check(
            AnchorCreate {
                base: base(),
                name: "ok",
                message: &over,
            },
            Some(InvalidParams(MessageTooLong)),
        );
        check(
            AnchorCreate {
                base: base(),
                name: "",
                message: &over,
            },
            Some(InvalidParams(InvalidName)),
        );
        for name in ["main", "Main", "main\0", "", &over] {
            let want = (name == "main").then_some(AliasReserved);
            for expected in [None, Some(BranchId::MAIN)] {
                check(
                    BranchAliasPut {
                        name,
                        expected,
                        to: BranchId::MAIN,
                        intent: base().intent,
                    },
                    want,
                );
            }
            check(
                BranchAliasRemove {
                    name,
                    expected: BranchId::MAIN,
                    intent: base().intent,
                },
                want,
            );
        }
        for merge in [false, true] {
            for draft in ["", "a whole draft"] {
                let input = EditInput::Whole(draft);
                let command = DocEdit {
                    doc: id,
                    base: base(),
                    merge,
                    input,
                };
                check(command, (!whole).then_some(Unsupported));
            }
        }
        let edit = |input| DocEdit {
            doc: id,
            base: base(),
            merge: false,
            input,
        };
        let list = |values: &[(u32, u32)]| {
            edit(EditInput::Splices(
                values
                    .iter()
                    .map(|&(pos, len)| Splice { pos, len, text: "" })
                    .collect(),
            ))
        };
        check(list(&[]), None);
        check(list(&[(0, 0), (0, 1), (1, 0), (u32::MAX, 1)]), None);
        check(
            list(&[(0, 1), (1, 3), (2, 0), (0, 1)]),
            Some(SplicesOutOfOrder(2)),
        );
        check(list(&[(1, 0), (0, 0)]), Some(SplicesOutOfOrder(1)));
        check(
            list(&[(u32::MAX, 1), (u32::MAX, 0)]),
            Some(SplicesOutOfOrder(1)),
        );
        engine.close().unwrap();
    }
}
