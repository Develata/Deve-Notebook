//! P7 part 1: the frame that every command of the CLI shares, with the product binary.
//! No test reads or writes the account's own state root.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use common::{
    Fixture, WAIT, acl,
    cli::{
        Stream, Untouched, ask, bare, configure, everything, failed_line, in_places, last_line,
        refused_as, root, said,
    },
    deve, mode, no_acl, private, ready,
    relay::{Fate, Seen, answered, behind, relay},
    spawned::Spawner,
    writes::copy_store,
};
use deve_app::cli;
use deve_model::{code::Code, json::Encode, wire::*};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::{
    fs, io,
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, symlink},
    },
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// `repo status` in the places of `f`.
fn status(f: &Fixture, args: &[&str]) -> Command {
    status_in(f, &root(f), args)
}

fn status_in(f: &Fixture, state_dir: &Path, args: &[&str]) -> Command {
    in_places(f, state_dir, &["repo", "status"], args)
}

fn refused(command: Command, code: &str) -> String {
    refused_as(command, "repo status", code)
}

/// The commands that contact a host, with the least that each takes.
const AT_HOST: [(&[&str], &[&str]); 10] = [
    (&["repo", "status"], &[]),
    (&["tree", "list"], &[]),
    (&["tree", "resolve"], &["--path", "/a"]),
    (&["view"], &["--tree"]),
    (&["checkout"], &["--tree"]),
    (&["history"], &["--path", "/a"]),
    (&["anchor", "list"], &[]),
    (&["branch", "list"], &[]),
    (&["branch", "resolve"], &["main"]),
    (&["identity", "grants"], &[]),
];

/// The words that only hold others.
const GROUPS: [&[&str]; 6] = [
    &[],
    &["repo"],
    &["tree"],
    &["anchor"],
    &["branch"],
    &["identity"],
];

#[test]
fn help_has_no_side_effects() {
    let f = Fixture::new();
    configure(&f, &f.store, &f.repo.0);
    let endpoint = Untouched::new(&f);
    // The copy of the binary is built before the look.
    deve();
    let before = everything(f.base.path());
    let (store, pin) = (f.store.to_str().unwrap(), f.pin());
    // Each with the places it takes, so that one it touched would be seen.
    let at_host = AT_HOST.map(|(words, _)| words);
    for words in GROUPS
        .into_iter()
        .chain(at_host)
        .chain([&["host"][..], &["recover"], &["check"]])
    {
        for help in [&["--help"][..], &["-h"], &["--help", "--what"]] {
            let mut command = bare(&f, words);
            match words {
                ["host"] => f.args(&mut command),
                words if at_host.contains(&words) => f.args(&mut command),
                ["recover" | "check"] => {
                    command.args(["--store", store, "--repo", &pin]);
                }
                _ => {}
            }
            let (exit, out, err) = said({
                command.args(help);
                command
            });
            assert_eq!((exit, &err[..]), (0, ""), "{words:?}");
            assert!(out.contains("Usage: deve"), "{words:?}: {out}");
        }
    }
    assert_eq!(everything(f.base.path()), before);
    endpoint.check();
}

/// In a directory where nothing is, with nothing but the environment to name a store.
#[test]
fn help_makes_nothing_where_nothing_is() {
    let f = Fixture::empty();
    let fresh = f.base.path().join("fresh");
    private(&fresh);
    let at_host = AT_HOST.map(|(words, _)| words);
    for words in GROUPS.into_iter().chain(at_host) {
        let mut command = bare(&f, words);
        command
            .arg("--help")
            .current_dir(&fresh)
            .env("DEVE_STORE", "store")
            .env("HOME", &fresh);
        let (exit, _, err) = said(command);
        assert_eq!((exit, &err[..]), (0, ""), "{words:?}");
        assert_eq!(fs::read_dir(&fresh).unwrap().count(), 0, "{words:?}");
    }
}

#[test]
fn a_bare_command_gives_a_hint() {
    let f = Fixture::empty();
    deve();
    let before = everything(f.base.path());
    for (args, names) in [
        (
            &[][..],
            &[
                "host", "recover", "check", "repo", "tree", "view", "checkout", "history",
                "anchor", "branch", "identity",
            ][..],
        ),
        (&["repo"], &["status"]),
        (&["tree"], &["list", "resolve"]),
        (&["anchor"], &["list"]),
        (&["branch"], &["list", "resolve"]),
        (&["identity"], &["grants"]),
    ] {
        let (exit, out, err) = said(bare(&f, args));
        assert_eq!((exit, &out[..]), (2, ""));
        assert!(err.contains("Usage: deve"), "{err}");
        // The whole word, and not the beginning of another one.
        let first = |line: &str| line.split_whitespace().next().map(str::to_owned);
        let listed: Vec<_> = err.lines().filter_map(first).collect();
        for name in names {
            assert!(listed.iter().any(|word| word == name), "{name}: {err}");
        }
    }
    assert_eq!(everything(f.base.path()), before);
}

#[test]
fn argument_errors() {
    let f = Fixture::new();
    configure(&f, &f.store, &f.repo.0);
    let endpoint = Untouched::new(&f);
    let deadline = u64::MAX.to_string() + "0";
    let (store, run, pin) = (f.store.to_str().unwrap(), f.run.to_str().unwrap(), f.pin());
    deve();
    let before = everything(f.base.path());
    let id = "ab".repeat(32);
    // (the command's words, the rest, a part of what people read)
    let cases = [
        ("", &["nothing"][..], "nothing"),
        ("", &["--store", store], "--store"),
        ("repo", &["state"], "state"),
        ("repo status", &[], "DEVE_STORE"),
        ("repo status", &["--store"], "--store"),
        ("repo status", &["--store", store, "--what"], "--what"),
        ("repo status", &["--store", store, "extra"], "extra"),
        ("repo status", &["--store", store, "--repo", "12"], "64 hex"),
        (
            "repo status",
            &["--store", store, "--store", store],
            "--store",
        ),
        (
            "repo status",
            &["--store", store, "--deadline-ms", &deadline],
            "--deadline-ms",
        ),
        ("recover", &["--store", store], "--repo"),
        (
            "host",
            &["--store", store, "--repo", &pin, "--runtime-dir", run],
            "--device-dir",
        ),
        // A path and an ID are two kinds of input, and only one of them is given.
        ("tree resolve", &[], "--path"),
        ("tree resolve", &["--id", &id], "--id"),
        ("tree list", &["--path", "/a", "--id", &id], "--id"),
        (
            "tree list",
            &["--path", "/a", "--path-encoded", "/a"],
            "--path",
        ),
        ("tree list", &["--id", &id, "--trash"], "--trash"),
        ("tree list", &["--id", "/a"], "64 hex"),
        ("tree list", &["--id", &id[1..]], "64 hex"),
        (
            "tree list",
            &["--branch", "a", "--branch-id", &id[32..]],
            "--branch",
        ),
        ("tree list", &["--branch-id", &id], "32 hex"),
        ("tree list", &["--at", "newest"], "expected tip"),
        ("tree list", &["--at", "heads:1"], "expected tip"),
        ("tree list", &["--at", "ref:"], "expected tip"),
        ("view", &[], "--tree"),
        ("view", &["--tree", "--repository"], "--repository"),
        ("view", &["--tree", "--path", "/a"], "--tree"),
        ("view", &["--tree", "--output", "a"], "--output"),
        ("checkout", &[], "--repository"),
        ("checkout", &["--tree", "--output"], "--output"),
        ("history", &[], "--id"),
        ("history", &["--id", &id, "--author", "Alice"], "64 hex"),
        ("history", &["--id", &id, "--intent", &id], "32 hex"),
        ("branch resolve", &[], "NAME"),
        ("identity grants", &["--branch", "main"], "--branch"),
        ("identity grants", &["--grantee", "1"], "64 hex"),
    ];
    for (words, args, part) in cases {
        // Each gets its places too, so a host that it contacted would be this one.
        let names: Vec<_> = words.split_whitespace().collect();
        let command = || {
            let asks = AT_HOST.iter().any(|(known, _)| *known == names);
            let mut command = match asks {
                true if words != "repo status" => ask(&f, &names, &[]),
                true => return status(&f, args),
                false => bare(&f, &names),
            };
            command.args(args);
            command
        };
        let (exit, out, err) = said(command());
        assert_eq!((exit, &out[..]), (2, ""), "{args:?}");
        let first = format!("{}: Usage", format!("deve {words}").trim_end());
        let text = err.strip_prefix(&format!("{first}\n")).unwrap();
        assert!(text.contains(part), "{part}: {err}");

        // Wherever it stands: at the end, and before what is wrong.
        let mut at_the_end = command();
        at_the_end.arg("--json");
        let mut before = bare(&f, &names);
        before
            .arg("--json")
            .args(command().get_args().skip(names.len()));
        let last = json!({"outcome": "usage", "command": words, "error": {"code": "Usage"}});
        for (first, json) in [(false, at_the_end), (true, before)] {
            let (exit, line, message) = failed_line(json);
            assert_eq!((exit, &line), (2, &last), "{args:?}");
            // `clap` names the arguments that are there, and `--json` is one of them. Where no
            // command takes it, it may be the first thing that is wrong.
            let unknown = first && message.contains("unexpected argument '--json'");
            assert!(message.contains(part) || unknown, "{part}: {message}");
        }
    }
    assert_eq!(everything(f.base.path()), before, "nothing is created");
    endpoint.check();
}

/// Each command reaches the host in the one way that `repo status` does.
#[test]
fn every_command_meets_its_host_in_the_same_way() {
    let f = Fixture::initialized();
    for (words, args) in AT_HOST {
        let mut command = bare(&f, words);
        command.args(args);
        let (exit, _, err) = said(command);
        assert_eq!(exit, 2, "{words:?}");
        assert!(err.contains("DEVE_STORE"), "{err}");
    }
    let _host = ready(&f, deve());
    for (words, args) in AT_HOST {
        // `/a` is not there, and that is the host's own answer.
        let missing = args.contains(&"/a");
        let mut json = ask(&f, words, args);
        json.arg("--json");
        let (exit, out, err) = said(json);
        let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!((exit, &err[..]), (i32::from(missing), ""), "{words:?}");
        assert_eq!(last["command"], json!(words.join(" ")));
        assert_eq!(last["repo"], json!(f.pin()));
        match missing {
            true => assert_eq!(last["error"]["code"], json!("PathNotFound")),
            false => assert_eq!(last["outcome"], json!("done")),
        }
    }
}

#[test]
fn an_insecure_state_root() {
    let f = Fixture::new();
    let configuration = configure(&f, &f.store, &f.repo.0);
    let endpoint = Untouched::new(&f);
    let store = ["--store", f.store.to_str().unwrap()];
    let insecure = |directory: &Path| {
        let said = refused(status(&f, &store), "StateInsecure");
        assert!(said.starts_with(&format!("{directory:?} ")), "{said}");
    };
    // The key's directory too, where it is the root's own.
    let own = root(&f).join("device");
    fs::rename(&f.device, &own).unwrap();
    let insecure = |directory: &Path| {
        if *directory != own {
            return insecure(directory);
        }
        let mut command = bare(&f, &["repo", "status", "--runtime-dir"]);
        command.arg(&f.run).args(store);
        command.arg("--state-dir").arg(root(&f));
        let said = refused(command, "StateInsecure");
        assert!(said.starts_with(&format!("{own:?} ")), "{said}");
    };
    let aside = f.base.path().join("aside");
    for directory in [&root(&f), &root(&f).join("repos"), &configuration, &own] {
        // In some of them nothing can be found, and the last ones cannot even be opened.
        for open in [
            0o701, 0o710, 0o770, 0o755, 0o444, 0o600, 0o111, 0o044, 0o300, 0o000,
        ] {
            // This one lets nobody else in, and only its own names are out of reach. A read
            // looks for none in the key's directory.
            if open == 0o600 && *directory == own {
                continue;
            }
            mode(directory, open);
            insecure(directory);
        }
        mode(directory, 0o700);

        // A link is another place than the one that was checked, wherever it leads.
        fs::rename(directory, &aside).unwrap();
        symlink(&aside, directory).unwrap();
        insecure(directory);
        fs::remove_file(directory).unwrap();
        fs::write(directory, []).unwrap();
        insecure(directory);
        fs::remove_file(directory).unwrap();
        fs::rename(&aside, directory).unwrap();

        #[cfg(target_os = "macos")]
        acl(directory, "allow list");
        #[cfg(target_os = "linux")]
        acl(directory, "g:0:r-x,m::---");
        // The mode shows nothing of it.
        assert_eq!(directory.metadata().unwrap().mode() & 0o777, 0o700);
        insecure(directory);
        no_acl(directory);
    }
    // Nor does a slash at the end follow a link.
    fs::rename(root(&f), &aside).unwrap();
    symlink(&aside, root(&f)).unwrap();
    let said = refused(status_in(&f, Path::new("state/"), &store), "StateInsecure");
    assert!(said.starts_with(&format!("{:?} ", root(&f))), "{said}");
    endpoint.check();
}

#[test]
fn the_repository_of_a_store() {
    let f = Fixture::new();
    let host = ready(&f, deve());
    let store = f.store.to_str().unwrap();
    let pin = f.pin();
    let other = "ab".repeat(32);

    // Without a configuration the user names the repository, or nobody does.
    let said = refused(status(&f, &["--store", store]), "RepositoryUnknown");
    for way in ["`deve init`", "`deve init --adopt`", "--repo"] {
        assert!(said.contains(way), "{said}");
    }
    let done = |command| {
        let (exit, line) = last_line(command);
        assert_eq!((exit, &line["repo"]), (0, &json!(pin)), "{line}");
    };
    done(status(&f, &["--json", "--store", store, "--repo", &pin]));
    assert!(!root(&f).exists(), "a read creates nothing");

    let configuration = configure(&f, &f.store, &f.repo.0);
    // Its name, made here from the bytes of the real path.
    let real = f.store.canonicalize().unwrap();
    let digest = Sha256::digest(real.as_os_str().as_bytes());
    let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(configuration, root(&f).join("repos").join(name));
    let before = everything(&root(&f));
    symlink(f.base.path(), f.base.path().join("link")).unwrap();
    for spelling in [store, "store", "./link/store/"] {
        done(status(&f, &["--json", "--store", spelling]));
    }
    for spelling in ["state", "state/", "./state/.", "store/../state"] {
        done(status_in(
            &f,
            Path::new(spelling),
            &["--json", "--store", store],
        ));
    }
    let mut from_the_environment = status(&f, &["--json"]);
    from_the_environment.env("DEVE_STORE", store);
    done(from_the_environment);
    let mut the_flag_wins = status(&f, &["--json", "--store", store]);
    the_flag_wins.env("DEVE_STORE", "/nowhere");
    done(the_flag_wins);
    done(status(&f, &["--json", "--store", store, "--repo", &pin]));
    refused(
        status(&f, &["--store", store, "--repo", &other]),
        "PinMismatch",
    );
    assert_eq!(everything(&root(&f)), before);

    // Another place is another instance, and a store that is not there is none: its host
    // still runs, and is not asked.
    let (moved, socket) = (f.base.path().join("moved"), f.socket());
    fs::rename(&f.store, &moved).unwrap();
    refused(
        status(&f, &["--store", moved.to_str().unwrap()]),
        "RepositoryUnknown",
    );
    for more in [&[][..], &["--repo", &pin]] {
        let args = [&["--store", store], more].concat();
        let said = refused(status(&f, &args), "StoreMissing");
        assert_eq!(said, format!("nothing is at {:?}\n", f.store));
    }
    assert!(socket.exists() && !f.store.exists());
    // Nor is another kind of thing a store, whatever that host still says.
    fs::write(&f.store, "no store").unwrap();
    for more in [&[][..], &["--repo", &pin]] {
        let args = [&["--store", store], more].concat();
        let said = refused(status(&f, &args), "StoreIo");
        assert!(said.contains("not a directory"), "{said}");
    }
    fs::remove_file(&f.store).unwrap();
    // What the configuration says of it comes first.
    let args = ["--store", store, "--repo", &other];
    refused(status(&f, &args), "PinMismatch");
    symlink("nowhere", f.base.path().join("dangling")).unwrap();
    for missing in ["dangling", "absent/store"] {
        refused(
            status(&f, &["--store", missing, "--repo", &pin]),
            "StoreMissing",
        );
    }

    fs::rename(&moved, &f.store).unwrap();
    done(status(&f, &["--json", "--store", store]));
    drop(host);
    for damaged in [&f.repo.0[..31], b""] {
        let configuration = configure(&f, &f.store, damaged);
        let said = refused(status(&f, &["--store", store]), "RepoConfigCorrupt");
        assert!(said.contains(configuration.to_str().unwrap()), "{said}");
    }
    // One that its user cannot read, or others can, is judged by its mode.
    let file = configure(&f, &f.store, &f.repo.0).join("repo.pin");
    for bits in [0o000, 0o200, 0o400, 0o640] {
        mode(&file, bits);
        let said = refused(status(&f, &["--store", store]), "StateInsecure");
        assert!(said.contains(file.to_str().unwrap()), "{bits:o}: {said}");
    }
}

/// Run a command in this process, with what the test puts in its place.
fn run_here(command: &Command, env: impl FnOnce(cli::Env) -> cli::Env) -> (u8, String, String) {
    let (out, err) = (Stream::default(), Stream::default());
    let exit = cli::run(env(cli::Env {
        args: command.get_args().map(Into::into).collect(),
        exe: Ok(deve().to_owned()),
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        ..cli::Env::product()
    }));
    let text = |stream: Stream| String::from_utf8(stream.0.take()).unwrap();
    (exit, text(out), text(err))
}

/// A link that changes after the lookup leads neither the new host nor the advice to
/// another store.
#[test]
fn a_command_stays_with_the_store_that_it_looked_up() {
    let f = Fixture::new();
    let link = f.base.path().join("link");
    let other = f.base.path().join("other");
    copy_store(&f.store, &other);
    // The host's program, which finds the link changed.
    let program = f.base.path().join("program");
    let script = format!(
        "#!/bin/sh\nln -sfn '{}' '{}'\nexec '{}' \"$@\"\n",
        other.display(),
        link.display(),
        deve().display()
    );
    fs::write(&program, script).unwrap();
    mode(&program, 0o700);
    let pin = f.pin();
    let args = ["--store", link.to_str().unwrap(), "--repo", &pin];
    let real = f.store.canonicalize().unwrap();
    let ask = || {
        let _ = fs::remove_file(&link);
        symlink(&f.store, &link).unwrap();
        run_here(&status(&f, &args), |env| cli::Env {
            exe: Ok(program.clone()),
            ..env
        })
    };
    let (exit, out, err) = ask();
    assert_eq!((exit, &err[..]), (0, ""), "{out}");
    let instance = format!("instance: {}\n", real.display());
    assert!(out.contains(&instance), "{out}");
    assert_eq!(fs::read_link(&link).unwrap(), other);
    end(&f);

    fs::write(f.store.join("ledger.redb"), b"no database").unwrap();
    let (exit, _, err) = ask();
    assert_eq!(exit, 1);
    let advice = format!("deve recover --store '{}' ", real.display());
    assert!(err.contains(&advice), "{err}");
    end(&f);
}

/// The account is looked up only for a root that nobody named, since the system may take
/// its time for that.
#[test]
fn a_named_root_needs_no_account() {
    let f = Fixture::new();
    let _host = ready(&f, deve());
    let args = ["--store", f.store.to_str().unwrap(), "--repo", &f.pin()];
    let (exit, out, err) = run_here(&status(&f, &args), |env| cli::Env {
        state_dir: || panic!("nobody asked for it"),
        ..env
    });
    assert_eq!((exit, &err[..]), (0, ""), "{out}");
}

/// End the host that a command in this process started, which is so its child.
fn end(f: &Fixture) {
    common::async_test(async {
        let stream = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
        let pid = stream.peer_cred().unwrap().pid().unwrap();
        drop(stream);
        common::host::signal(pid, libc::SIGTERM);
        common::until(Instant::now() + WAIT, || {
            let mut status = 0;
            // SAFETY: status is writable, and only a child of this process answers.
            #[allow(unsafe_code)]
            let reaped = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            reaped == pid
        });
    });
}

/// Without `--device-dir` the key is the state root's, and the host is started with it.
#[test]
fn the_device_key_of_the_state_root() {
    let mut f = Fixture::new();
    configure(&f, &f.store, &f.repo.0);
    fs::rename(&f.device, root(&f).join("device")).unwrap();
    f.device = root(&f).join("device");
    let spawner = Spawner::new(f.base.path());
    let mut command = Command::new(&spawner.exe);
    command
        .args(["repo", "status", "--json", "--store"])
        .arg(&f.store)
        .arg("--state-dir")
        .arg(root(&f))
        .arg("--runtime-dir")
        .arg(&f.run);
    let (exit, line) = last_line(command);
    assert_eq!((exit, &line["outcome"]), (0, &json!("done")), "{line}");
    common::async_test(async {
        let (mut client, _) = common::status(&f).await;
        drop(client.call(&Call::RepoStatus(Empty {})).await.unwrap());
        let stream = tokio::net::UnixStream::connect(f.socket()).await.unwrap();
        let pid = stream.peer_cred().unwrap().pid().unwrap();
        common::host::signal(pid, libc::SIGTERM);
    });
    common::until(Instant::now() + WAIT, || !f.socket().exists());
}

#[test]
fn the_last_line() {
    let f = Fixture::new();
    let host = ready(&f, deve());
    let store = f.store.to_str().unwrap();
    let instance = f.instance().to_json();
    let instance: Value = serde_json::from_str(&instance).unwrap();
    let pin = f.pin();

    let (exit, line) = last_line(status(&f, &["--store", store, "--repo", &pin, "--json"]));
    assert_eq!(exit, 0);
    let result = json!({
        "repo": pin,
        "instance": instance,
        "state": "uninitialized",
        "readable_versions": [1],
    });
    let done = json!({
        "outcome": "done",
        "command": "repo status",
        "repo": pin,
        "instance": instance,
        "result": result,
        "notices": {"orphaned": 0},
    });
    assert_eq!(line, done);
    let (exit, out, err) = said(status(&f, &["--store", store, "--repo", &pin]));
    assert_eq!((exit, &err[..]), (0, ""));
    let real = f.store.canonicalize().unwrap();
    let expected = format!(
        "repo: {pin}\ninstance: {}\nstate: uninitialized\nreadable_versions: [1]\nfolder: none\n",
        real.display()
    );
    assert_eq!(out, expected);
    drop(host);

    let (exit, line, message) = failed_line(status(&f, &["--store", store, "--json"]));
    let expected = json!({
        "outcome": "refused",
        "command": "repo status",
        "error": {"code": "RepositoryUnknown"},
    });
    assert_eq!((exit, line), (1, expected));
    let text = refused(status(&f, &["--store", store]), "RepositoryUnknown");
    assert_eq!(text, message + "\n");

    // The detail is the wire's, and D98's advice is the hint.
    fs::remove_file(f.socket()).unwrap();
    fs::write(f.store.join("ledger.redb"), b"no database").unwrap();
    let (exit, line, message) =
        failed_line(status(&f, &["--store", store, "--repo", &pin, "--json"]));
    let command = format!(
        "copy the store directory, then run `deve recover --store '{}' --repo {pin}`",
        real.display()
    );
    assert_eq!(message.lines().next(), Some(&command[..]));
    let expected = json!({
        "outcome": "refused",
        "command": "repo status",
        "error": {"code": "StoreCorrupt", "detail": {}},
        "notices": {"orphaned": 0, "hint": command},
    });
    assert_eq!((exit, line), (1, expected));
    common::async_test(common::writes::end_host(&f));
}

/// The answer to a client of another version.
fn incompatible(hello: &str) -> Fate {
    let call: Value = serde_json::from_str(hello).unwrap();
    let error = Error::IncompatibleClient(IncompatibleDetail {
        reason: IncompatibleReason::Version(SupportedVersions { supported: vec![2] }),
    });
    let answer = format!(
        r#"{{"jsonrpc":"2.0","id":{},"error":{}}}"#,
        call["id"],
        error.to_json()
    );
    Fate::Say(answer)
}

#[test]
fn a_host_of_another_version() {
    let mut f = Fixture::new();
    let elsewhere = f.base.path().join("elsewhere");
    private(&elsewhere);
    let run = std::mem::replace(&mut f.run, elsewhere.clone());
    let _host = ready(&f, deve());
    f.run = run;
    let seen = relay(&f, &elsewhere, incompatible);
    let args = ["--store", f.store.to_str().unwrap(), "--repo", &f.pin()];
    let said = refused(status(&f, &args), "IncompatibleClient");
    assert!(said.contains("another version"), "{said}");
    assert_eq!(seen.methods(), ["hello"], "no request is sent");
    // Programs get the host's own detail.
    let mut json = status(&f, &args);
    json.arg("--json");
    let (exit, line, _) = failed_line(json);
    let expected = json!({
        "outcome": "refused",
        "command": "repo status",
        "error": {
            "code": "IncompatibleClient",
            "detail": {"reason": {"version": {"supported": [2]}}},
        },
        "notices": {"orphaned": 0},
    });
    assert_eq!((exit, line), (1, expected));
}

/// A host that is about to end says so to a new client. The CLI asks the next one.
#[test]
fn a_host_that_is_stopping_is_not_the_last_word() {
    let mut f = Fixture::new();
    let first = std::sync::Mutex::new(true);
    let (front, seen) = behind(&mut f, move |text| {
        match std::mem::replace(&mut *first.lock().unwrap(), false) {
            true => answered(
                text,
                &Error::StoreStopped(StopCause {
                    cause: ErrorCode::StoreIo,
                }),
            ),
            false => Fate::Pass,
        }
    });
    let _host = ready(&f, deve());
    let args = ["--store", front.store.to_str().unwrap(), "--repo", &f.pin()];
    let (exit, out, err) = said(status(&front, &args));
    assert_eq!((exit, &err[..]), (0, ""), "{out}");
    assert_eq!(asked_after(&seen, 2), ["repo.status", "folder.status"]);
}

/// What was asked after at least this many times `hello`. There can be one more: the CLI
/// starts a host beside one that is about to end. If the new one gives up while a `hello` is
/// on its way, the CLI asks anew (`launch/decision.rs`).
fn asked_after(seen: &Seen, hellos: usize) -> Vec<String> {
    let mut methods = seen.methods();
    let first = methods.iter().position(|method| method != "hello");
    let first = first.unwrap_or(methods.len());
    assert!(first >= hellos, "{methods:?}");
    methods.split_off(first)
}

/// One that ends because its store is damaged says so, in an answer or in its Close. It may
/// say it more than once before the next one is there. If none comes, the damage is what the
/// user has to know, and not that the time is up.
#[test]
fn a_host_that_stops_for_damage_is_believed() {
    for (comes, closes) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut f = Fixture::new();
        let left = std::sync::Mutex::new(2);
        let (front, seen) = behind(&mut f, move |text| {
            let mut left = left.lock().unwrap();
            if comes && *left == 0 {
                return Fate::Pass;
            }
            *left -= i32::from(comes);
            let cause = ErrorCode::StoreCorrupt;
            match closes {
                true => Fate::Close(1011, "StoreCorrupt"),
                false => answered(text, &Error::StoreStopped(StopCause { cause })),
            }
        });
        let _host = ready(&f, deve());
        let args = ["--store", front.store.to_str().unwrap(), "--repo", &f.pin()];
        if comes {
            let (exit, out, err) = said(status(&front, &args));
            assert_eq!((exit, &err[..]), (0, ""), "{out}");
            assert_eq!(asked_after(&seen, 3), ["repo.status", "folder.status"]);
            continue;
        }
        let args = [&args[..], &["--deadline-ms", "2000"]].concat();
        let said = refused(status(&front, &args), "StoreCorrupt");
        assert!(said.contains("restore a backup"), "{said}");
        assert!(said.contains("deve recover --store"), "{said}");
        assert!(seen.methods().iter().all(|method| method == "hello"));
    }
}

/// Damage is one thing however a host says it, also to a command that only reads. That one is
/// not asked again, since it left nothing behind.
#[test]
fn damage_is_the_reason_of_a_read() {
    type Says = fn(&str) -> Fate;
    let answers: Says = |text| answered(text, &Error::StoreCorrupt(FatalDetail { outcome: None }));
    let stops: Says = |text| {
        let cause = ErrorCode::StoreCorrupt;
        answered(text, &Error::StoreStopped(StopCause { cause }))
    };
    let closes: Says = |_| Fate::Close(1011, "StoreCorrupt");
    let lost: Says = |_| Fate::Cut;
    let fails: Says = |_| Fate::Close(1011, "StoreIo");
    // What the first hello gets, if not the host's own answer, and what the question gets.
    let cases: [(Option<Says>, Says, &str); 8] = [
        (None, answers, "StoreCorrupt"),
        (None, stops, "StoreCorrupt"),
        (None, closes, "StoreCorrupt"),
        (Some(stops), answers, "StoreCorrupt"),
        // The first host said why, and the next one is lost before it can.
        (Some(stops), lost, "StoreCorrupt"),
        (Some(closes), fails, "StoreCorrupt"),
        (None, lost, "HostIo"),
        (None, fails, "HostIo"),
    ];
    for (n, (hello, asked, code)) in cases.into_iter().enumerate() {
        let mut f = Fixture::new();
        let hello = std::sync::Mutex::new(hello);
        let (front, seen) = behind(&mut f, move |text| match text.contains("repo.status") {
            true => asked(text),
            false => match hello.lock().unwrap().take() {
                Some(says) => says(text),
                None => Fate::Pass,
            },
        });
        let _host = ready(&f, deve());
        let args = ["--store", front.store.to_str().unwrap(), "--repo", &f.pin()];
        let said = refused(status(&front, &args), code);
        let advice = ["restore a backup", "deve recover --store"];
        for part in advice {
            assert_eq!(said.contains(part), code == "StoreCorrupt", "{n}: {said}");
        }
        assert_eq!(asked_after(&seen, 1), ["repo.status"], "{n}");
    }
}

#[test]
fn a_host_that_cannot_be_used() {
    let mut f = Fixture::new();
    let elsewhere = f.base.path().join("elsewhere");
    private(&elsewhere);
    let run = std::mem::replace(&mut f.run, elsewhere.clone());
    let host = ready(&f, deve());
    f.run = run;
    let (store, pin) = (f.store.to_str().unwrap(), f.pin());
    let args = ["--store", store, "--repo", &pin];

    let seen = relay(&f, &elsewhere, |_| Fate::Pass);

    // Another user: this process expects a user that nobody here is.
    let (out, err) = (Stream::default(), Stream::default());
    let command = status(&f, &args);
    let exit = cli::run(cli::Env {
        args: command.get_args().map(Into::into).collect(),
        uid: f.store.metadata().unwrap().uid() ^ 1,
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        ..cli::Env::product()
    });
    let err = String::from_utf8(err.0.take()).unwrap();
    assert_eq!((exit, out.0.take().len()), (1, 0));
    assert!(err.starts_with("deve repo status: PeerMismatch\n"), "{err}");
    assert!(seen.methods().is_empty(), "not even a hello is sent");

    // The name of `f` leads to the host of another store, or of another repository.
    let others = [Fixture::new(), Fixture::of_another_repository()];
    assert!(others[0].repo == f.repo && others[1].repo != f.repo);
    for other in others {
        fs::remove_file(f.socket()).unwrap();
        let _second = ready(&other, deve());
        symlink(
            other.socket(),
            other.run.join(f.socket().file_name().unwrap()),
        )
        .unwrap();
        let seen = relay(&f, &other.run, |_| Fate::Pass);
        refused(status(&f, &args), "StoreLocked");
        assert_eq!(seen.methods(), ["hello"], "it is that host which answered");
    }
    fs::remove_file(f.socket()).unwrap();

    // A socket that cannot be opened.
    symlink(f.socket(), f.socket()).unwrap();
    let said = refused(status(&f, &args), "HostIo");
    let reason = io::Error::from_raw_os_error(libc::ELOOP).to_string();
    assert!(said.contains(&reason), "{said}");
    assert!(seen.methods().is_empty());
    drop(host);
}

#[test]
fn the_deadline() {
    let mut f = Fixture::new();
    let elsewhere = f.base.path().join("elsewhere");
    private(&elsewhere);
    let run = std::mem::replace(&mut f.run, elsewhere.clone());
    let _host = ready(&f, deve());
    f.run = run;
    let (store, pin) = (f.store.to_str().unwrap(), f.pin());
    let bound = |ms| ["--store", store, "--repo", &pin, "--deadline-ms", ms];
    // A second and a half more than the bound is for a busy machine. A clock that starts
    // again, in any phase below, takes longer.
    let within = |started: Instant, ms| {
        let (took, limit) = (started.elapsed(), Duration::from_millis(ms));
        let late = limit + Duration::from_millis(1500);
        assert!((limit..late).contains(&took), "{took:?}");
    };

    // The host is there, takes two seconds for its hello, and does not answer the request.
    let seen = relay(&f, &elsewhere, |text| {
        if text.contains("repo.status") {
            return Fate::Hold;
        }
        std::thread::sleep(Duration::from_secs(2));
        Fate::Pass
    });
    let started = Instant::now();
    refused(status(&f, &bound("3000")), "DeadlineExceeded");
    within(started, 3000);
    assert_eq!(seen.methods(), ["hello", "repo.status"]);
    let mut json = status(&f, &bound("3000"));
    json.arg("--json");
    let (exit, line, _) = failed_line(json);
    assert_eq!(
        (exit, &line["error"]),
        (1, &json!({"code": "DeadlineExceeded"}))
    );
    assert_eq!(line["repo"], json!(pin), "a host was reached");

    // Nobody answers the hello: the host has not started.
    fs::remove_file(f.socket()).unwrap();
    let seen = relay(&f, &elsewhere, |_| Fate::Hold);
    let started = Instant::now();
    refused(status(&f, &bound("2000")), "HostStartTimeout");
    within(started, 2000);
    assert_eq!(seen.methods()[0], "hello");
    assert!(!seen.methods().contains(&"repo.status".to_owned()));

    // The time is over before anybody could be asked. That is not a host's fault.
    let asked = seen.methods().len();
    refused(status(&f, &bound("0")), "DeadlineExceeded");
    assert_eq!(seen.methods().len(), asked);
}

/// The store is rebuilt, and nobody reads that. The exit alone would say the contrary.
#[test]
fn a_recovery_whose_report_is_lost_says_that_it_is_done() {
    let f = Fixture::new();
    let (_, gone) = std::os::unix::net::UnixStream::pair().unwrap();
    let mut command = bare(&f, &["recover", "--repo", &f.pin(), "--store"]);
    command
        .arg(&f.store)
        .stdin(Stdio::null())
        .stdout(std::os::fd::OwnedFd::from(gone));
    let out = command.output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.code(), Some(1), "{err}");
    let last = err.lines().last().unwrap();
    assert!(
        last.starts_with("deve recover: the store was rebuilt, "),
        "{err}"
    );
}

/// Every code of a start is a code of the CLI, by the wire's name.
#[test]
fn a_refused_start_has_the_hosts_code() {
    let f = Fixture::empty();
    let (store, pin) = (f.store.to_str().unwrap(), f.pin());
    let args = ["--store", store, "--repo", &pin, "--json"];
    let (exit, line, _) = failed_line(status(&f, &args));
    let error = json!({"code": Code::StoreMissing.name(), "detail": {}});
    assert_eq!((exit, &line["error"]), (1, &error));
    assert!(line.get("repo").is_none(), "no host was reached: {line}");
    assert_eq!(fs::read_dir(&f.store).unwrap().count(), 0, "a wrong place");

    common::async_test(common::writes::end_host(&f));
    // The reason stands in the wire's detail, and for people beside the code.
    mode(&f.run, 0o755);
    let (exit, line, message) = failed_line(status(&f, &args));
    let detail = StartDetail {
        path: Some(Bytes(f.run.as_os_str().as_bytes().to_vec())),
        reason: Some(EndpointReason::Mode),
        errno: None,
        found: None,
    };
    let detail: Value = serde_json::from_str(&detail.to_json()).unwrap();
    let error = json!({"code": "EndpointRefused", "detail": detail});
    assert_eq!((exit, &line["error"]), (1, &error));
    let said = refused(status(&f, &args[..4]), "EndpointRefused:Mode");
    assert!(said.contains("--runtime-dir"), "{said}");
    assert_eq!(said, message + "\n");
}
