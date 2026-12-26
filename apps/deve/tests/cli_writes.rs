//! P7 part 4: the writes of the CLI, with the product binary and a host that a raw client
//! of the test asks too.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, Running, WAIT,
    cli::{
        Untouched, ask, asked, at_terminal, bare, done, everything, failed_line, in_places, output,
        refused_as, result, root, said,
    },
    host::{
        command,
        grant::{AUTHOR, grant_op, signed},
    },
    private,
    reads::{Peer, committed, make, node, splice},
    relay::{Fate, answered, behind, method},
    writes::{
        Gate, Lossy, commits, created, end_host, entries, files, inside, listing, request_of, tell,
        text, told, with_cli,
    },
};
use deve_app::cli::Env;
use deve_ledger::store::Options;
use deve_model::{
    ActorId, ActorKind, BranchId, IntentId, NodeId, NodeKind, OpId, Payload, Revocation,
    RevocationReason,
    json::Encode,
    request::{Command, CommandBase, EditInput, Splice},
    wire::*,
};
use deve_protocol::client::{Response, fingerprint};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::process::CommandExt,
    path::Path,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

/// A file with this content in the test's directory.
fn input(f: &Fixture, name: &str, content: impl AsRef<[u8]>) -> String {
    let path = f.base.path().join(name);
    fs::write(&path, content).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A file with these splices, each a position, a length and a text.
fn splices(f: &Fixture, name: &str, splices: &[(usize, usize, &str)]) -> String {
    let splice = |(pos, len, text): &_| json!({"pos": pos, "len": len, "text": text});
    let splices: Vec<Value> = splices.iter().map(splice).collect();
    input(f, name, serde_json::to_string(&splices).unwrap())
}

/// The version after a write, as the next one names it.
fn next(settled: &Value) -> String {
    let base = &settled["next_base"]["version"];
    let named = base["frontier_ref"].as_str();
    format!("ref:{}", named.unwrap_or_else(|| panic!("{settled}")))
}

fn names(nodes: &[(String, NodeKind, NodeId)]) -> Vec<&str> {
    nodes.iter().map(|(name, ..)| name.as_str()).collect()
}

/// A raw edit of one splice as request `n`, with an intent of its own choice.
async fn edit(
    f: &Fixture,
    peer: &mut Peer,
    (n, intent): (u8, u8),
    (doc, base): (NodeId, OpId),
    text: &'static str,
) -> OpId {
    let base = CommandBase {
        branch: BranchId::MAIN,
        base: [base].into(),
        intent: IntentId([intent; 16]),
    };
    let splice = Splice {
        pos: 0,
        len: 0,
        text,
    };
    let edit = Command::DocEdit {
        doc,
        base,
        merge: false,
        input: EditInput::Splices(vec![splice]),
    };
    committed(
        peer.call(&Call::Command(command(f, n, edit)))
            .await
            .unwrap(),
    )
}

async fn aliases(peer: &mut Peer) -> Vec<(String, BranchId)> {
    let call = Call::BranchAliasList(BranchAliasList { page: None });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::BranchAliasList(page)) => page
            .aliases
            .iter()
            .map(|alias| (alias.name.to_string(), alias.branch))
            .collect(),
        other => panic!("{other:?}"),
    }
}

/// Every write that is not `grant` or `init`, each checked by a fresh client after the
/// store was opened again.
#[test]
fn cli_write_commands() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();

        let docs = created(&commits(&f, &["dir", "create"], &["--path", "/docs"]));
        let first = created(&commits(&f, &["doc", "create"], &["--path", "/docs/a b"]));
        // The other spelling of the same directory, and its ID.
        let more = commits(
            &f,
            &["dir", "create"],
            &["--path-encoded", "/%64ocs/m%20re"],
        );
        let more = created(&more);
        let docs_id = id(docs);
        let by_id = ["--parent-id", &docs_id, "--name", "not a%20path"];
        let second = created(&commits(&f, &["doc", "create"], &by_id));

        // An edit against the newest version, and one against the version that came of it.
        let file = splices(&f, "input", &[(0, 0, "one\ntwo\n")]);
        let args = ["--path", "/docs/a b", "--base", "tip", "--splices", &file];
        let edited = commits(&f, &["doc", "edit"], &args);
        let at = next(&edited);
        let file = splices(&f, "input", &[(0, 3, "1"), (4, 0, "and ")]);
        let first_id = id(first);
        let args = ["--id", &first_id, "--base", &at, "--splices", &file];
        commits(&f, &["doc", "edit"], &args);

        // Each of the next steps is there for a host that has only the store. Between them
        // one host ends and the next begins.
        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        assert_eq!(text(&mut peer, first).await, "1\nand two\n");
        drop(peer);

        // The tree: a new name, another directory, the trash, and back from there.
        let args = ["--path", "/docs/m%20re", "--name", "never"];
        let missing = tell(&f, &["tree", "rename"], &args);
        assert_eq!((missing.exit, missing.code()), (1, "PathNotFound"));
        let args = ["--id", &id(more), "--name", "more"];
        commits(&f, &["tree", "rename"], &args);
        let args = ["--path", "/docs/a b", "--to-path", "/docs/more"];
        commits(&f, &["tree", "move"], &args);
        let third = created(&commits(&f, &["doc", "create"], &["--path", "/gone"]));
        commits(&f, &["tree", "delete"], &["--path", "/gone"]);
        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        let gone = [("gone".to_owned(), NodeKind::Doc, third)];
        assert_eq!(listing(&mut peer, NodeId::TRASH).await, gone);
        drop(peer);
        let args = ["--trash", "--path", "/gone", "--to-id", &docs_id];
        commits(&f, &["tree", "restore"], &args);

        // A name for a version, and for a branch.
        let at = edited["receipt"]["ops"][0]["op"].as_str().unwrap();
        let at = format!("heads:{at}");
        let args = ["v1", "--message", "first\nof all", "--base", &at];
        let anchor = commits(&f, &["anchor", "create"], &args);
        let work = commits(&f, &["branch", "put"], &["work", "--new"]);
        let work = work["request"]["intent"].as_str().unwrap().len();
        assert_eq!(work, 32, "an alias has an intent too");
        let branch = result(ask(&f, &["branch", "resolve"], &["work"]));
        let branch = branch["branch"].as_str().unwrap().to_owned();
        commits(&f, &["branch", "put"], &["again", "--new"]);
        let again = result(ask(&f, &["branch", "resolve"], &["again"]));
        let again = again["branch"].as_str().unwrap().to_owned();
        assert!(again != branch && [&again, &branch].iter().all(|id| **id != "00".repeat(16)));
        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        let there = aliases(&mut peer).await;
        assert_eq!(there.len(), 3, "main, and both: {there:?}");
        drop(peer);
        commits(&f, &["branch", "remove"], &["again", "--expected", &again]);
        let other = "0b".repeat(16);
        let args = ["work", "--to", &other, "--expected", &branch];
        commits(&f, &["branch", "put"], &args);
        commits(&f, &["branch", "put"], &["old", "--to", &other]);
        let args = ["old", "--expected", &other];
        commits(&f, &["branch", "remove"], &args);

        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        assert_eq!(
            listing(&mut peer, NodeId::ROOT).await,
            [("docs".to_owned(), NodeKind::Dir, docs)]
        );
        let mut inside = listing(&mut peer, docs).await;
        inside.sort();
        let mut expected = [
            ("not a%20path".to_owned(), NodeKind::Doc, second),
            ("gone".to_owned(), NodeKind::Doc, third),
            ("more".to_owned(), NodeKind::Dir, more),
        ];
        expected.sort();
        assert_eq!(inside, expected);
        assert_eq!(
            listing(&mut peer, more).await,
            [("a b".to_owned(), NodeKind::Doc, first)]
        );
        assert!(listing(&mut peer, NodeId::TRASH).await.is_empty());
        assert_eq!(text(&mut peer, first).await, "1\nand two\n");
        assert_eq!(
            aliases(&mut peer).await,
            [
                ("main".to_owned(), BranchId::MAIN),
                ("work".to_owned(), BranchId([0x0b; 16]))
            ]
        );
        let anchors = common::cli::listed(ask(&f, &["anchor", "list"], &[]));
        let anchors = anchors[0]["anchors"].as_array().unwrap();
        assert_eq!(anchors.len(), 1, "{anchors:?}");
        assert_eq!(anchors[0]["message"], "first\nof all");
        assert_eq!(anchors[0]["name"], "v1");
        assert_eq!(anchors[0]["id"], anchor["receipt"]["ops"][0]["op"]);
        // It names the version that was given: the text of then.
        let anchor = format!("anchor:{}", anchors[0]["id"].as_str().unwrap());
        let args = ["--id", &first_id, "--at", &anchor];
        let then = common::cli::done(ask(&f, &["view"], &args));
        assert!(then.ends_with("\n\none\ntwo\n"), "{then}");
        assert!(entries(&f).is_empty(), "every result was given");
    });
}

/// An undo without a base takes back what its intent did in every document, and a redo of
/// its ops brings it back.
#[test]
fn an_undo_covers_every_document_of_its_intent() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let one = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "one", &[]).await;
        let two = make(
            &f,
            &mut peer,
            301,
            NodeKind::Doc,
            NodeId::ROOT,
            "two",
            &[one],
        )
        .await;
        let both = edit(&f, &mut peer, (20, 9), (node(one), one), "both").await;
        edit(&f, &mut peer, (21, 9), (node(two), two), "both").await;
        let kept = edit(&f, &mut peer, (22, 10), (node(one), both), "kept").await;
        let intent = "09".repeat(16);

        let undone = commits(&f, &["undo"], &[&intent]);
        assert_eq!(text(&mut peer, node(one)).await, "kept");
        assert_eq!(text(&mut peer, node(two)).await, "");
        let ops = undone["receipt"]["ops"].as_array().unwrap();
        let undos: Vec<&str> = ops.iter().map(|op| op["op"].as_str().unwrap()).collect();
        assert_eq!(undos.len(), 2, "one for each document: {undone}");
        let changed = undone["detail"]["visible_changed"].as_array().unwrap();
        assert_eq!(changed.len(), 2, "{undone}");
        assert!(changed.iter().all(|dag| dag["changed"] == true));

        let author = id(AUTHOR);
        let nothing = tell(&f, &["undo"], &[&"0d".repeat(16), "--author", &author]);
        assert_eq!((nothing.exit, nothing.code()), (1, "EmptyUndo"));

        commits(&f, &["redo"], &undos);
        drop(host);
        let host = f.start();
        let mut peer = host.client().await.0;
        for (doc, parts) in [(one, &["both", "kept"][..]), (two, &["both"])] {
            let text = text(&mut peer, node(doc)).await;
            assert_eq!(text.len(), 4 * parts.len(), "{text}");
            assert!(parts.iter().all(|part| text.contains(part)), "{text}");
        }

        // On a base that names one document, the other stays as it is.
        let base = format!("heads:{}", id(kept));
        let args = [&intent[..], "--base", &base];
        commits(&f, &["undo"], &args);
        assert_eq!(text(&mut peer, node(one)).await, "kept");
        assert_eq!(text(&mut peer, node(two)).await, "both");
    });
}

/// What the user named is refused where it leads to nothing, or to something else.
#[test]
fn a_name_that_leads_elsewhere_is_refused() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        make(&f, &mut peer, 301, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;
        let file = splices(&f, "input", &[(0, 0, "text")]);
        for (words, args, code) in [
            (
                &["doc", "create"][..],
                &["--path", "/doc/new"][..],
                "PathNotADirectory",
            ),
            (
                &["doc", "edit"],
                &["--path", "/dir", "--base", "tip", "--splices", &file],
                "PathNotADocument",
            ),
            (
                &["tree", "move"],
                &["--path", "/dir", "--to-path", "/doc"],
                "PathNotADirectory",
            ),
            (
                &["tree", "delete"],
                &["--path", "/dir", "--base", "heads:"],
                "PathNotFound",
            ),
            (
                &["doc", "create"],
                &["--path", "/new", "--branch", "none"],
                "BranchNotFound",
            ),
            (
                &["anchor", "create"],
                &["v", "--base", &format!("ref:{}", "00".repeat(16))],
                "FrontierRefExpired",
            ),
            // A path is no other spelling of an ID.
            (
                &["tree", "delete"],
                &["--path", &format!("/{}", "ab".repeat(32))],
                "PathNotFound",
            ),
        ] {
            let told = tell(&f, words, args);
            assert_eq!((told.exit, told.code()), (1, code), "{words:?} {args:?}");
            assert!(told.last.get("request").is_none(), "nothing was made");
        }
        // The other way round the host is asked for the ID, whatever is called so.
        let name = "ab".repeat(32);
        make(
            &f,
            &mut peer,
            302,
            NodeKind::Doc,
            NodeId::ROOT,
            name.clone().leak(),
            &[],
        )
        .await;
        let told = tell(&f, &["tree", "delete"], &["--id", &name]);
        assert_eq!((told.exit, told.code()), (1, "NodeNotInBase"), "{told:?}");
        assert_eq!(
            told.own()["receipt"]["state"]["rejected"]["code"],
            "NodeNotInBase"
        );
        assert_eq!(listing(&mut peer, NodeId::ROOT).await.len(), 3);
    });
}

/// `cli_stale_tree_delete`: a path is looked up once. Here it leads elsewhere before the
/// host has the request: before the CLI sends it, or while it is on its way.
#[test]
fn cli_stale_tree_delete() {
    with_cli(async {
        for on_its_way in [false, true] {
            let mut f = Fixture::initialized();
            let gate = Gate::new(&mut f, "tree.delete");
            let host = f.start();
            let mut peer = host.client().await.0;
            let old = make(&f, &mut peer, 300, NodeKind::Dir, NodeId::ROOT, "dir", &[]).await;

            let mut delete = ask(&gate.front, &["tree", "delete"], &["--path", "/dir"]);
            delete.arg("--json");
            let (go_on, goes_on) = mpsc::channel::<()>();
            let ended: Box<dyn FnOnce() -> Option<i32>> = if on_its_way {
                let delete = Running::spawn(delete);
                gate.arrived();
                Box::new(|| delete.output(Instant::now() + WAIT).status.code())
            } else {
                let (here, linked) = mpsc::channel();
                let delete = inside(&delete, move |step| {
                    if step == "Link" {
                        here.send(()).unwrap();
                        // An error is the end of the test.
                        let _ = goes_on.recv();
                    }
                });
                linked.recv_timeout(WAIT).unwrap();
                Box::new(|| Some(delete.join().unwrap().0))
            };
            let args = ["--path", "/dir", "--name", "old"];
            commits(&f, &["tree", "rename"], &args);
            let new = created(&commits(&f, &["dir", "create"], &["--path", "/dir"]));
            let child = created(&commits(&f, &["doc", "create"], &["--path", "/dir/child"]));
            let _ = go_on.send(());
            gate.open();
            let exit = ended();
            let sent: Vec<Value> = gate
                .seen
                .messages()
                .iter()
                .map(|text| serde_json::from_str(text).unwrap())
                .filter(|call: &Value| call["method"] == "tree.delete")
                .collect();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["params"]["node"], id(node(old)));
            // At the version in which its path was looked up, which was looked up once.
            let base = &sent[0]["params"]["base"];
            assert_eq!(*base, json!([id(old)]));
            let resolves = gate.seen.methods();
            let resolves = resolves.iter().filter(|method| *method == "tree.resolve");
            assert_eq!(resolves.count(), 1);

            drop(host);
            let host = f.start();
            let mut peer = host.client().await.0;
            let nodes = listing(&mut peer, NodeId::ROOT).await;
            assert!(nodes.contains(&("dir".to_owned(), NodeKind::Dir, new)));
            assert_eq!(
                listing(&mut peer, new).await,
                [("child".to_owned(), NodeKind::Doc, child)]
            );
            // Whatever the host said of the old one, it is that one that it judged.
            let in_trash = names(&listing(&mut peer, NodeId::TRASH).await) == ["old"];
            assert_eq!(in_trash, exit == Some(0));
        }
    });
}

/// The source and the destination are looked up at one cut (A2), whatever comes between
/// the two questions.
#[test]
fn a_destination_is_what_its_path_meant_at_the_source() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gate = Gate::nth(&mut f, "tree.resolve", 2);
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = created(&commits(&f, &["doc", "create"], &["--path", "/doc"]));
        let old = created(&commits(&f, &["dir", "create"], &["--path", "/to"]));

        let args = ["--path", "/doc", "--to-path", "/to"];
        let mut command = ask(&gate.front, &["tree", "move"], &args);
        command.arg("--json");
        let moves = Running::spawn(command);
        gate.arrived();
        commits(&f, &["tree", "rename"], &["--path", "/to", "--name", "old"]);
        let new = created(&commits(&f, &["dir", "create"], &["--path", "/to"]));
        gate.open();
        let out = moves.output(Instant::now() + WAIT);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(listing(&mut peer, new).await, []);
        let moved = [("doc".to_owned(), NodeKind::Doc, doc)];
        assert_eq!(listing(&mut peer, old).await, moved);
        let methods = gate.seen.methods();
        assert_eq!(
            methods,
            ["hello", "tree.resolve", "tree.resolve", "tree.move"]
        );
    });
}

/// What the host says about the destination is the answer, not what a second question on
/// the same connection comes to.
#[test]
fn an_error_about_the_destination_is_the_hosts() {
    with_cli(async {
        for words in [["tree", "move"], ["tree", "restore"]] {
            let mut f = Fixture::initialized();
            let asked = AtomicUsize::new(0);
            let (front, seen) = behind(&mut f, move |text| {
                match method(text) == "tree.resolve" && asked.fetch_add(1, Ordering::SeqCst) == 1 {
                    true => answered(text, &Error::StoreCorrupt(FatalDetail { outcome: None })),
                    false => Fate::Pass,
                }
            });
            let _host = f.start();
            commits(&f, &["dir", "create"], &["--path", "/to"]);
            commits(&f, &["doc", "create"], &["--path", "/doc"]);
            let trash = words[1] == "restore";
            if trash {
                commits(&f, &["tree", "delete"], &["--path", "/doc"]);
            }
            let from = if trash { &["--trash"][..] } else { &[] };
            let args = [from, &["--path", "/doc", "--to-path", "/to"]].concat();
            let told = tell(&front, &words, &args);
            assert_eq!((told.exit, told.code()), (1, "StoreCorrupt"), "{told:?}");
            assert_eq!(seen.methods(), ["hello", "tree.resolve", "tree.resolve"]);
        }
    });
}

/// A document whose first word somebody else changed since the version that is given.
async fn overlapping(f: &Fixture, peer: &mut Peer) -> (NodeId, String) {
    let doc = make(f, peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
    let old = splice(f, peer, 301, node(doc), doc, (0, 0), "one two").await;
    splice(f, peer, 302, node(doc), old, (0, 3), "1").await;
    (node(doc), format!("heads:{}", id(old)))
}

#[test]
fn cli_merge_confirmation() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let (doc, base) = overlapping(&f, &mut peer).await;
        let file = splices(&f, "input", &[(0, 3, "ONE")]);
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];
        let merge = [&args[..], &["--merge"]].concat();

        // Without it the host refuses, and says where.
        let refused = tell(&f, &["doc", "edit"], &args);
        assert_eq!(
            (refused.exit, refused.code()),
            (1, "BaseConflict:RunBroken")
        );
        let hunk = &refused.own()["detail"]["hunks"][0];
        assert_eq!(hunk["splice_index"], 0, "{refused:?}");
        let records = files(&f, "rejected").len();
        assert_eq!(records, 1);

        // Nobody to ask: nothing is made, in either form.
        let mut alone = ask(&f, &["doc", "edit"], &merge);
        at_terminal(&mut alone, None);
        let said_ = refused_as(alone, "doc edit", "NeedsConfirmation");
        assert!(said_.contains("terminal"), "{said_}");
        let mut alone = ask(&f, &["doc", "edit"], &merge);
        at_terminal(&mut alone, None);
        let alone = told(alone);
        assert_eq!((alone.exit, alone.code()), (1, "NeedsConfirmation"));
        let ((exit, _, err), _) = asked(ask(&f, &["doc", "edit"], &merge), "no\n");
        assert_eq!(exit, 1);
        assert!(err.starts_with("deve doc edit: NeedsConfirmation\n"));
        assert_eq!(text(&mut peer, doc).await, "1 two");
        assert_eq!((entries(&f).len(), files(&f, "rejected").len()), (0, 1));

        // The question names the document and the version, and a yes is enough for both.
        let mut command = ask(&f, &["doc", "edit"], &merge);
        command.arg("--json");
        let ((exit, out, err), shown) = asked(command, "yes\n");
        assert_eq!((exit, &err[..]), (0, ""), "{out}");
        let head = &base["heads:".len()..];
        let fingerprint = fingerprint(1, [OpId(common::writes::node(&json!(head)).0)].iter());
        let fingerprint: String = fingerprint
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        for part in [
            &format!("the document {} (--path-encoded '/doc')", id(doc)),
            &format!("the version {fingerprint} ({base})"),
        ] {
            assert!(shown.contains(part), "{shown}");
        }
        let settled: Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
        let settled = &settled["settled"];
        assert_eq!(settled["receipt"]["state"], "committed");
        assert_eq!(settled["detail"]["overlaps"][0]["splice_index"], 0);
        let merged = text(&mut peer, doc).await;
        assert!(merged.contains('1') && merged.contains("ONE"), "{merged}");
    });
}

/// `cli_exit_codes`: one command for each class, in both forms.
#[test]
fn cli_exit_codes() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let lossy = Lossy::new(&mut f, "doc.create", true);
        lossy.back();
        let _host = f.start();
        let front = &lossy.front;
        commits(front, &["dir", "create"], &["--path", "/dir"]);
        // Each form on a path of its own, so that each is a first try.
        let class = |json: &[&str], people: &[&str], exit: i32, code: &str| {
            let words = &["doc", "create"][..];
            let told = tell(front, words, json);
            assert_eq!((told.exit, told.code()), (exit, code), "{json:?}: {told:?}");
            let last = &told.last;
            assert_eq!(last["command"], "doc create");
            if exit == 3 {
                lossy.back();
                lossy.arm();
            }
            let (again, out, err) = said(ask(front, words, people));
            assert_eq!(again, exit, "{out}{err}");
            let first = format!("deve doc create: {code}\n");
            assert_eq!(err.starts_with(&first), exit != 0, "{err}");
            (last.clone(), out)
        };
        let (a, b) = (&["--path", "/a"][..], &["--path", "/b"][..]);
        let (done, out) = class(a, b, 0, "");
        assert!(done.get("error").is_none(), "{done}");
        assert!(out.starts_with("committed: doc.create --path-encoded '/b'"));
        let (last, out) = class(a, b, 1, "NameExists");
        assert!(last["error"]["message"].is_string());
        assert!(out.starts_with("rejected as NameExists: doc.create --path-encoded '/b'"));
        let wrong = &["--path", "/a", "--nmae", "b"][..];
        let (_, out) = class(wrong, wrong, 2, "Usage");
        assert_eq!(out, "");
        lossy.arm();
        // Two parents, as a second create in the first one is the same action.
        let (c, d) = (&["--path", "/c"][..], &["--path", "/dir/d"][..]);
        let (last, out) = class(c, d, 3, "RequestUnanswered");
        assert_eq!(out, "");
        let id = &entries(front);
        let id = id
            .iter()
            .find(|id| last["request"]["request_id"] == id[65..]);
        let id = id.expect("the entry of the request");
        assert_eq!(
            common::writes::names(&last["request"]),
            request_of(front, id)
        );
        let message = last["error"]["message"].as_str().unwrap();
        assert!(message.contains(&format!("deve request resend {id}")));
    });
}

/// `cli_deadline`: before the request is in the journal, and after it.
#[test]
fn cli_deadline() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let gone = AtomicBool::new(false);
        let (front, seen) = behind(&mut f, move |text| {
            let call: Value = serde_json::from_str(text).unwrap();
            match call["method"].as_str().unwrap() {
                "tree.resolve" | "branch.alias.put" => Fate::Hold,
                "branch.alias.remove" => {
                    gone.store(true, Ordering::SeqCst);
                    Fate::Cut
                }
                "hello" if gone.load(Ordering::SeqCst) => Fate::Hold,
                _ => Fate::Pass,
            }
        });
        let _host = f.start();
        let within = |words: &[&str], args: &[&str]| {
            let started = Instant::now();
            let told = tell(&front, words, &[args, &["--deadline-ms", "3000"]].concat());
            let took = started.elapsed();
            let limit = Duration::from_secs(3);
            assert!(took >= limit && took < 2 * limit, "{took:?}");
            assert_eq!(told.code(), "DeadlineExceeded", "{told:?}");
            told
        };
        let early = within(&["doc", "create"], &["--path", "/a"]);
        assert_eq!(early.exit, 1);
        assert_eq!(seen.methods(), ["hello", "tree.resolve"]);
        assert!(entries(&front).is_empty());

        // An alias needs no lookup, so its first message is the request.
        let late = within(&["branch", "put"], &["late", "--new"]);
        assert_eq!(late.exit, 3);
        assert_eq!(seen.methods()[2..], ["hello", "branch.alias.put"]);
        assert_eq!(entries(&front).len(), 1);
        assert!(late.last["request"].is_object());

        // A host that is lost after that, and gives no answer to a new connection.
        let args = ["late", "--expected", &"0b".repeat(16)];
        let lost = within(&["branch", "remove"], &args);
        assert_eq!(lost.exit, 3);
        let methods = ["hello", "branch.alias.remove", "hello"];
        assert_eq!(seen.methods()[4..], methods);
        assert_eq!(entries(&front).len(), 2);

        // Before any host is there: an input that nobody writes.
        let pipe = f.base.path().join("pipe");
        let path = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: the path ends with a zero.
        #[allow(unsafe_code)]
        let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
        assert_eq!(made, 0);
        let nobody = Fixture::new();
        let untouched = Untouched::new(&nobody);
        let args = ["--path", "/a", "--base", "tip", "--file"];
        let args = [&args[..], &[pipe.to_str().unwrap(), "--deadline-ms", "300"]].concat();
        let told = tell(&nobody, &["doc", "edit"], &args);
        assert_eq!((told.exit, told.code()), (1, "DeadlineExceeded"));
        untouched.check();
    });
}

/// `cli_state_root`: where a write leaves files, and who may read them.
#[test]
fn cli_state_root() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let cwd = f.base.path().join("cwd");
        private(&cwd);
        let places = |f: &Fixture, args: &[&str]| {
            let mut command = ask(f, &["doc", "create"], args);
            command.current_dir(&cwd).arg("--json");
            // SAFETY: umask is async-signal-safe.
            #[allow(unsafe_code)]
            unsafe {
                command.pre_exec(|| {
                    libc::umask(0o200);
                    Ok(())
                });
            }
            command
        };
        let account = || {
            let own = (Env::product().state_dir)().unwrap();
            own.symlink_metadata().is_ok().then(|| everything(&own))
        };
        let before = account();

        // The CLI starts its host itself. One request commits and one is rejected.
        for exit in [0, 1] {
            let (code, out, err) = said(places(&f, &["--path", "/a"]));
            assert_eq!((code, &err[..]), (exit, ""), "{out}");
        }
        // The host's own directory while it runs: its socket, and its log.
        let mut there = 0;
        for (path, (mode, ..)) in everything(&f.run) {
            assert_eq!(mode & 0o077, 0, "{path:?}");
            there += 1;
        }
        assert!(there > 2, "the directory and more");
        end_host(&f).await;
        let checked = |root: &Path| {
            let mut kinds = [0, 0];
            for (path, (mode, ..)) in everything(root) {
                let directory = path.is_dir();
                let expected = if directory { 0o700 } else { 0o600 };
                assert_eq!(mode & 0o7777, expected, "{path:?}");
                kinds[usize::from(directory)] += 1;
            }
            kinds
        };
        // The record, and the state root with its two directories.
        assert_eq!(checked(&root(&f)), [1, 3]);
        assert_eq!(files(&f, "rejected").len(), 1);

        // And one that stays in the journal.
        let lossy = Lossy::new(&mut f, "doc.create", true);
        let host = f.start();
        let (code, out, _) = said(places(&lossy.front, &["--path", "/b"]));
        assert_eq!(code, 3, "{out}");
        assert_eq!(checked(&root(&lossy.front)), [1, 2]);
        drop(host);

        assert_eq!(fs::read_dir(&cwd).unwrap().count(), 0);
        assert_eq!(account(), before);
        let mut there: Vec<_> = fs::read_dir(f.base.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        there.sort();
        let expected = ["cwd", "device", "elsewhere", "run", "state", "store"];
        assert_eq!(there, expected);
    });
}

/// What the CLI finds out about its arguments without a host.
#[test]
fn a_wrong_input_contacts_nobody() {
    with_cli(async {
        let f = Fixture::initialized();
        let untouched = Untouched::new(&f);
        let bytes = input(&f, "bytes", b"\xff");
        let prose = input(&f, "prose", "no JSON");
        let object = input(&f, "object", r#"{"pos":0,"len":0,"text":"a"}"#);
        let member = input(&f, "member", r#"[{"pos":0,"len":0,"txt":"a"}]"#);
        let order = input(
            &f,
            "order",
            r#"[{"pos":4,"len":0,"text":"a"},{"pos":1,"len":0,"text":"b"}]"#,
        );
        let large = input(&f, "large", vec![b'a'; (16 << 20) + 1]);
        let whole = input(&f, "whole", "text");
        let edit = |flag, file| vec!["--path", "/a", "--base", "tip", flag, file];
        // One byte more than a message may have.
        let long = "m".repeat((16 << 10) + 1);
        let parent = "0a".repeat(32);
        let create = ["doc", "create"];
        let cases: [(&[&str], Vec<&str>, i32, &str); 16] = [
            // Both kinds are supported, but a single edit chooses one.
            (
                &["doc", "edit"],
                vec![
                    "--path",
                    "/a",
                    "--base",
                    "tip",
                    "--file",
                    &whole,
                    "--splices",
                    &object,
                ],
                2,
                "Usage",
            ),
            (
                &["doc", "edit"],
                edit("--file", "/none"),
                1,
                "InputUnreadable",
            ),
            (&["doc", "edit"], edit("--file", "/"), 1, "InputUnreadable"),
            (
                &["doc", "edit"],
                edit("--file", &bytes),
                1,
                "InputUnreadable",
            ),
            (
                &["doc", "edit"],
                edit("--splices", &prose),
                1,
                "InputUnreadable",
            ),
            (
                &["doc", "edit"],
                edit("--splices", &object),
                1,
                "InputUnreadable",
            ),
            (
                &["doc", "edit"],
                edit("--splices", &member),
                1,
                "InputUnreadable",
            ),
            (
                &["doc", "edit"],
                edit("--file", &large),
                1,
                "RequestTooLarge",
            ),
            (
                &["doc", "edit"],
                edit("--splices", &order),
                2,
                "SplicesOutOfOrder",
            ),
            (&create, vec!["--path", "/"], 2, "Usage"),
            (&create, vec!["--path", "/a//b"], 2, "InvalidPath"),
            (
                &create,
                vec!["--parent-id", &parent, "--name", ""],
                2,
                "InvalidParams",
            ),
            (&["tree", "delete"], vec!["--path", "/"], 2, "InvalidParams"),
            (
                &["anchor", "create"],
                vec!["v", "--message", &long],
                2,
                "InvalidParams",
            ),
            (
                &["branch", "put"],
                vec!["main", "--new"],
                2,
                "AliasReserved",
            ),
            (
                &["branch", "remove"],
                vec!["main", "--expected", &parent[..32]],
                2,
                "AliasReserved",
            ),
        ];
        for (words, args, exit, code) in cases {
            let told = tell(&f, words, &args);
            assert_eq!((told.exit, told.code()), (exit, code), "{words:?} {told:?}");
            assert!(told.last.get("repo").is_none(), "no host was reached");
        }
        untouched.check();
        assert!(!root(&f).exists(), "nothing was made");
    });
}

/// `-` is standard input, and a text over a message goes out in parts.
#[test]
fn an_input_comes_from_a_pipe_and_in_any_size() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let mut peer = host.client().await.0;
        let doc = make(&f, &mut peer, 300, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        // Over a message as JSON, and within the limit of a document.
        let whole: String = "0123456789abcde\n".repeat(MESSAGE_BYTES / 16 + 1);
        let args = [
            "--path",
            "/doc",
            "--base",
            "tip",
            "--splices",
            "-",
            "--json",
        ];
        let mut command = ask(&front, &["doc", "edit"], &args);
        command.stdin(Stdio::piped());
        let mut child = Running::spawn(command);
        let mut to = child.child().stdin.take().unwrap();
        let splices = json!([{"pos": 0, "len": 0, "text": whole}]);
        to.write_all(splices.to_string().as_bytes()).unwrap();
        drop(to);
        let out = child.output(Instant::now() + WAIT);
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let methods = seen.methods();
        assert!(methods.contains(&"write.finish".to_owned()), "{methods:?}");
        assert!(!methods.contains(&"doc.edit".to_owned()));
        assert!(text(&mut peer, node(doc)).await == whole);
        assert!(entries(&front).is_empty());
    });
}

/// A device that has no author here cannot write, and the code says which of the two it is.
#[test]
fn a_device_without_an_author_is_told_so() {
    with_cli(async {
        let empty = Fixture::empty();
        empty.create(Options::default());
        let _host = empty.start();
        let told = tell(&empty, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((told.exit, told.code()), (1, "NotInitialized"));
        let message = told.last["error"]["message"].as_str().unwrap();
        assert!(message.contains("deve init"), "{message}");

        let mut f = Fixture::initialized();
        f.device = f.base.path().join("another");
        deve_app::device::DeviceKey::open_or_create(&f.device).unwrap();
        let _host = f.start();
        let told = tell(&f, &["doc", "create"], &["--path", "/a"]);
        assert_eq!((told.exit, told.code()), (1, "AuthorNotBound"));
        assert!(entries(&f).is_empty());
    });
}

/// Every command opens a session of its own (D121). Beside an external editor it writes as
/// the device's person. Once the grants name the editor alone, it does not write.
#[test]
fn a_device_writes_as_its_person_beside_an_external_editor() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let mut grant = grant_op(f.repo, f.key(), 20, [f.genesis()].into());
        let Payload::Grant(named) = &mut grant.payload else {
            unreachable!()
        };
        named.authors[0].actor = ActorId([5; 32]);
        named.authors[0].kind = ActorKind::ExternalEditor;
        let grant = Call::EntrySubmit(f.entry(20, &signed(&grant)));
        let grant = committed(peer.call(&grant).await.unwrap());

        let doc = created(&commits(&f, &["doc", "create"], &["--path", "/a"]));
        let file = splices(&f, "input", &[(0, 0, "one")]);
        let args = ["--path", "/a", "--base", "tip", "--splices", &file];
        commits(&f, &["doc", "edit"], &args);
        assert_eq!(text(&mut peer, doc).await, "one");
        let history = done(ask(&f, &["history"], &["--path", "/a"]));
        let person = format!("\n  author {} intent ", id(AUTHOR));
        assert_eq!(history.matches(&person).count(), 1, "{history}");
        assert_eq!(history.matches("  author ").count(), 1, "{history}");

        let mut end = grant_op(f.repo, f.key(), 21, [grant].into());
        end.payload = Payload::Revocation(Revocation {
            grant: f.genesis(),
            reason: RevocationReason::Revoked,
        });
        let end = Call::EntrySubmit(f.entry(21, &signed(&end)));
        committed(peer.call(&end).await.unwrap());
        let create = ask(&f, &["doc", "create"], &["--path", "/b"]);
        let told = refused_as(create, "doc create", "AuthorNotBound");
        let why = "beside external editors, its grants name nobody, or several";
        assert!(told.contains(why), "{told}");
        assert!(entries(&f).is_empty());
        let nodes = listing(&mut peer, NodeId::ROOT).await;
        assert_eq!(names(&nodes), ["a"]);
    });
}

/// What people read of a write, and what they can paste from it.
#[test]
fn a_receipt_for_people() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let mut peer = host.client().await.0;
        let args = ["--path", "/it's\nhere"];
        let (exit, out, err) = said(ask(&f, &["doc", "create"], &args));
        assert_eq!((exit, &err[..]), (0, ""), "{out}");
        let nodes = listing(&mut peer, NodeId::ROOT).await;
        let lines: Vec<&str> = out.lines().collect();
        let path = "--path-encoded '/it%27s%0Ahere'";
        let first = format!("committed: doc.create {path} of ");
        assert!(lines[0].starts_with(&first), "{out}");
        assert!(lines[1].starts_with("  request "), "{out}");
        assert!(lines[2].starts_with("  intent "), "{out}");
        assert_eq!(lines[3], format!("  node {}", id(nodes[0].2)));
        let base = lines[4].strip_prefix("  next base ").unwrap();
        assert_eq!(lines.len(), 5, "{out}");

        // Both the path and the version can be used as they are.
        let (path, base) = (&path[16..path.len() - 1], base);
        let file = splices(&f, "input", &[(0, 0, "text")]);
        let args = ["--path-encoded", path, "--base", base, "--splices", &file];
        commits(&f, &["doc", "edit"], &args);

        // A path in the trash is named as one.
        commits(&f, &["tree", "delete"], &["--path-encoded", path]);
        let args = ["--trash", "--path-encoded", path, "--to-path", "/"];
        let (_, out, _) = said(ask(&f, &["tree", "restore"], &args));
        let first = format!("committed: tree.restore --trash --path-encoded '{path}' of ");
        assert!(out.starts_with(&first), "{out}");

        // A conflict names its ranges.
        let (_, base) = overlapping(&f, &mut peer).await;
        let file = splices(&f, "input", &[(0, 3, "ONE")]);
        let args = ["--path", "/doc", "--base", &base, "--splices", &file];
        let (exit, out, err) = said(ask(&f, &["doc", "edit"], &args));
        assert_eq!(exit, 1);
        assert!(
            out.starts_with("rejected as BaseConflict:RunBroken: doc.edit"),
            "{out}"
        );
        assert!(out.contains("\n  splice 0 at [0, 3): RunBroken\n"), "{out}");
        // The files that it leaves come last.
        let lines: Vec<&str> = out.lines().collect();
        let left = [("record", "rejected"), ("draft", "drafts")];
        for (line, (word, directory)) in lines[lines.len() - 2..].iter().zip(left) {
            let file = format!("  {word} {}/{directory}/", root(&f).display());
            assert!(line.starts_with(&file), "{out}");
        }
        assert_eq!(
            err.lines().next(),
            Some("deve doc edit: BaseConflict:RunBroken")
        );
    });
}

/// The part of the arguments that needs no host. Every write has its options, and nothing
/// that it does not use.
#[test]
fn the_arguments_of_a_write() {
    let f = Fixture::new();
    let id = "0a".repeat(32);
    let half = &id[..32];
    let wrong: &[&[&str]] = &[
        // An edit names its base.
        &["doc", "edit", "--path", "/a", "--file", "-"],
        &["doc", "edit", "--path", "/a", "--base", "tip"],
        &[
            "doc",
            "edit",
            "--path",
            "/a",
            "--base",
            "tip",
            "--file",
            "a",
            "--splices",
            "b",
        ],
        &["doc", "create"],
        &["doc", "create", "--parent-id", &id],
        &["doc", "create", "--name", "a"],
        &["doc", "create", "--path", "/a", "--name", "a"],
        &["doc", "create", "--path", "/a", "--base", "tip"],
        &["doc", "create", "--trash", "--path", "/a"],
        &["tree", "delete"],
        &["tree", "delete", "--path", "/a", "--id", &id],
        &["tree", "delete", "--trash"],
        &["tree", "rename", "--path", "/a"],
        &["tree", "move", "--path", "/a"],
        &[
            "tree",
            "move",
            "--path",
            "/a",
            "--to-path",
            "/b",
            "--to-id",
            &id,
        ],
        &["anchor", "create"],
        &["undo"],
        &["undo", &id],
        &["redo"],
        &["redo", half],
        &["branch", "put", "a"],
        &["branch", "put", "a", "--new", "--to", half],
        &["branch", "remove", "a"],
        &["request", "resend"],
        &["request", "resend", "--all", &format!("{id}-{half}")],
        &["request", "resend", &id],
        &["request", "abandon"],
        &["request", "abandon", "--all"],
        // A read takes no answer to a question that it never asks.
        &["view", "--path", "/a", "--new-action"],
        &["request", "list", "--new-action"],
    ];
    for args in wrong {
        let words = args.iter().take_while(|word| !word.starts_with('-'));
        let mut command = bare(&f, args);
        let places = in_places(&f, &root(&f), &[], &[]);
        command.args(places.get_args());
        command.arg("--store").arg(&f.store).arg("--json");
        let (exit, line, _) = failed_line(command);
        assert_eq!(exit, 2, "{args:?}: {line}");
        assert_eq!(line["error"]["code"], json!("Usage"), "{args:?}");
        assert!(words.count() > 0);
    }
    // The help names the way to every one of them, and needs nothing.
    let out = output(bare(&f, &["doc", "edit", "--help"]));
    let help = String::from_utf8(out.stdout).unwrap();
    for flag in ["--base", "--file", "--splices", "--merge", "--new-action"] {
        assert!(help.contains(flag), "{help}");
    }
    assert!(!root(&f).exists());
}
