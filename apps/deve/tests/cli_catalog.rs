//! P7 part 8 and M6: compare both command tables with the product's help.
//! Every command except the explicit exclusions must support `--json`.
#![cfg(all(unix, feature = "owner"))]

#[allow(dead_code)]
mod common;

use common::{
    Fixture,
    cli::{ask, at_terminal, bare, done, in_places, root, said},
    owner::{
        LONG, PASS, Paper, converse, device, founded, holding, id, inherits, owner, payload,
        root_path, script, seal_root, with_card, with_passphrase,
    },
    writes::{action, end_host, leave_of, with_cli_within},
};
use deve_model::{BranchId, Frontier, IntentId, NodeId, request};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeSet, fs, process::Command};

const P7: &str = include_str!("../../../docs/work/2-p7.md");
const FOLDER: &str = include_str!("../../../docs/work/3-host.md");
const S2: &str = include_str!("../../../docs/work/2-s2.md");

/// The commands without `--json` (P7, the offline copies and shell scripts).
const WITHOUT: [&str; 6] = [
    "backup",
    "check",
    "completions",
    "export",
    "host",
    "recover",
];

/// The least that each command takes: `ID` and `SHORT` stand for 64 and 32 digits, `ENTRY`
/// for the name of a journal entry, and `FILE` for a file that is there.
const LEAST: [(&str, &str); 48] = [
    ("anchor create", "v1"),
    ("anchor list", ""),
    ("branch list", ""),
    ("branch put", "work --new"),
    ("branch remove", "work --expected SHORT"),
    ("branch resolve", "work"),
    ("checkout", "--tree"),
    ("dir create", "--path /a"),
    ("doc create", "--path /a"),
    ("doc edit", "--id ID --base heads: --splices FILE"),
    ("folder attach", "DIR --yes"),
    ("folder candidates", ""),
    ("folder candidates show", "SHORT"),
    ("folder detach", ""),
    ("folder forget", "SHORT --yes"),
    ("folder kept", ""),
    ("folder kept discard", "COPY"),
    ("folder kept export", "COPY NEW"),
    ("folder marks", ""),
    ("folder marks clear", "MARK"),
    ("folder marks show", "MARK"),
    ("folder move", "DIR"),
    ("folder restore", ""),
    ("folder resume", ""),
    ("folder scan", ""),
    ("folder status", ""),
    (
        "grant",
        "--root FILE --device ID --author new:person:P --caps text --label L",
    ),
    ("history", "--id ID"),
    ("identity grants", ""),
    ("init", "--root FILE"),
    ("redo", "ID"),
    ("repo status", ""),
    ("request abandon", "ENTRY"),
    ("request list", ""),
    ("request resend", "--all"),
    ("revoke device", "ID --root FILE"),
    ("revoke grant", "ID --root FILE"),
    ("root card", "--root FILE"),
    ("root drill", ""),
    ("root restore", "--root NEW --repo ID --card"),
    ("tree delete", "--id ID"),
    ("tree list", ""),
    ("tree move", "--id ID --to-id ID"),
    ("tree rename", "--id ID --name b"),
    ("tree resolve", "--path /a"),
    ("tree restore", "--id ID --to-id ID"),
    ("undo", "SHORT"),
    ("view", "--tree"),
];

/// Every command that `deve --help` leads to.
fn commands(f: &Fixture, words: &[&str], found: &mut BTreeSet<String>) {
    let help = done(bare(f, &[words, &["--help"]].concat()));
    let Some((_, below)) = help.split_once("\nCommands:\n") else {
        found.insert(words.join(" "));
        return;
    };
    // A list with optional subcommands is also a command in its own right.
    if help
        .lines()
        .any(|line| line.starts_with("Usage: ") && line.ends_with(" [COMMAND]"))
    {
        found.insert(words.join(" "));
    }
    for line in below.lines().take_while(|line| !line.is_empty()) {
        // A line that goes on begins further to the right.
        if let Some(name) = line
            .strip_prefix("  ")
            .filter(|line| !line.starts_with(' '))
        {
            let name = name.split(' ').next().unwrap();
            commands(f, &[words, &[name]].concat(), found);
        }
    }
}

/// The commands of P7's table, by their words in its first column.
fn signed() -> BTreeSet<String> {
    let table = P7.split_once("\n### The table\n").unwrap().1;
    let table = table.split_once("\n\n**Methods without").unwrap().0;
    let rows = table.lines().filter(|line| line.starts_with("| `"));
    let cells = rows.map(|row| row.split('|').nth(1).unwrap());
    let word = |word: &&str| word.bytes().all(|byte| byte.is_ascii_lowercase());
    cells
        .flat_map(|cell| cell.split('`').skip(1).step_by(2))
        .map(|name| name.split(' ').take_while(word).collect::<Vec<_>>())
        .map(|words| words.join(" "))
        .collect()
}

/// The folder table abbreviates siblings and puts optional subcommands in brackets.
fn signed_folder(table: &mut BTreeSet<String>) {
    let commands = FOLDER.split_once("\n## Commands\n").unwrap().1;
    let word = |s: &&str| s.bytes().all(|b| b.is_ascii_lowercase());
    for row in commands
        .lines()
        .filter_map(|s| s.strip_prefix("| `deve folder "))
    {
        let (names, _) = row.split_once("` | ").unwrap();
        for name in names.split("`, `") {
            let base = name
                .split_whitespace()
                .take_while(word)
                .collect::<Vec<_>>()
                .join(" ");
            table.insert(format!("folder {base}"));
            for field in name.split_whitespace() {
                if let Some(choices) = field.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                    for sub in choices.split(r"\|").filter(word) {
                        table.insert(format!("folder {base} {sub}"));
                    }
                }
            }
        }
    }
}

/// What a `--json` command says. The last line, and only that one, is an outcome, and it has
/// a stable code exactly if the command is not done.
fn lines(command: Command, words: &str) -> (i32, Vec<Value>) {
    let (exit, out, err) = said(command);
    assert_eq!(err, "", "{words}");
    spoken(exit, &out, words)
}

fn spoken(exit: i32, out: &str, words: &str) -> (i32, Vec<Value>) {
    assert!(out.ends_with('\n'), "{words}: {out}");
    let lines: Vec<Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let (last, before) = lines.split_last().unwrap();
    for line in before {
        let members: Vec<_> = line.as_object().unwrap().keys().collect();
        assert!(["page", "settled"].contains(&&members[0][..]), "{words}");
        assert_eq!(members.len(), 1, "{words}");
    }
    let class = ["done", "refused", "usage", "unsettled"][exit as usize];
    assert_eq!(last["outcome"], class, "{words}: {last}");
    assert_eq!(last["command"], words);
    match last["error"]["code"].as_str() {
        None => assert_eq!((exit, last.get("error")), (0, None), "{words}: {last}"),
        Some(code) => {
            assert_ne!(exit, 0, "{words}: {last}");
            let named = format!("`{code}`");
            assert!(S2.contains(&named) || P7.contains(&named), "{code}");
        }
    }
    (exit, lines)
}

/// `cli_json_catalog`.
#[test]
fn cli_json_catalog() {
    with_cli_within(LONG, async {
        let (f, first) = founded().await;
        let mut there = BTreeSet::new();
        commands(&f, &[], &mut there);
        // D150 adds two commands outside P7's table. One owns stdout for
        // MCP framing. The other has no store and prints a public key.
        assert!(there.remove("mcp"));
        assert!(there.remove("agent create"));
        let mut key = bare(&f, &["agent", "create", "bot", "--json", "--device-dir"]);
        key.arg(&f.device);
        let (exit, result) = lines(key, "agent create");
        assert_eq!(exit, 0);
        assert_eq!(result[0]["result"]["key"].as_str().unwrap().len(), 64);
        let mut table = signed();
        table.extend(["check", "export", "backup", "completions"].map(str::to_owned));
        signed_folder(&mut table);
        assert_eq!(
            there, table,
            "the help, P7, offline commands and the folder table"
        );

        for words in WITHOUT {
            assert!(there.remove(words), "{words}");
            let (exit, lines) = lines(bare(&f, &[words, "--json"]), words);
            let last = lines.last().unwrap();
            assert_eq!((exit, &last["error"]["code"]), (2, &"Usage".into()));
            let message = last["error"]["message"].as_str().unwrap();
            assert!(message.contains("unexpected argument '--json'"), "{last}");
        }
        let least: BTreeSet<_> = LEAST.iter().map(|(words, _)| words.to_string()).collect();
        assert_eq!(there, least, "each has a case");

        fails(&f);
        let done = succeeds(&f, first["person"].as_str().unwrap()).await;
        assert_eq!(done, there, "each was done");
    });
}

/// Each command, wrongly written and refused.
fn fails(f: &Fixture) {
    let g = Fixture::new();
    seal_root(&g);
    let file = g.base.path().join("splices");
    fs::write(&file, "[]").unwrap();
    for (words, least) in LEAST {
        let names: Vec<_> = words.split(' ').collect();
        let args = least.split(' ').filter(|arg| !arg.is_empty());
        let args: Vec<_> = args
            .map(|arg| match arg {
                "ID" => "ab".repeat(32),
                "SHORT" => "ab".repeat(16),
                "DIR" => g.base.path().display().to_string(),
                "COPY" => format!("{}:{}", "ab".repeat(32), "cd".repeat(32)),
                "MARK" => format!("{}:1:{}", "ab".repeat(32), "cd".repeat(32)),
                "ENTRY" => format!("{}-{}", "ab".repeat(32), "ab".repeat(16)),
                "FILE" if least.contains("--root") => root_path(&g).display().to_string(),
                "FILE" => file.display().to_string(),
                "NEW" => g.base.path().join("new.age").display().to_string(),
                other => other.to_owned(),
            })
            .collect();
        let args: Vec<_> = args.iter().map(|arg| &arg[..]).collect();

        let mut wrong = bare(f, &names);
        wrong.args(&args).args(["--json", "--nothing-like-this"]);
        let (exit, said) = lines(wrong, words);
        let code = &said.last().unwrap()["error"]["code"];
        assert_eq!((exit, code), (2, &"Usage".into()), "{words}");

        // Neither a configuration nor `--repo` names the repository, and the commands that
        // need neither have nobody to ask.
        let mut refused = in_places(&g, &root(&g), &names, &args);
        refused.arg("--store").arg(&g.store).arg("--json");
        at_terminal(&mut refused, None);
        let (exit, said) = lines(refused, words);
        let code = &said.last().unwrap()["error"]["code"];
        let expected = match names[0] {
            "init" | "root" => "TerminalRequired",
            _ => "RepositoryUnknown",
        };
        assert_eq!((exit, code), (1, &expected.into()), "{words}");
    }
}

/// Each command, done in one repository. Gives their words.
async fn succeeds(f: &Fixture, person: &str) -> BTreeSet<String> {
    // `founded` ran it, and did not look at its lines: this is the same request again.
    let mut init = owner(f, &["init"], &["--json"]);
    at_terminal(&mut init, None);
    with_passphrase(&mut init);
    drop(with_card(&mut init));
    assert_eq!(lines(init, "init").0, 0);

    let all = RefCell::new(BTreeSet::from(["init".to_owned()]));
    let ends = |words: &str, (exit, lines): (i32, Vec<Value>)| {
        assert_eq!(exit, 0, "{words}: {lines:?}");
        all.borrow_mut().insert(words.to_owned());
        lines
    };
    let is_done = |words: &str, args: &[&str]| {
        let names: Vec<_> = words.split(' ').collect();
        let mut command = ask(f, &names, args);
        command.arg("--json");
        ends(words, lines(command, words))
    };
    let signs = |words: &str, args: &[&str]| {
        let names: Vec<_> = words.split(' ').collect();
        let mut command = owner(f, &names, args);
        with_passphrase(&mut command);
        command.arg("--json");
        ends(words, lines(command, words))
    };
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let made = |lines: &[Value]| text(&lines[0]["settled"]["receipt"]["ops"][0]["op"]);

    let before = is_done("repo status", &[]);
    assert_eq!(before.len(), 1);
    is_done("doc create", &["--path", "/a"]);
    is_done("dir create", &["--path", "/d"]);
    let input = f.base.path().join("splices");
    fs::write(&input, r#"[{"pos": 0, "len": 0, "text": "text"}]"#).unwrap();
    let args = ["--path", "/a", "--base", "tip", "--splices"];
    let edit = is_done(
        "doc edit",
        &[&args[..], &[input.to_str().unwrap()]].concat(),
    );
    let undone = text(&edit[0]["settled"]["request"]["intent"]);
    let undo = made(&is_done("undo", &[&undone]));
    is_done("redo", &[&undo]);
    is_done("tree list", &[]);
    is_done("tree resolve", &["--path", "/a"]);
    is_done("tree rename", &["--path", "/a", "--name", "b"]);
    is_done("tree move", &["--path", "/b", "--to-path", "/d"]);
    is_done("tree delete", &["--path", "/d/b"]);
    is_done(
        "tree restore",
        &["--trash", "--path", "/b", "--to-path", "/"],
    );
    is_done("view", &["--path", "/b"]);
    is_done("checkout", &["--tree"]);
    is_done("history", &["--path", "/b"]);
    is_done("anchor create", &["v1"]);
    is_done("anchor list", &[]);
    let other = "0b".repeat(16);
    is_done("branch put", &["work", "--to", &other]);
    is_done("branch resolve", &["work"]);
    is_done("branch list", &[]);
    is_done("branch remove", &["work", "--expected", &other]);

    let author = format!("{person}:person:P");
    let (key, keys) = device(7);
    let args = ["--device", &keys, "--author", &author, "--caps", "text"];
    let args = [&args[..], &["--label", "L"]].concat();
    let grant = made(&signs("grant", &args));
    is_done("identity grants", &["--grantee", &keys]);
    signs("revoke grant", &[&grant]);
    signs("grant", &args);
    signs("revoke device", &[&keys]);

    is_done("request list", &[]);
    is_done("request resend", &["--all"]);
    // One of a key that is not the host's: nobody can ask for it any more.
    let command = request::Command::DocCreate {
        parent: NodeId::ROOT,
        base: request::CommandBase {
            branch: BranchId::MAIN,
            base: Frontier::root(),
            intent: IntentId([5; 16]),
        },
        name: "never",
    };
    let request = request::RequestV1 {
        repo: f.repo,
        form: request::RequestForm::Command(
            request::CommandV1::new(deve_model::ActorId([4; 32]), command).unwrap(),
        ),
    };
    let entry = leave_of(
        f,
        key,
        &action(f, "doc.create", None, None),
        5,
        None,
        request.encode(),
    );
    is_done("request abandon", &[&entry]);

    let mut card = owner(f, &["root", "card"], &["--json"]);
    with_passphrase(&mut card);
    let shown = with_card(&mut card);
    ends("root card", lines(card, "root card"));
    drop(shown);
    let pin = f.pin();
    let args = ["--json", "--repo", &pin, "--from-passphrase-fd", "102"];
    let mut restore = in_places(f, &root(f), &["root", "restore"], &args);
    restore.arg("--store").arg(&f.store);
    let elsewhere = f.base.path().join("elsewhere");
    common::private(&elsewhere);
    restore.arg("--root").arg(elsewhere.join("again.age"));
    restore.arg("--from").arg(root_path(f));
    inherits(&mut restore, 102, holding(PASS));
    with_passphrase(&mut restore);
    ends("root restore", lines(restore, "root restore"));
    // The card is typed at a terminal, and nowhere else.
    let drill = owner(f, &["root", "drill"], &["--json"]);
    let answers = script(Paper::of(&payload()).typed());
    let ((exit, out, _), _) = converse(drill, answers);
    ends("root drill", spoken(exit, &out, "root drill"));
    end_host(f).await;
    folder_cases(f, &before[0]["result"], is_done);
    assert_eq!(id(f.repo), pin);
    all.into_inner()
}

/// Exercise the list commands themselves as well as each subcommand. Derive
/// the selectors from real saves and replies in the same founded repository.
fn folder_cases(f: &Fixture, before: &Value, call: impl Fn(&str, &[&str]) -> Vec<Value>) {
    // The attached host has no idle exit. Own it even on an assertion failure.
    let start = || common::ready(f, common::deve());
    let host = start();
    let dir = f.base.path().join("notes");
    fs::create_dir(&dir).unwrap();
    call("folder attach", &[dir.to_str().unwrap(), "--yes"]);
    let scan = || call("folder scan", &["--full"]);
    scan();
    let status = call("folder status", &[]);
    let folder = status.last().unwrap()["result"]["id"].as_str().unwrap();
    let repo = call("repo status", &[]);
    assert_eq!(repo.len(), 2);
    assert_eq!(repo[0]["page"]["id"], folder);
    assert_eq!(&repo[1]["result"], before);

    let file = dir.join("sample.md");
    for text in ["letter ", "letter A", "letter B"] {
        fs::write(&file, text).unwrap();
        scan();
    }
    let marks = call("folder marks", &["--saved-over"]);
    let mark = &marks[0]["page"]["marks"][0]["id"];
    let key = ["doc", "number", "stamp"]
        .map(|field| mark[field].as_str().unwrap())
        .join(":");
    call("folder marks show", &[&key]);
    call("folder marks clear", &[&key]);

    let bytes = [0xff, 1];
    let old = dir.join(".deve/old/orphan");
    fs::write(&old, bytes).unwrap();
    let kept = call("folder kept", &[]);
    let hash = deve_ledger::store::folder::Fingerprint::of(&bytes).hash;
    let raw = [&hash[..], b"orphan"].concat();
    assert_eq!(
        kept[0]["page"]["copies"][0]["id"]["key"],
        common::upload::base64(&raw)
    );
    let key = format!("old:{}{}", id(hash), id(*b"orphan"));
    let output = f.base.path().join("export");
    call("folder kept export", &[&key, output.to_str().unwrap()]);
    assert_eq!(fs::read(output).unwrap(), bytes);
    call("folder kept discard", &[&key]);
    assert!(!old.exists());

    drop(host);
    fs::remove_file(dir.join(".deve/run")).unwrap();
    fs::write(&file, "save outside the notebook").unwrap();
    let host = start();
    call("folder restore", &["--yes"]);
    scan();
    assert_eq!(fs::read_to_string(&file).unwrap(), "letter B");
    let list = call("folder candidates", &[]);
    let branch = list[0]["page"]["candidates"][0]["branch"].as_str().unwrap();
    call("folder candidates show", &[branch]);

    drop(host);
    fs::remove_file(dir.join(".deve/run")).unwrap();
    let host = start();
    call("folder resume", &["--yes"]);
    scan();
    drop(host);
    let moved = f.base.path().join("moved");
    fs::rename(dir, &moved).unwrap();
    let _host = start();
    call("folder move", &[moved.to_str().unwrap()]);
    scan();
    call("folder detach", &[]);
    call("folder forget", &[folder, "--yes"]);
}
