use super::*;
use deve_model::{code::InvalidParamsReason::*, request::EditInput};

fn check(cmd: Command<'_>, error: Option<FieldError>) {
    let db = Db::new(&[fixture("g1")]);
    let mut e = db.engine();
    let r = request(cmd);
    let k = req("D1", 9);
    if error.is_some() {
        e.test_set_clock(Box::new(|| panic!("field check must precede clock")));
    }
    let session = e.open_session(k.creating_key).unwrap();
    let result = e.command(&session, k.request_id, &r);
    if let Some(reason) = error {
        assert_eq!(result.unwrap(), CommandAnswer::FieldError(reason));
    } else {
        if matches!(&r.form, request::RequestForm::Command(c) if matches!(c.command(), Command::UndoIntent {..} | Command::RedoOps {..}))
        {
            assert!(matches!(result, Err(CommandError::NotImplemented)));
        } else {
            assert_eq!(
                result.unwrap(),
                CommandAnswer::Settled(CommandSettlement::Unrecorded(
                    Code::CommandNeedsHostSession
                ))
            );
        }
    }
    let e = db.reopen(e);
    absent(&e, k, &r);
}

fn tree(name: &str, valid: bool) {
    let error = (!valid).then_some(FieldError::InvalidParams(Some(InvalidName)));
    for cmd in [
        Command::DocCreate {
            parent: NodeId::ROOT,
            base: base(1),
            name,
        },
        Command::DirCreate {
            parent: NodeId::ROOT,
            base: base(1),
            name,
        },
        Command::TreeRename {
            node: NodeId([1; 32]),
            base: base(1),
            name,
        },
    ] {
        check(cmd, error);
    }
}

fn anchor<'a>(name: &'a str, message: &'a str) -> Command<'a> {
    Command::AnchorCreate {
        base: base(1),
        name,
        message,
    }
}

#[test]
fn pending_methods_are_unrecorded() {
    for name in ["UN1", "RD1"] {
        let raw = unhex(vectors()["commands"][name]["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        let request::RequestForm::Command(c) = r.form else {
            unreachable!()
        };
        check(c.into_command(), None);
    }
}

#[test]
fn tree_anchor_and_alias_reach_session_check() {
    for name in ["T3", "T4", "T5", "T6", "T7", "AC1", "AL1", "AL3"] {
        let raw = unhex(vectors()["commands"][name]["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        let request::RequestForm::Command(c) = r.form else {
            unreachable!()
        };
        check(c.into_command(), None);
    }
}

#[test]
fn negative_tree_anchor_alias_vectors() {
    for name in ["N1", "N2", "N3", "N4"] {
        let v = &vectors()["negative"][name];
        let raw = unhex(v["request"].as_str().unwrap());
        assert!(RequestV1::decode_command(&raw).is_err(), "{name}");
    }
    for (names, reason) in [
        (
            &["X1", "X2"][..],
            FieldError::InvalidParams(Some(ReservedNode)),
        ),
        (
            &[
                "X3", "X4", "X5", "X6", "X10", "X11", "X12", "X13", "X14", "X16",
            ],
            FieldError::InvalidParams(Some(InvalidName)),
        ),
        (
            &["X7", "X17"],
            FieldError::InvalidParams(Some(MessageTooLong)),
        ),
        (&["X8"], FieldError::AliasReserved),
    ] {
        for &name in names {
            let raw = unhex(vectors()["negative"][name]["request"].as_str().unwrap());
            let r = RequestV1::decode_command(&raw).unwrap();
            let request::RequestForm::Command(c) = r.form else {
                unreachable!()
            };
            check(c.into_command(), Some(reason));
        }
    }
}

#[test]
fn splices_out_of_order() {
    for name in ["X9", "X15"] {
        let raw = unhex(vectors()["negative"][name]["request"].as_str().unwrap());
        let r = RequestV1::decode_command(&raw).unwrap();
        let request::RequestForm::Command(c) = r.form else {
            unreachable!()
        };
        check(c.into_command(), Some(FieldError::SplicesOutOfOrder));
    }
    for (pos, len, next) in [(1, 2, 1), (2, 0, 1), (u32::MAX, 1, u32::MAX)] {
        check(
            Command::DocEdit {
                doc: NodeId(world().id("c0").0),
                base: base(1),
                merge: true,
                input: EditInput::Splices(vec![
                    request::Splice { pos, len, text: "" },
                    request::Splice {
                        pos: next,
                        len: 0,
                        text: "Y",
                    },
                ]),
            },
            Some(FieldError::SplicesOutOfOrder),
        );
    }
}

/// Splices out of order, no-ops included, are refused before the lookup: a key
/// that holds a receipt answers with the field error, and keeps its receipt.
#[test]
fn splices_out_of_order_on_a_used_key() {
    let db = Db::host();
    let mut e = db.engine();
    let k = req("K", 1);
    let cmd = |list| {
        request(Command::DocEdit {
            doc: NodeId(world().id("c0").0),
            base: base(1),
            merge: false,
            input: EditInput::Splices(list),
        })
    };
    let splice = |pos, len| request::Splice { pos, len, text: "" };
    let used = cmd(vec![splice(0, 0)]);
    let kept = receipt(run(&mut e, k, &used));
    e.test_set_clock(Box::new(|| panic!("field check must precede clock")));
    let session = e.open_session(k.creating_key).unwrap();
    for list in [
        vec![splice(2, 0), splice(1, 0)],
        vec![splice(0, 2), splice(1, 0)],
    ] {
        let answer = e.command(&session, k.request_id, &cmd(list)).unwrap();
        assert_eq!(
            answer,
            CommandAnswer::FieldError(FieldError::SplicesOutOfOrder)
        );
    }
    assert_eq!(
        e.request_status(k, used.digest()).unwrap(),
        RequestStatus::Receipt(kept)
    );
}

#[test]
fn reserved_node() {
    for node in [NodeId::ROOT, NodeId::TRASH] {
        for cmd in [
            Command::TreeRename {
                node,
                base: base(1),
                name: "ok",
            },
            Command::TreeMove {
                node,
                base: base(1),
                dst: NodeId::ROOT,
            },
            Command::TreeDelete {
                node,
                base: base(1),
            },
            Command::TreeRestore {
                node,
                base: base(1),
                dst: NodeId::ROOT,
            },
        ] {
            check(cmd, Some(FieldError::InvalidParams(Some(ReservedNode))));
        }
    }
}

#[test]
fn tree_name_nul() {
    tree("a\0b", false);
}
#[test]
fn tree_name_slash() {
    tree("a/b", false);
    tree("a\\b", true);
}
#[test]
fn tree_name_length() {
    tree("", false);
    tree(&"界".repeat(85), true);
    tree(&"é".repeat(128), false);
}
#[test]
fn tree_name_dot() {
    for name in [".", ".."] {
        tree(name, false);
    }
    tree(".trash", true);
}

#[test]
fn anchor_name_length() {
    for name in ["", &"é".repeat(128)] {
        check(
            anchor(name, ""),
            Some(FieldError::InvalidParams(Some(InvalidName))),
        );
    }
    check(anchor(&"界".repeat(85), ""), None);
    check(anchor("\0", ""), None);
}

#[test]
fn message_too_long() {
    let msg = "é".repeat(8192);
    check(anchor("ok", &msg), None);
    check(
        anchor("ok", &(msg + "x")),
        Some(FieldError::InvalidParams(Some(MessageTooLong))),
    );
}

#[test]
fn alias_reserved() {
    for name in ["main", "Main"] {
        for cmd in [
            Command::BranchAliasPut {
                name,
                expected: None,
                to: MAIN,
                intent: base(1).intent,
            },
            Command::BranchAliasRemove {
                name,
                expected: MAIN,
                intent: base(1).intent,
            },
        ] {
            check(cmd, (name == "main").then_some(FieldError::AliasReserved));
        }
    }
}

#[test]
fn field_priority() {
    check(
        Command::TreeRename {
            node: NodeId::TRASH,
            base: base(1),
            name: "/",
        },
        Some(FieldError::InvalidParams(Some(ReservedNode))),
    );
    check(
        anchor("", &"a".repeat(16385)),
        Some(FieldError::InvalidParams(Some(InvalidName))),
    );
}

#[test]
fn whole_before_v1() {
    for merge in [false, true] {
        for draft in ["", "a whole draft"] {
            let diffs = deve_core::diff::calls_on_this_thread();
            check(
                Command::DocEdit {
                    doc: NodeId([1; 32]),
                    base: base(1),
                    merge,
                    input: EditInput::Whole(draft),
                },
                Some(FieldError::InvalidParams(None)),
            );
            assert_eq!(deve_core::diff::calls_on_this_thread(), diffs, "a diff ran");
        }
    }
    check(
        Command::DocEdit {
            doc: NodeId([1; 32]),
            base: base(1),
            merge: false,
            input: EditInput::Splices(vec![]),
        },
        None,
    );
}

#[test]
fn field_error_precedes_request_lookup() {
    // A recorded entry (a duplicate of an admitted op) holds the key.
    let db = Db::host();
    let mut e = db.engine();
    let k = req("D1", 9);
    let held = entry(&mut e, k, &[&fixture("c0")]);
    let Settlement::Receipt(held) = held else {
        panic!("{held:?}")
    };
    let r = request(Command::TreeDelete {
        node: NodeId::ROOT,
        base: base(1),
    });
    let session = e.open_session(k.creating_key).unwrap();
    assert_eq!(
        e.command(&session, k.request_id, &r).unwrap(),
        CommandAnswer::FieldError(FieldError::InvalidParams(Some(ReservedNode)))
    );
    let e = db.reopen(e);
    assert_eq!(
        e.request_status(k, r.digest()).unwrap(),
        RequestStatus::RequestConflict
    );
    persisted(&e, &held);
}
