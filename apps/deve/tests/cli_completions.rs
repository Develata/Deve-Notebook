//! Shell completions belong to the installed build. Generating them and
//! asking for a suggestion must not need a store or a running host.
#![cfg(unix)]

#[allow(dead_code)]
mod common;

use deve_app::cli;
use std::{
    fs, io,
    path::Path,
    process::{Command, Output},
};

const SHELLS: [(&str, &str); 5] = [
    ("bash", "COMP_WORDS"),
    ("zsh", "#compdef deve"),
    ("fish", "complete -c deve"),
    ("powershell", "Register-ArgumentCompleter"),
    ("elvish", "arg-completer"),
];

fn command(dir: &Path) -> Command {
    let mut cmd = Command::new(common::deve());
    cmd.arg("completions")
        .current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("DEVE_STORE", dir.join("absent"));
    cmd
}

fn run(dir: &Path, args: &[&str]) -> Output {
    command(dir).args(args).output().unwrap()
}

fn script(dir: &Path, shell: &str) -> String {
    let output = run(dir, &[shell]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn scripts_need_no_store_and_follow_the_requested_shell() {
    let dir = tempfile::tempdir().unwrap();
    for (shell, marker) in SHELLS {
        let text = script(dir.path(), shell);
        for word in [marker, "repo", "status", "device-dir", "completions"] {
            assert!(text.contains(word), "{shell} lacks {word}");
        }
        assert!(!text.contains(dir.path().to_str().unwrap()));
        if shell == "fish" {
            // The parent's flag must not leak into either child.
            let mut flags = text.lines().filter(|l| l.contains(" -l saved-over"));
            assert!(
                flags
                    .next()
                    .unwrap()
                    .contains("'__deve_at deve/folder/marks'"),
                "saved-over needs its own command path"
            );
            assert!(flags.next().is_none());
            for verb in ["show", "clear"] {
                let option = format!("'__deve_at deve/folder/marks/{verb}' -l json");
                assert!(text.contains(&option), "no independent flags for {verb}");
            }
        }
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn bash_completes_the_current_build_offline() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    fs::write(dir.join("deve.bash"), script(dir, "bash")).unwrap();
    let complete = |args: &[&str]| {
        let output = Command::new("/bin/bash")
            .args([
                "--noprofile",
                "--norc",
                "-c",
                r#"
                source ./deve.bash || exit 1
                complete -p deve >/dev/null || exit 1
                COMP_WORDS=(deve "$@")
                COMP_CWORD=$#
                _deve deve "${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[COMP_CWORD-1]}" || exit 1
                printf '%s\n' "${COMPREPLY[@]}"
            "#,
                "bash",
            ])
            .args(args)
            .env_clear()
            .env("HOME", dir)
            .env("PATH", dir)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let root = complete(&[""]);
    for name in ["host", "serve", "repo", "doc", "completions"] {
        assert!(root.iter().any(|s| s == name), "missing {name}");
    }
    for name in ["init", "root", "grant", "revoke"] {
        assert_eq!(
            root.iter().any(|s| s == name),
            cfg!(feature = "owner"),
            "{name}"
        );
    }
    assert_eq!(complete(&["repo", "sta"]), ["status"]);
    for host in ["host", "serve"] {
        assert_eq!(complete(&[host, "--dev"]), ["--device-dir"]);
    }
    assert_eq!(complete(&["doc", "edit", "--spli"]), ["--splices"]);
    assert_eq!(complete(&["completions", "zs"]), ["zsh"]);
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn bad_arguments_do_not_emit_a_script() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        &[][..],
        &["unknown"],
        &["bash", "zsh"],
        &["bash", "--store", "unused"],
    ] {
        let output = run(dir.path(), args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}

#[test]
fn a_closed_pipe_refuses_without_starting_the_host() {
    struct Closed {
        on_flush: bool,
    }
    impl io::Write for Closed {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.on_flush {
                Ok(bytes.len())
            } else {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.on_flush {
                Err(io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(())
            }
        }
    }
    for (shell, _) in SHELLS {
        for on_flush in [false, true] {
            let code = cli::run(cli::Env {
                args: vec!["completions".into(), shell.into()],
                state_dir: || panic!("no state lookup"),
                out: Box::new(Closed { on_flush }),
                ..cli::Env::product()
            });
            assert_eq!(code, 1, "{shell} on_flush={on_flush}");
        }
    }
}

#[test]
fn a_disconnected_stdout_exits_cleanly_for_every_shell() {
    let dir = tempfile::tempdir().unwrap();
    for (shell, _) in SHELLS {
        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        let result = command(dir.path())
            .arg(shell)
            .stdout(writer)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{shell} {result:?}");
        assert!(result.stderr.is_empty(), "{shell} {result:?}");
    }
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
}
