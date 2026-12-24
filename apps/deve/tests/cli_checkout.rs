//! P7 part 3: `deve checkout`, its bytes and its one new file.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{
        Stream, Untouched, ask, configure, done, everything, listed, refused_as, result, root, said,
    },
    deve,
    host::{command, run},
    killed::killed,
    mode, private,
    reads::{Peer, committed, make, node, splice},
    ready,
    relay::{Fate, behind},
    writes::inside,
};
use deve_app::{
    cli,
    steps::{self, break_writes},
};
use deve_model::{
    BranchId, IntentId, NodeId, NodeKind, OpId,
    json::Encode,
    request::{Command, CommandBase},
    wire::*,
};
use deve_protocol::client::Response;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    cell::Cell,
    fs,
    os::unix::fs::{MetadataExt, symlink},
    path::Path,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

fn with_cli(test: impl Future<Output = ()>) {
    deve();
    run(test);
}

fn id(value: impl Encode) -> String {
    value.to_json().trim_matches('"').to_owned()
}

fn op_id(hex: &str) -> OpId {
    let byte = |n: usize| u8::from_str_radix(&hex[2 * n..2 * n + 2], 16).unwrap();
    OpId(std::array::from_fn(byte))
}

/// Everything that a raw client can see: the version of the whole repository.
async fn ledger(peer: &mut Peer) -> (Digest, Vec<OpId>) {
    let call = Call::ViewInclusion(ViewInclusion {
        branch: BranchId::MAIN,
        at: At::Tip,
        ops: Vec::new(),
    });
    match peer.call(&call).await.unwrap() {
        Response::Result(Reply::ViewInclusion(answer)) => {
            (answer.version.fingerprint, answer.version.heads.unwrap())
        }
        other => panic!("{other:?}"),
    }
}

const OLD: &str = "an old text\n\u{1b}[31m é\t\u{202e}";

/// A document with a text, an anchor there, and a later text.
async fn versions(f: &Fixture, peer: &mut Peer) -> (OpId, OpId) {
    let doc = make(f, peer, 2, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
    let old = splice(f, peer, 3, node(doc), doc, (0, 0), OLD).await;
    let anchor = Command::AnchorCreate {
        base: CommandBase {
            branch: BranchId::MAIN,
            base: [old].into(),
            intent: IntentId([4; 16]),
        },
        name: "old",
        message: "",
    };
    let anchor = Call::Command(command(f, 4, anchor));
    let anchor = committed(peer.call(&anchor).await.unwrap());
    splice(f, peer, 5, node(doc), old, (0, 2), "").await;
    (anchor, old)
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// `cli_checkout`.
#[test]
fn a_version_goes_to_one_new_file() {
    with_cli(async {
        let mut f = Fixture::initialized();
        let (front, seen) = behind(&mut f, |_| Fate::Pass);
        let host = f.start();
        let (mut peer, _) = host.client().await;
        let (anchor, old) = versions(&f, &mut peer).await;
        let before = ledger(&mut peer).await;
        let out = f.base.path().join("out");
        private(&out);
        let at = format!("anchor:{}", id(anchor));
        let checkout = |args: &[&str]| {
            let mut command = ask(&front, &["checkout"], &["--path", "/doc"]);
            command.args(args);
            command
        };

        let file = out.join("old.md");
        let said = done(checkout(&["--at", &at, "--output", file.to_str().unwrap()]));
        assert_eq!(said, format!("version: heads:{}\n", id(old)));
        assert_eq!(fs::read_to_string(&file).unwrap(), OLD);
        assert_eq!(file.metadata().unwrap().mode() & 0o7777, 0o600);
        // Without a file the text alone goes out, as it is.
        assert_eq!(done(checkout(&["--at", &at])), OLD);
        assert_eq!(done(checkout(&[])), OLD[2..]);

        let second = out.join("second.md");
        let given = result(checkout(&["--output", second.to_str().unwrap()]));
        let version = &given["version"];
        assert_eq!(given.as_object().unwrap().len(), 1, "{given}");
        assert_eq!(version["count"], json!(1));
        assert_eq!(fs::read_to_string(&second).unwrap(), OLD[2..]);
        // Programs read the pages of the wire where there is no file.
        let pages = listed(checkout(&["--at", &at]));
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0]["parts"][0]["doc"]["text"], json!(OLD));
        assert_eq!(pages[0]["version"]["heads"], json!([id(old)]));

        assert_eq!(names(&out), ["old.md", "second.md"]);
        assert_eq!(ledger(&mut peer).await, before);
        // Nothing but a call can change the store, and it makes only those that read.
        let reads = ["hello", "tree.resolve", "view.get", "view.checkout"];
        let methods = seen.methods();
        assert!(
            methods.iter().all(|method| reads.contains(&&**method)),
            "{methods:?}"
        );
        assert!(!root(&front).exists(), "no journal entry");
    });
}

/// `cli_checkout_existing_target` and `cli_checkout_data_dir`: nobody is asked for either.
#[test]
fn a_target_that_is_there_or_inside_the_data_is_refused() {
    let f = Fixture::initialized();
    configure(&f, &f.store, &f.repo.0);
    deve();
    let endpoint = Untouched::new(&f);
    let base = f.base.path().canonicalize().unwrap();
    let out = base.join("out");
    private(&out);
    fs::write(out.join("file"), "mine").unwrap();
    fs::create_dir(out.join("directory")).unwrap();
    symlink("nowhere", out.join("dangling")).unwrap();
    symlink("file", out.join("link")).unwrap();
    let store = f.store.canonicalize().unwrap();
    symlink(&store, out.join("store")).unwrap();
    let below = store.join("below");
    fs::create_dir(&below).unwrap();
    let before = everything(&base);

    let mut inside = vec![
        store.join("new"),
        below.join("new"),
        out.join("store/new"),
        out.join("store/below/../new"),
        root(&f).join("new"),
        root(&f).join("repos/new"),
    ];
    // Where the file system takes both cases, so does the check.
    let shouted = base.join("STORE");
    if shouted.exists() {
        inside.push(shouted.join("new"));
    }
    let refused = |target: &Path, code: &str| {
        for scope in [&["--path", "/doc"][..], &["--tree"], &["--repository"]] {
            let mut command = ask(&f, &["checkout"], scope);
            command.arg("--output").arg(target);
            let said = refused_as(command, "checkout", code);
            assert!(said.starts_with(&format!("{target:?}")), "{said}");
        }
    };
    for taken in ["file", "directory", "dangling", "link", "store"] {
        refused(&out.join(taken), "CheckoutRefused:Exists");
    }
    for target in &inside {
        refused(target, "CheckoutRefused:InsideData");
    }
    for nowhere in ["missing/new", "file/new", "new/"] {
        refused(&out.join(nowhere), "CheckoutIo");
    }
    assert_eq!(everything(&base), before, "not one of the places changed");
    for (link, to) in [("dangling", "nowhere"), ("link", "file")] {
        assert_eq!(fs::read_link(out.join(link)).unwrap(), Path::new(to));
    }
    assert_eq!(fs::read_link(out.join("store")).unwrap(), store);
    endpoint.check();
}

/// The text is written, and the place takes no file.
#[test]
fn a_place_that_takes_no_file_is_an_error_of_its_own() {
    with_cli(async {
        let f = Fixture::initialized();
        let host = f.start();
        let (mut peer, _) = host.client().await;
        versions(&f, &mut peer).await;
        let out = f.base.path().join("out");
        private(&out);
        mode(&out, 0o500);
        let mut command = ask(&f, &["checkout"], &["--path", "/doc"]);
        command.arg("--output").arg(out.join("new"));
        let said = refused_as(command, "checkout", "CheckoutIo");
        assert!(said.contains("denied"), "{said}");
        mode(&out, 0o700);
        assert!(names(&out).is_empty());
    });
}

/// `cli_checkout_tree`.
#[test]
fn an_export_is_a_line_for_each_node_and_document_however_the_host_pages() {
    with_cli(async {
        let f = Fixture::initialized();
        let mut wanted = Vec::new();
        let mut texts = Vec::new();
        {
            let host = f.start();
            let (mut peer, _) = host.client().await;
            // More documents than a message names heads.
            let mut last = make(&f, &mut peer, 2, NodeKind::Dir, NodeId::ROOT, "d\n", &[]).await;
            let dir = last;
            wanted.push((id(dir), id(NodeId::ROOT), "d\n".to_owned(), "dir"));
            for n in 3..73 {
                let name: &'static str = format!("{n} \u{202e}\"").leak();
                last = make(&f, &mut peer, n, NodeKind::Doc, node(dir), name, &[last]).await;
                wanted.push((id(last), id(dir), name.to_owned(), "doc"));
                let text: &'static str = match n {
                    3 => "",
                    n => format!("line \"{n}\"\n\u{1f600}\u{1b} end").leak(),
                };
                if !text.is_empty() {
                    splice(&f, &mut peer, n + 100, node(last), last, (0, 0), text).await;
                }
                texts.push((id(last), text));
            }
        }
        wanted.sort();
        texts.sort();
        let out = f.base.path().join("out");
        private(&out);
        let mut found: Vec<[String; 2]> = Vec::new();
        for units in [1, 7, 16 << 10] {
            let host = f.start_with(|config, _| config.reads.units.view = units);
            let export = |scope: &str| {
                let file = out.join(format!("{units}{scope}"));
                let mut command = ask(&f, &["checkout"], &[scope]);
                command.arg("--output").arg(&file);
                let said = done(command);
                let version = said.strip_prefix("version: ").unwrap().trim_end();
                let bytes = fs::read_to_string(file).unwrap();
                // Standard output gets the same bytes, also at the version as printed.
                assert_eq!(done(ask(&f, &["checkout"], &[scope])), bytes);
                assert_eq!(
                    done(ask(&f, &["checkout"], &[scope, "--at", version])),
                    bytes
                );
                bytes
            };
            found.push([export("--tree"), export("--repository")]);
            drop(host);
        }
        assert_eq!(found[0], found[1]);
        assert_eq!(found[0], found[2]);

        let lines = |bytes: &str| -> Vec<Value> {
            assert!(bytes.ends_with('\n'));
            bytes
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        };
        let [tree, repository] = &found[0];
        let (tree, repository) = (lines(tree), lines(repository));
        let nodes: Vec<_> = wanted
            .iter()
            .map(|(id, parent, name, kind)| {
                json!({"node": {"id": id, "parent": parent, "name": name, "kind": kind}})
            })
            .collect();
        let docs: Vec<_> = texts
            .iter()
            .map(|(id, text)| json!({"doc": {"doc": id, "text": text}}))
            .collect();
        assert_eq!(tree[1..], nodes);
        assert_eq!(repository[1..], [nodes, docs].concat());

        // Each text is a head of its own. The version names them all, and nothing that only this host knows.
        for (line, heads) in [(&tree[0], 1), (&repository[0], 69)] {
            let version = line["version"].as_object().unwrap();
            let members: Vec<_> = version.keys().collect();
            assert_eq!(members, ["count", "fingerprint", "heads"]);
            assert_eq!(version["count"], json!(heads), "{version:?}");
            let named: Vec<OpId> = version["heads"]
                .as_array()
                .unwrap()
                .iter()
                .map(|head| op_id(head.as_str().unwrap()))
                .collect();
            assert_eq!(named.len(), heads);
            // By S2 §5.6, made here: the count, and the heads in their order.
            assert!(named.is_sorted());
            let mut bytes = u32::try_from(heads).unwrap().to_be_bytes().to_vec();
            named
                .iter()
                .for_each(|head| bytes.extend_from_slice(&head.0));
            // In hexadecimal, as the wire writes it.
            let fingerprint = id(OpId(Sha256::digest(bytes).into()));
            assert_eq!(version["fingerprint"], json!(fingerprint));
        }
        let heads: Vec<_> = repository[0]["version"]["heads"]
            .as_array()
            .unwrap()
            .iter()
            .map(|head| head.as_str().unwrap())
            .collect();
        let _host = f.start();
        let at = format!("heads:{}", heads.join(","));
        let again = done(ask(&f, &["checkout"], &["--repository", "--at", &at]));
        assert_eq!(&again, &found[0][1], "the file is enough to read it again");
    });
}

// ---------------------------------------------------------------- kills

#[test]
fn cli_child() {
    common::killed::child();
}

/// `cli_checkout_atomic`: a kill at any step.
#[test]
fn a_killed_checkout_leaves_its_target_whole_or_absent() {
    with_cli(async {
        let f = Fixture::initialized();
        // The document comes in several pages.
        let host = f.start_with(|config, _| config.reads.units.view = 16);
        let (mut peer, _) = host.client().await;
        versions(&f, &mut peer).await;
        let line = |target: &Path| {
            let mut line = ask(&f, &["checkout"], &["--repository"]);
            line.arg("--output").arg(target);
            line
        };
        let whole_file = f.base.path().join("whole");
        done(line(&whole_file));
        let whole_file = fs::read(whole_file).unwrap();

        let mut steps = Vec::new();
        for stop in 1.. {
            assert!(stop < 100, "{steps:?}");
            let out = f.base.path().join(format!("out{stop}"));
            private(&out);
            let target = out.join("new");
            let mark = f.base.path().join(format!("mark{stop}"));
            let step = match killed(&line(&target), stop, &mark, Path::new("/dev/null")) {
                Ok(step) => step,
                Err(exit) => {
                    assert_eq!((exit, names(&out)), (0, vec!["new".to_owned()]));
                    break;
                }
            };
            let whole = ["linked", "published"].contains(&&step[..]);
            assert_eq!(target.exists(), whole, "{step}");
            if whole {
                assert_eq!(fs::read(&target).unwrap(), whole_file, "{step}");
            }
            // What is left has a name of its own.
            let left = names(&out);
            let temporary: Vec<_> = left.iter().filter(|name| *name != "new").collect();
            assert_eq!(
                temporary.len(),
                usize::from(step != "published"),
                "{step}: {left:?}"
            );
            for name in temporary {
                assert!(name.starts_with(".deve-checkout-") && name.ends_with(".tmp"));
            }
            steps.push(step);
        }
        steps.dedup();
        assert_eq!(
            steps,
            ["created", "written", "synced", "linked", "published"]
        );
    });
}

/// `cli_checkout_atomic`: the target appears meanwhile.
#[test]
fn a_target_that_appears_meanwhile_is_left_alone() {
    let f = Fixture::initialized();
    let _host = ready(&f, deve());
    let out = f.base.path().join("out");
    private(&out);
    let target = out.join("new");
    let mut line = ask(&f, &["checkout"], &["--tree", "--json"]);
    line.arg("--output").arg(&target);
    let steps_taken = Rc::new(Cell::new(0));
    let (seen, theirs) = (steps_taken.clone(), target.clone());
    steps::observe(move |step| {
        seen.set(seen.get() + 1);
        if step == "synced" {
            fs::write(&theirs, "theirs").unwrap();
        }
    });
    let (out_stream, err) = (Stream::default(), Stream::default());
    let exit = cli::run(cli::Env {
        args: line.get_args().map(Into::into).collect(),
        exe: Ok(deve().to_owned()),
        out: Box::new(out_stream.clone()),
        err: Box::new(err.clone()),
        ..cli::Env::product()
    });
    assert!(steps_taken.get() > 0);
    let said = String::from_utf8(out_stream.0.take()).unwrap();
    let last: Value = serde_json::from_str(&said).unwrap();
    assert_eq!((exit, err.0.take().len()), (1, 0));
    assert_eq!(last["error"]["code"], json!("CheckoutRefused:Exists"));
    assert_eq!(names(&out), ["new"]);
    assert_eq!(fs::read_to_string(&target).unwrap(), "theirs");
}

/// The disk takes no more in the middle of the file. Nothing is left, under no name.
#[test]
fn a_checkout_that_cannot_be_written_to_its_end_leaves_nothing() {
    with_cli(async {
        let f = Fixture::initialized();
        // More than is kept in memory on each of several pages.
        let host = f.start_with(|config, _| config.reads.units.view = 16 << 10);
        let (mut peer, _) = host.client().await;
        let doc = make(&f, &mut peer, 2, NodeKind::Doc, NodeId::ROOT, "doc", &[]).await;
        let text: &str = "a".repeat(64 << 10).leak();
        splice(&f, &mut peer, 3, node(doc), doc, (0, 0), text).await;
        let out = f.base.path().join("out");
        private(&out);
        for fails in [false, true] {
            let target = out.join("new");
            let mut line = ask(&f, &["checkout"], &["--path", "/doc", "--json"]);
            line.arg("--output").arg(&target);
            let written = Arc::new(AtomicUsize::new(0));
            let (times, place) = (written.clone(), out.clone());
            let (exit, said) = inside(&line, move |step| {
                if step == "written" && times.fetch_add(1, Ordering::SeqCst) == 1 && fails {
                    let temporary = names(&place);
                    assert_eq!(temporary.len(), 1);
                    break_writes(&place.join(&temporary[0]));
                }
            })
            .join()
            .unwrap();
            let last: Value = serde_json::from_str(said.lines().last().unwrap()).unwrap();
            if !fails {
                assert_eq!((exit, names(&out).len()), (0, 1), "{last}");
                assert_eq!(fs::read_to_string(&target).unwrap(), text);
                assert!(written.load(Ordering::SeqCst) > 3, "it takes several pages");
                fs::remove_file(target).unwrap();
                continue;
            }
            assert_eq!((exit, &last["error"]["code"]), (1, &json!("CheckoutIo")));
            assert_eq!(
                written.load(Ordering::SeqCst),
                3,
                "it ends at the first failure"
            );
            assert_eq!(names(&out), [""; 0]);
        }
    });
}

/// The disk is slow, and the time is up before the file has its name. The clock is read once
/// more at that point (O4).
#[test]
fn a_checkout_that_is_late_at_the_disk_leaves_nothing() {
    let f = Fixture::initialized();
    let _host = ready(&f, deve());
    let out = f.base.path().join("out");
    private(&out);
    let mut line = ask(&f, &["checkout"], &["--tree", "--json"]);
    line.arg("--output").arg(out.join("new"));
    line.args(["--deadline-ms", "3000"]);
    let synced = Rc::new(Cell::new(false));
    let seen = synced.clone();
    steps::observe(move |step| {
        if step == "synced" {
            seen.set(true);
            // It began before this moment, so its time is over after as much again.
            thread::sleep(Duration::from_secs(3));
        }
    });
    let out_stream = Stream::default();
    let exit = cli::run(cli::Env {
        args: line.get_args().map(Into::into).collect(),
        exe: Ok(deve().to_owned()),
        out: Box::new(out_stream.clone()),
        err: Box::new(Stream::default()),
        ..cli::Env::product()
    });
    assert!(synced.get());
    let said = String::from_utf8(out_stream.0.take()).unwrap();
    let last: Value = serde_json::from_str(&said).unwrap();
    let code = &last["error"]["code"];
    assert_eq!((exit, code), (1, &json!("DeadlineExceeded")));
    assert!(names(&out).is_empty());
}

/// A bound that runs out in the middle leaves nothing either.
#[test]
fn a_checkout_out_of_time_leaves_nothing() {
    use common::relay::relay;
    let mut f = Fixture::initialized();
    let elsewhere = f.base.path().join("elsewhere");
    private(&elsewhere);
    let run = std::mem::replace(&mut f.run, elsewhere.clone());
    let _host = ready(&f, deve());
    f.run = run;
    let seen = relay(&f, &elsewhere, |text| {
        match text.contains("\"view.checkout\"") {
            true => Fate::Hold,
            false => Fate::Pass,
        }
    });
    let out = f.base.path().join("out");
    private(&out);
    let mut command = ask(&f, &["checkout"], &["--tree", "--deadline-ms", "3000"]);
    command.arg("--output").arg(out.join("new"));
    let (exit, _, err) = said(command);
    assert_eq!(exit, 1);
    assert!(
        err.starts_with("deve checkout: DeadlineExceeded\n"),
        "{err}"
    );
    assert_eq!(seen.methods().last().unwrap(), "view.checkout");
    assert!(names(&out).is_empty());
}
