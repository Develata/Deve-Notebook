//! P7 part 3: the reads of the CLI, with the product binary and a host that a raw client
//! of the test asks too.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{
        Untouched, ask, done, everything, failed_line, listed, refused_as, result, root, said,
        terminal,
    },
    deve,
    host::{
        command,
        grant::{AUTHOR, grant_op, signed},
        run,
    },
    pages::{MOST_PAGES, Pages},
    private,
    reads::{Peer, committed, make, namesakes, node, splice},
    relay::{Fate, Seen, relay},
};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, NodeKind, OpId, Payload,
    json::Encode,
    request::{Command, CommandBase},
    wire::*,
};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::Read,
    os::fd::OwnedFd,
    process::{Command as Process, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

/// `run`, with the CLI built before its clock starts.
fn with_cli(test: impl Future<Output = ()>) {
    deve();
    run(test);
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

fn base(n: u16, heads: &[OpId]) -> CommandBase {
    let mut id = [0; 16];
    id[..2].copy_from_slice(&n.to_be_bytes());
    CommandBase {
        branch: BranchId::MAIN,
        base: heads.iter().copied().collect(),
        intent: IntentId(id),
    }
}

/// Run a command as request `n`.
async fn write(f: &Fixture, peer: &mut Peer, n: u16, command_: Command<'static>) {
    let mut call = command(f, 0, command_);
    call.request_id[..2].copy_from_slice(&n.to_be_bytes());
    match peer.call(&Call::Command(call)).await.unwrap() {
        Response::Result(Reply::Command(WriteAnswer {
            outcome: WriteOutcome::Receipt(receipt),
            ..
        })) => assert_eq!(receipt.state, ReceiptState::Committed, "{receipt:?}"),
        other => panic!("expected a receipt, got {other:?}"),
    }
}

/// Run a command that makes one op as request `n`, and its op.
async fn op(f: &Fixture, peer: &mut Peer, n: u16, command_: Command<'static>) -> OpId {
    let mut call = command(f, 0, command_);
    call.request_id[..2].copy_from_slice(&n.to_be_bytes());
    committed(peer.call(&Call::Command(call)).await.unwrap())
}

const TEXT: &str = "one \u{1b}[31mline\nand\ta second, which is longer than a page";

/// What the tests read: a directory, a document with every kind of history, two anchors of
/// one name, two aliases and two grants.
struct Notebook {
    notes: OpId,
    /// The document's ops: an insertion, a deletion, its undo and the undo's.
    ops: [OpId; 4],
    anchors: [OpId; 2],
}

async fn notebook(f: &Fixture, peer: &mut Peer) -> Notebook {
    let dir = make(f, peer, 2, NodeKind::Dir, NodeId::ROOT, "a\nb", &[]).await;
    let notes = make(f, peer, 3, NodeKind::Doc, NodeId::ROOT, "notes", &[dir]).await;
    let inserted = splice(f, peer, 4, node(notes), notes, (0, 0), TEXT).await;
    let deleted = splice(f, peer, 5, node(notes), inserted, (0, 4), "").await;
    let undo = Command::UndoIntent {
        base: base(6, &[deleted]),
        target_author: AUTHOR,
        target_intent: base(5, &[]).intent,
    };
    let undone = op(f, peer, 6, undo).await;
    let redo = Command::RedoOps {
        base: base(7, &[undone]),
        targets: [undone].into(),
    };
    let redone = op(f, peer, 7, redo).await;
    let mut anchors = Vec::new();
    for (n, at, message) in [(8, inserted, "first\nof two"), (9, redone, "")] {
        let anchor = Command::AnchorCreate {
            base: base(n, &[at]),
            name: "v\u{202e}1",
            message,
        };
        anchors.push(op(f, peer, n, anchor).await);
    }
    for (n, name) in [(10, "work"), (11, "a\nb")] {
        let put = Command::BranchAliasPut {
            name,
            expected: None,
            to: BranchId([n as u8; 16]),
            intent: base(n, &[]).intent,
        };
        write(f, peer, n, put).await;
    }
    let mut grant = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
    if let Payload::Grant(grant) = &mut grant.payload {
        grant.label = "la\u{1b}ptop".into();
        grant.authors[0].label = "Al\nice".into();
    }
    let grant = Call::EntrySubmit(f.entry(20, &signed(&grant)));
    committed(peer.call(&grant).await.unwrap());
    Notebook {
        notes,
        ops: [inserted, deleted, undone, redone],
        anchors: anchors.try_into().unwrap(),
    }
}

type AnyCall = Box<dyn Fn(At, Option<Token>) -> Call<'static>>;

/// One listing: its command, the same call by hand, how many pages it has at least, and a
/// part of what people read.
struct Case<'a> {
    words: &'a [&'a str],
    args: Vec<&'a str>,
    call: AnyCall,
    pages: usize,
    part: &'a str,
}

/// Every page as the wire has it, read by the test's own client.
async fn raw(peer: &mut Peer, call: &AnyCall) -> Vec<Value> {
    let (mut at, mut page) = (At::Tip, None);
    let mut seen = Pages::new(MOST_PAGES);
    let mut found = Vec::new();
    loop {
        let (text, next, held) = match peer.call(&call(at.clone(), page.take())).await.unwrap() {
            Response::Result(reply) => {
                let (next, held) = match &reply {
                    Reply::TreeList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::ViewGet(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::ViewCheckout(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::HistoryList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::AnchorList(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::IdentityGrants(r) => (&r.next, Some(r.version.frontier_ref)),
                    Reply::BranchAliasList(r) => (&r.next, None),
                    other => panic!("{other:?}"),
                };
                (reply.to_json(), next.clone(), held)
            }
            other => panic!("{other:?}"),
        };
        found.push(serde_json::from_str(&text).unwrap());
        seen.follow(next.as_ref());
        if next.is_none() {
            return found;
        }
        page = next;
        at = held.map_or(At::Tip, At::FrontierRef);
    }
}

/// Without the references, which are the host's own and differ from read to read.
fn without_refs(mut value: Value) -> Value {
    match &mut value {
        Value::Object(members) => {
            members.remove("frontier_ref");
            for member in members.values_mut() {
                *member = without_refs(member.take());
            }
        }
        Value::Array(items) => {
            for item in items {
                *item = without_refs(item.take());
            }
        }
        _ => {}
    }
    value
}

fn heads(at: &Frontier) -> String {
    let heads: Vec<_> = at.iter().map(id).collect();
    format!("heads:{}", heads.join(","))
}

#[test]
fn every_listing_is_what_a_raw_client_reads() {
    with_cli(async {
        let f = Fixture::initialized();
        // Every listing has several pages, and most rows several fragments.
        let host = f.start_with(|config, _| {
            let units = &mut config.reads.units;
            (units.grants, units.nodes, units.view) = (1, 1, 7);
            (units.history, units.anchors, units.aliases) = (3, 1, 2);
        });
        let (mut peer, _) = host.client().await;
        let book = notebook(&f, &mut peer).await;
        let doc = node(book.notes);
        let branch = BranchId::MAIN;
        let history = |author: Option<ActorId>, intent: Option<IntentId>| -> AnyCall {
            Box::new(move |at, page| {
                Call::HistoryList(HistoryList {
                    branch,
                    at,
                    doc,
                    filter: Some(HistoryFilter { author, intent }),
                    page,
                })
            })
        };
        let anchors = |name: Option<&'static str>| -> AnyCall {
            Box::new(move |at, page| {
                Call::AnchorList(AnchorList {
                    branch,
                    at,
                    name: name.map(Into::into),
                    page,
                })
            })
        };
        let view = |scope: Scope| -> AnyCall {
            Box::new(move |at, page| {
                Call::ViewGet(ViewGet {
                    branch,
                    at,
                    scope: scope.clone(),
                    page,
                })
            })
        };
        let grants = |grantee| -> AnyCall {
            Box::new(move |at, page| Call::IdentityGrants(IdentityGrants { at, grantee, page }))
        };
        let tree: AnyCall = Box::new(move |at, page| {
            Call::TreeList(TreeList {
                branch,
                at,
                parent: NodeId::ROOT,
                page,
            })
        });
        let aliases: AnyCall = Box::new(|_, page| Call::BranchAliasList(BranchAliasList { page }));
        let (key, nobody) = (f.key(), ActorId([0x77; 32]));
        let intent = base(5, &[]).intent;
        let (key_text, author, nobody_text, intent_text) =
            (id(key), id(AUTHOR), id(nobody), id(intent));
        let inserted = id(book.ops[0]);
        let whole = "  one \\u{1b}[31mline\\nand\\ta second, which is longer than a page\n";
        let on_notes = |more: &[&'static str]| [&["--path", "/notes"], more].concat();
        let case = |words, args, call, pages, part| Case {
            words,
            args,
            call,
            pages,
            part,
        };
        let cases = [
            case(&["tree", "list"], vec![], tree, 2, "/notes'"),
            case(
                &["view"],
                on_notes(&[]),
                view(Scope::Doc(doc)),
                5,
                "and\ta second, which is longer than a page",
            ),
            case(&["view"], vec!["--tree"], view(Scope::Tree), 1, "a%0Ab"),
            case(
                &["view"],
                vec!["--repository"],
                view(Scope::Repository),
                5,
                "which is longer than a page",
            ),
            case(&["history"], on_notes(&[]), history(None, None), 5, whole),
            case(
                &["history"],
                vec!["--path", "/notes", "--author", &author],
                history(Some(AUTHOR), None),
                5,
                &inserted,
            ),
            case(
                &["history"],
                vec!["--path", "/notes", "--author", &nobody_text],
                history(Some(nobody), None),
                1,
                "version: heads:",
            ),
            case(
                &["history"],
                vec!["--path", "/notes", "--intent", &intent_text],
                history(None, Some(intent)),
                1,
                "delete 4 at 0",
            ),
            case(&["anchor", "list"], vec![], anchors(None), 2, "v\\u{202e}1"),
            case(
                &["anchor", "list"],
                vec!["--name", "v\u{202e}1"],
                anchors(Some("v\u{202e}1")),
                2,
                "first\\nof two",
            ),
            case(
                &["anchor", "list"],
                vec!["--name", "v1"],
                anchors(Some("v1")),
                1,
                "version: heads:",
            ),
            case(&["branch", "list"], vec![], aliases, 3, " a\\nb\n"),
            case(
                &["identity", "grants"],
                vec![],
                grants(None),
                2,
                " Al\\nice\n",
            ),
            case(
                &["identity", "grants"],
                vec!["--grantee", &key_text],
                grants(Some(key)),
                2,
                " la\\u{1b}ptop\n",
            ),
        ];
        for case in cases {
            let Case {
                words,
                mut args,
                call,
                pages,
                part,
            } = case;
            let expected = raw(&mut peer, &call).await;
            // Read at that version, where there is one: the aliases have none.
            let at = expected[0]["version"]["heads"].as_array().map(|heads| {
                let heads: Vec<_> = heads.iter().map(|head| head.as_str().unwrap()).collect();
                format!("heads:{}", heads.join(","))
            });
            if let Some(at) = &at {
                args.extend(["--at", at]);
            }
            assert!(
                expected.len() >= pages,
                "{words:?}: {} pages",
                expected.len()
            );
            let given = listed(ask(&f, words, &args));
            assert_eq!(
                given.into_iter().map(without_refs).collect::<Vec<_>>(),
                expected.into_iter().map(without_refs).collect::<Vec<_>>(),
                "{words:?} {args:?}"
            );
            let text = done(ask(&f, words, &args));
            assert!(text.contains(part), "{part:?} is not in {text}");
        }

        // People read each op once, however many fragments it came in.
        let text = done(ask(&f, &["history"], &["--path", "/notes"]));
        for op in book.ops {
            let row = format!("\n{} ", id(op));
            assert_eq!(text.matches(&row).count(), 1, "{text}");
        }
        assert!(text.contains(&format!("undo {intent_text} of {author}\n")));
        assert!(
            text.contains(&format!("  of {}\n", id(book.ops[2]))),
            "{text}"
        );
        // And an anchor is what `--at` takes.
        let text = done(ask(&f, &["anchor", "list"], &[]));
        let at_first = format!("anchor:{}", id(book.anchors[0]));
        assert!(text.contains(&at_first), "{text}");
        let old = done(ask(&f, &["view"], &["--path", "/notes", "--at", &at_first]));
        assert!(old.ends_with(&format!("\n\n{TEXT}")), "{old}");
        let new = done(ask(&f, &["view"], &["--path", "/notes"]));
        assert!(new.ends_with(&format!("\n\n{}", &TEXT[4..])), "{new}");
        assert!(new.starts_with(&format!("version: heads:{}\n", id(book.ops[3]))));
    });
}

/// `cli_path_inputs`.
#[test]
fn a_node_has_two_spellings_and_an_id() {
    with_cli(async {
        let f = Fixture::initialized();
        {
            // A refused path is found before anyone is asked.
            let endpoint = Untouched::new(&f);
            let before = everything(f.base.path());
            for (option, text) in [
                ("--path", "a"),
                ("--path", "/a//b"),
                ("--path", "/a/"),
                ("--path", "/./a"),
                ("--path-encoded", "/lit%2F"),
                ("--path-encoded", "/a%0"),
                ("--path-encoded", "/%FF"),
            ] {
                for words in [&["tree", "list"][..], &["tree", "resolve"], &["history"]] {
                    let mut json = ask(&f, words, &[option, text]);
                    json.arg("--json");
                    let (exit, line, message) = failed_line(json);
                    assert_eq!((exit, &line["error"]), (2, &json!({"code": "InvalidPath"})));
                    let (exit, out, err) = said(ask(&f, words, &[option, text]));
                    assert_eq!((exit, &out[..]), (2, ""));
                    let words = words.join(" ");
                    assert_eq!(err, format!("deve {words}: InvalidPath\n{message}\n"));
                }
            }
            assert_eq!(everything(f.base.path()), before);
            endpoint.check();
            std::fs::remove_file(f.socket()).unwrap();
        }
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "lit%2F", &[]).await;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, node(dir), "100%25", &[dir]).await;
        for (option, text) in [
            ("--path", "/lit%2F/100%25"),
            ("--path-encoded", "/lit%252F/100%2525"),
        ] {
            let found = result(ask(&f, &["tree", "resolve"], &[option, text]));
            assert_eq!(found["id"], json!(id(doc)), "{text}");
            assert_eq!(found["kind"], json!("doc"));
            let version = format!("heads:{}", found["version"]["heads"][0].as_str().unwrap());
            assert_eq!(
                done(ask(&f, &["tree", "resolve"], &[option, text])),
                format!("version: {version}\nid: {}\nkind: doc\n", id(doc))
            );
        }

        // A name that is the text of an ID, and an ID that nothing has.
        let unknown = "ab".repeat(32);
        let named = make(
            &f,
            &mut peer,
            4,
            NodeKind::Dir,
            NodeId::ROOT,
            unknown.clone().leak(),
            &[dir],
        )
        .await;
        make(
            &f,
            &mut peer,
            5,
            NodeKind::Doc,
            node(named),
            "in it",
            &[named],
        )
        .await;
        let listing = |args: &[&str]| -> Vec<String> {
            let pages = listed(ask(&f, &["tree", "list"], args));
            let nodes = pages
                .iter()
                .flat_map(|page| page["nodes"].as_array().unwrap());
            nodes
                .map(|node| node["name"].as_str().unwrap().to_owned())
                .collect()
        };
        let path = format!("/{unknown}");
        assert_eq!(listing(&["--path", &path]), ["in it"]);
        assert_eq!(listing(&["--id", &id(named)]), ["in it"]);
        assert!(listing(&["--id", &unknown]).is_empty());
        assert_eq!(listing(&[]), [&unknown, "lit%2F"]);
        assert!(listing(&["--trash"]).is_empty());

        // Where a path ends too early, and where it goes on below a document.
        for (path, code, component) in [
            ("/lit%2F/none", "PathNotFound", 1),
            ("/lit%2F/100%25/x", "PathNotADirectory", 2),
        ] {
            for words in [&["tree", "resolve"][..], &["tree", "list"], &["view"]] {
                let mut json = ask(&f, words, &["--path", path]);
                json.arg("--json");
                let (exit, line, _) = failed_line(json);
                assert_eq!((exit, &line["error"]["code"]), (1, &json!(code)));
                assert_eq!(line["error"]["detail"]["component"], json!(component));
                let said = refused_as(ask(&f, words, &["--path", path]), &words.join(" "), code);
                assert!(
                    said.starts_with(&format!("component {component} ")),
                    "{said}"
                );
            }
        }
        assert!(!root(&f).exists(), "a read creates nothing");
    });
}

/// A document is not listed, and a directory has no text.
#[test]
fn a_path_to_the_wrong_kind_of_node_is_refused() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let doc = make(&f, &mut peer, 3, NodeKind::Doc, NodeId::ROOT, "doc", &[dir]).await;
        for (words, path, code) in [
            (&["tree", "list"][..], "/doc", "PathNotADirectory"),
            (&["view"], "/dir", "PathNotADocument"),
            (&["view"], "/", "PathNotADocument"),
            (&["checkout"], "/dir", "PathNotADocument"),
            (&["history"], "/dir", "PathNotADocument"),
        ] {
            refused_as(ask(&f, words, &["--path", path]), &words.join(" "), code);
        }
        // An ID says nothing about its node, and nobody else does (D105).
        let pages = listed(ask(&f, &["tree", "list"], &["--id", &id(doc)]));
        assert_eq!(pages[0]["nodes"], json!([]));
        let pages = listed(ask(&f, &["view"], &["--id", &id(dir)]));
        assert_eq!(pages[0]["parts"][0]["doc"]["text"], json!(""));
    });
}

/// `cli_name_output`.
#[test]
fn a_name_is_printed_as_a_path_that_leads_back() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let names = [
            "a\nb",
            "a%0Ab",
            "\u{1b}[2J",
            "\u{202e}cod.exe",
            "\u{9b}31m",
            "it's; \"$HOME\" `x`",
            "plain",
        ];
        let dir = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "\r in", &[]).await;
        let mut nodes = Vec::new();
        let mut last = dir;
        for (n, name) in (3..).zip(names) {
            last = make(&f, &mut peer, n, NodeKind::Doc, node(dir), name, &[last]).await;
            nodes.push(id(last));
        }
        // One of each in the trash too.
        for (n, name) in (30..).zip(names) {
            last = make(&f, &mut peer, n, NodeKind::Doc, NodeId::ROOT, name, &[last]).await;
            nodes.push(id(last));
            let delete = Command::TreeDelete {
                node: node(last),
                base: base(n + 20, &[last]),
            };
            last = op(&f, &mut peer, n + 20, delete).await;
        }
        let mut found = BTreeSet::new();
        for args in [&["--path", "/\r in"][..], &["--id", &id(dir)], &["--trash"]] {
            let text = done(ask(&f, &["tree", "list"], args));
            let raw =
                |c: char| (c.is_control() && c != '\n') || ('\u{202a}'..='\u{202e}').contains(&c);
            assert!(!text.contains(raw), "{text:?}");
            let mut lines = text.lines();
            assert!(lines.next().unwrap().starts_with("version: heads:"));
            assert_eq!(lines.clone().count(), names.len(), "{text}");
            for line in lines {
                let [kind, node, named] = line.splitn(3, ' ').collect::<Vec<_>>()[..] else {
                    panic!("{line}")
                };
                assert_eq!(kind, "doc");
                // Below an ID there is no path, only the ID.
                if args[0] == "--id" {
                    assert!(!named.contains("--path"), "{line}");
                    continue;
                }
                // Pasted into a shell, it leads to the same node.
                let resolve = ask(&f, &["tree", "resolve"], &[]);
                let mut shell = Process::new("/bin/sh");
                shell
                    .env_clear()
                    .args(["-c", &format!("exec \"$0\" \"$@\" {named}")])
                    .arg(resolve.get_program())
                    .args(resolve.get_args());
                assert_eq!(result(shell)["id"], json!(node), "{line}");
                found.insert(node.to_owned());
            }
        }
        assert_eq!(found, nodes.into_iter().collect());

        // A view of the tree has the names alone.
        let text = done(ask(&f, &["view"], &["--tree"]));
        assert!(text.contains(&format!(
            "dir {} in {} %0D%20in\n",
            id(dir),
            id(NodeId::ROOT)
        )));
        assert!(
            !text.contains(['\r', '\u{1b}', '\u{202e}', '\u{9b}']),
            "{text:?}"
        );
    });
}

#[test]
fn an_ambiguous_path_names_every_node_it_found() {
    with_cli(async {
        let f = Fixture::initialized();
        let first = {
            let host = f.start();
            let (mut peer, _) = host.client().await;
            make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "same", &[]).await
        };
        let kinds = [NodeKind::Dir, NodeKind::Doc];
        let entries = namesakes(&f, first, &kinds, 20);
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let mut found = vec![(id(first), "doc")];
        for (entry, kind) in entries.into_iter().zip(["dir", "doc"]) {
            let op = committed(peer.call(&Call::EntrySubmit(entry)).await.unwrap());
            found.push((id(op), kind));
        }
        found.sort();
        let ask = |json: &[&str]| {
            let mut command = ask(&f, &["tree", "resolve"], &["--path", "/same"]);
            command.args(json);
            command
        };
        let list: Vec<_> = found
            .iter()
            .map(|(id, kind)| format!("{kind} {id}"))
            .collect();
        assert_eq!(
            refused_as(ask(&[]), "tree resolve", "AmbiguousPath"),
            format!(
                "component 0 of the path names {}: name one with --id\n",
                list.join(", ")
            )
        );
        let (exit, line, _) = failed_line(ask(&["--json"]));
        let list: Vec<_> = found
            .iter()
            .map(|(id, kind)| json!({"id": id, "kind": kind}))
            .collect();
        assert_eq!(exit, 1);
        assert_eq!(line["error"]["detail"]["candidates"], json!(list));
    });
}

#[test]
fn a_branch_is_found_by_its_name() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let other = BranchId([0x42; 16]);
        let put = Command::BranchAliasPut {
            name: "work",
            expected: None,
            to: other,
            intent: IntentId([9; 16]),
        };
        write(&f, &mut peer, 9, put).await;
        make(
            &f,
            &mut peer,
            2,
            NodeKind::Doc,
            NodeId::ROOT,
            "on main",
            &[],
        )
        .await;
        for (name, branch) in [("work", other), ("main", BranchId::MAIN)] {
            assert_eq!(
                result(ask(&f, &["branch", "resolve"], &[name])),
                json!({"branch": id(branch)})
            );
            assert_eq!(
                done(ask(&f, &["branch", "resolve"], &[name])),
                format!("id: {}\n", id(branch))
            );
        }
        // The branch is part of every question about its nodes.
        let on = |args: &[&str]| {
            let mut json = ask(&f, &["tree", "resolve"], &["--path", "/on main"]);
            json.args(args).arg("--json");
            failed_line_or_done(json)
        };
        assert_eq!(on(&[]), "done");
        assert_eq!(on(&["--branch", "main"]), "done");
        assert_eq!(on(&["--branch-id", &id(BranchId::MAIN)]), "done");
        assert_eq!(on(&["--branch", "Work"]), "BranchNotFound");
        assert_eq!(on(&["--branch", &id(other)]), "BranchNotFound");
        let missing = ask(&f, &["branch", "resolve"], &["no\u{1b}ne"]);
        let said = refused_as(missing, "branch resolve", "BranchNotFound");
        assert!(!said.contains('\u{1b}') && said.contains("ne"), "{said:?}");
    });
}

/// `done`, or the code.
fn failed_line_or_done(command: Process) -> String {
    let (_, out, _) = said(command);
    let line: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
    match line["error"]["code"].as_str() {
        Some(code) => code.to_owned(),
        None => line["outcome"].as_str().unwrap().to_owned(),
    }
}

/// An error of the host's, in answer to `call`.
fn answered(call: &str, error: &Error<'_>) -> Fate {
    let call: Value = serde_json::from_str(call).unwrap();
    Fate::Say(format!(
        r#"{{"jsonrpc":"2.0","id":{},"error":{}}}"#,
        call["id"],
        error.to_json()
    ))
}

/// The CLI's side of a host that drops a version between two pages, as often as the counter
/// says. The host of `f` serves elsewhere from now on, and a relay stands at its place.
fn dropping(f: &mut Fixture, drops: usize) -> (Fixture, Seen, Arc<AtomicUsize>) {
    let elsewhere = f.base.path().join("elsewhere");
    private(&elsewhere);
    let front = Fixture {
        base: tempfile::tempdir().unwrap(),
        repo: f.repo,
        store: f.store.clone(),
        device: f.device.clone(),
        run: std::mem::replace(&mut f.run, elsewhere.clone()),
    };
    let drops = Arc::new(AtomicUsize::new(drops));
    let left = drops.clone();
    let seen = relay(&front, &elsewhere, move |text| {
        let take = |left: usize| left.checked_sub(1);
        let later_page = text.contains("\"view.get\"") && text.contains("\"page\"");
        if later_page
            && left
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, take)
                .is_ok()
        {
            return answered(text, &Error::FrontierRefExpired(Empty {}));
        }
        Fate::Pass
    });
    (front, seen, drops)
}

#[test]
fn a_dropped_version_is_registered_again_if_its_heads_are_known() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen, drops) = dropping(&mut f, 1);
        let host = f.start_with(|config, _| config.reads.units.view = 100);
        let (mut peer, _) = host.client().await;
        // Each document has one head. The tree's last op is below one of them.
        let mut all = Vec::new();
        let mut last = None;
        for n in 2..72 {
            let name: &'static str = format!("{n}").leak();
            let base: Vec<OpId> = last.into_iter().collect();
            let doc = make(&f, &mut peer, n, NodeKind::Doc, NodeId::ROOT, name, &base).await;
            let text = splice(&f, &mut peer, n + 100, node(doc), doc, (0, 0), "text").await;
            all.push(text);
            last = Some(doc);
        }
        let at = heads(&all.iter().copied().collect());
        let texts = |pages: &[Value]| {
            let parts = pages
                .iter()
                .flat_map(|page| page["parts"].as_array().unwrap());
            let texts = parts.filter_map(|part| part["doc"]["text"].as_str());
            texts.collect::<String>()
        };

        let view = ["view", "--repository"];
        let pages = listed(ask(&front, &view, &["--at", &at]));
        assert!(pages.len() > 2, "{}", pages.len());
        assert_eq!(texts(&pages), "text".repeat(70));
        assert!(pages[0]["version"].get("heads").is_none(), "too wide");
        let count = |method: &str| seen.methods().iter().filter(|m| *m == method).count();
        assert_eq!(count("frontier.finish"), 2, "given, dropped, given again");

        // People get the reference, which `--at` takes while the host holds it.
        let text = done(ask(&front, &view, &[]));
        let version = text.lines().next().unwrap().strip_prefix("version: ");
        let version = version.unwrap();
        assert!(version.starts_with("ref:"), "{version}");
        assert_eq!(done(ask(&front, &view, &["--at", version])), text);

        // A host that drops it each time is asked once more, and no further.
        drops.store(usize::MAX, Ordering::SeqCst);
        let (exit, _, err) = said(ask(&front, &view, &["--at", &at]));
        assert_eq!(exit, 1);
        assert!(err.starts_with("deve view: FrontierRefExpired\n"), "{err}");
        assert_eq!(count("frontier.finish"), 4);
    });
}

#[test]
fn a_dropped_version_whose_heads_are_not_known_ends_the_read() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen, _) = dropping(&mut f, usize::MAX);
        let host = f.start_with(|config, _| config.reads.units.view = 1);
        let (mut peer, _) = host.client().await;
        let doc = make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        splice(&f, &mut peer, 3, node(doc), doc, (0, 0), "text").await;
        // The pages that came are there, and the end says that they are not all.
        let mut json = ask(&front, &["view"], &["--path", "/doc"]);
        json.arg("--json");
        let (exit, out, err) = said(json);
        assert_eq!((exit, &err[..]), (1, ""));
        let lines: Vec<Value> = out
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert_eq!(lines[0]["page"]["parts"][0]["doc"]["text"], json!("t"));
        assert_eq!(lines[1]["error"]["code"], json!("FrontierRefExpired"));
        assert_eq!(lines[1]["outcome"], json!("refused"));
        let asked = seen.methods();
        assert!(!asked.contains(&"frontier.begin".to_owned()), "{asked:?}");
    });
}

/// S2 §7: control characters never reach the terminal raw. A file gets the text as it is.
#[test]
fn a_terminal_gets_no_raw_control_character() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let doc = make(
            &f,
            &mut peer,
            2,
            NodeKind::Doc,
            NodeId::ROOT,
            "n\u{1b}m",
            &[],
        )
        .await;
        let text = "a\u{1b}[2J\n\tb\u{202e}c";
        splice(&f, &mut peer, 3, node(doc), doc, (0, 0), text).await;
        let path = ["--path", "/n\u{1b}m"];
        for (words, args) in [
            (&["checkout"][..], &path[..]),
            (&["view"], &path),
            (&["checkout"], &["--repository"]),
        ] {
            let piped = done(ask(&f, words, args));
            let one = args == path;
            assert_eq!(piped.contains(text), one, "{piped:?}");
            let (mut user, program) = terminal();
            let mut command = ask(&f, words, args);
            command.stdin(Stdio::null());
            let shown = thread::spawn(move || {
                let mut all = Vec::new();
                let mut bytes = [0; 1024];
                while let Ok(count @ 1..) = user.read(&mut bytes) {
                    all.extend_from_slice(&bytes[..count]);
                }
                String::from_utf8(all).unwrap()
            });
            let mut child = {
                let program: OwnedFd = program.into();
                command.stdout(program).stderr(Stdio::piped());
                command.spawn().unwrap()
            };
            drop(command);
            assert!(child.wait().unwrap().success());
            let shown = shown.join().unwrap().replace("\r\n", "\n");
            assert!(shown.contains("\\u{202e}c"), "{shown:?}");
            let raw = |c: char| (c.is_control() && c != '\n' && c != '\t') || c == '\u{202e}';
            assert!(!shown.contains(raw), "{shown:?}");
        }
    });
}

/// `deve … | head -1`: the reader is gone, and the command ends as a failure.
#[test]
fn a_listing_that_nobody_reads_ends() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        for json in [false, true] {
            let mut command = ask(&f, &["tree", "list"], &[]);
            if json {
                command.arg("--json");
            }
            let mut running = Running::spawn(command);
            drop(running.child().stdout.take());
            let out = running.output(Instant::now() + WAIT);
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let said = String::from_utf8(out.stderr).unwrap();
            assert_eq!(said.contains("could not be written"), !json, "{said}");
            assert!(!said.contains("panic"), "{said}");
        }
    });
}
