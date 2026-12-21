//! D3 charges the original JSON length including the envelope.
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, SignerKey,
    json::{self, Encode, Outgoing},
    request::{
        Command, Command::*, CommandBase, CommandV1, EditInput, MAX_ANCHOR_MESSAGE_LEN,
        MAX_NAME_LEN, RequestForm, RequestV1, Splice,
    },
    wire::*,
};

const REPO: RepoId = RepoId([1; 32]);

fn check(call: Call<'_>, wide: bool) -> usize {
    let n = Outgoing::Call("1", &call).encoded_len();
    // Fill the last partial set element with a longer legal call ID.
    let id = "1".repeat(if wide { 1 + MESSAGE_BYTES - n } else { 1 });
    let message = Outgoing::Call(&id, &call).to_json();
    assert!(!wide || message.len() == MESSAGE_BYTES);
    let mut scratch = json::Scratch::default();
    let decoded = json::parse_call(&message)
        .unwrap()
        .unwrap()
        .method(true)
        .unwrap()
        .decode(Default::default(), &mut scratch)
        .unwrap();
    let bytes = match decoded {
        Call::Command(c) => RequestV1 {
            repo: c.repo,
            form: RequestForm::Command(c.command),
        }
        .encode(),
        Call::EntrySubmit(e) => {
            RequestV1::signed_entry(e.repo, &e.frames.iter().collect::<Vec<_>>())
                .unwrap()
                .encode()
        }
        _ => unreachable!(),
    };
    assert!(
        bytes.len() <= message.len() * 4 / 3,
        "{}: {} canonical, {} JSON",
        call.method().name(),
        bytes.len(),
        message.len()
    );
    bytes.len()
}

fn command(c: Command<'_>) -> Call<'_> {
    Call::Command(CommandCall {
        command: CommandV1::new(ActorId([5; 32]), c).unwrap(),
        creating_key: SignerKey([2; 32]),
        request_id: [3; 16],
        digest: [4; 32],
        repo: REPO,
        method_version: 1,
    })
}

#[test]
fn command_extremes() {
    let node = NodeId([3; 32]);
    let intent = IntentId([4; 16]);
    let branch = BranchId::MAIN;
    let name = "a".repeat(MAX_NAME_LEN);
    let message = "x".repeat(MAX_ANCHOR_MESSAGE_LEN);
    for wide in [false, true] {
        let base = || CommandBase {
            branch,
            intent,
            base: Frontier::root(),
        };
        let name = if wide { name.as_str() } else { "a" };
        let filler = "a".repeat(MESSAGE_BYTES);
        let commands = [
            DocCreate {
                parent: node,
                base: base(),
                name,
            },
            DirCreate {
                parent: node,
                base: base(),
                name,
            },
            TreeRename {
                node,
                base: base(),
                name,
            },
            TreeMove {
                node,
                base: base(),
                dst: node,
            },
            TreeDelete { node, base: base() },
            TreeRestore {
                node,
                base: base(),
                dst: node,
            },
            DocEdit {
                doc: node,
                base: base(),
                merge: !wide,
                input: EditInput::Splices(if wide {
                    vec![Splice {
                        pos: u32::MAX,
                        len: u32::MAX,
                        text: "",
                    }]
                } else {
                    vec![]
                }),
            },
            AnchorCreate {
                base: base(),
                name,
                message: if wide { &message } else { "" },
            },
            UndoIntent {
                base: base(),
                target_author: ActorId([5; 32]),
                target_intent: intent,
            },
            RedoOps {
                base: base(),
                targets: Default::default(),
            },
            BranchAliasPut {
                name: "",
                expected: wide.then_some(branch),
                to: branch,
                intent,
            },
            BranchAliasRemove {
                name: "",
                expected: branch,
                intent,
            },
        ];
        for mut c in commands {
            if wide {
                let room = MESSAGE_BYTES - Outgoing::Call("1", &command(c.clone())).encoded_len();
                let ids = (0..((room + 1) / 67) as u64).map(OpId::from_u64);
                match &mut c {
                    DocEdit {
                        input: EditInput::Splices(s),
                        ..
                    } => s[0].text = &filler[..room],
                    DocEdit { .. } => unreachable!(),
                    BranchAliasPut { name, .. } | BranchAliasRemove { name, .. } => {
                        *name = &filler[..room]
                    }
                    RedoOps { targets, .. } => *targets = ids.collect(),
                    DocCreate { base, .. }
                    | DirCreate { base, .. }
                    | TreeRename { base, .. }
                    | TreeMove { base, .. }
                    | TreeDelete { base, .. }
                    | TreeRestore { base, .. }
                    | AnchorCreate { base, .. }
                    | UndoIntent { base, .. } => base.base = ids.collect(),
                }
            }
            check(command(c), wide);
        }
    }
}

#[test]
fn empty_frame_costs_three_against_four() {
    let entry = |n| {
        Call::EntrySubmit(EntrySubmit {
            creating_key: SignerKey([2; 32]),
            request_id: [3; 16],
            digest: [4; 32],
            repo: REPO,
            frames: Frames::new(std::iter::repeat_n(&[][..], n)).unwrap(),
        })
    };
    let len = |n| Outgoing::Call("1", &entry(n)).encoded_len();
    let extra = (MESSAGE_BYTES - len(1)) / 3;
    assert_eq!(len(extra + 1) - len(1), 3 * extra);
    assert_eq!(
        check(entry(extra + 1), true) - check(entry(1), false),
        4 * extra
    );
}
