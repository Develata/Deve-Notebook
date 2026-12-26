//! A named signing key is local to this device. Only the public key leaves the CLI.
#![cfg(unix)]

use deve_app::device::{DeviceKey, KeyStore};
use deve_model::json::Encode;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::Path,
    process::{Command, Output, Stdio},
};

fn create(option: &str, root: &Path, name: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_deve"))
        .args(["agent", "create", option])
        .arg(root)
        .args(["--", name])
        .output()
        .unwrap()
}

fn public(output: Output, folder: &Path) -> String {
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let key = DeviceKey::open(folder).unwrap().public_key().to_json();
    let hex = key.trim_matches('"');
    // Never print the actual stream on failure. A regression could expose a key.
    assert!(output.stdout == format!("{hex}\n").as_bytes());
    hex.into()
}

#[test]
fn a_name_gets_one_private_key_and_no_device_or_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("state");
    let device = root.join("device");
    let agents = device.join("agents");
    let name = "a1-".repeat(10) + "xy";
    let folder = agents.join(&name);
    let first = public(create("--state-dir", &root, &name), &folder);
    assert!(!device.join("device.key").exists());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    for path in [&root, &device, &agents, &folder] {
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, 0o700);
    }
    let file = folder.join("device.key");
    let meta = file.metadata().unwrap();
    assert_eq!(meta.mode() & 0o7777, 0o600);
    let again = public(create("--device-dir", &device, &name), &folder);
    assert_eq!(again, first);
    assert_eq!(meta.ino(), file.metadata().unwrap().ino());
    let second = public(create("--device-dir", &device, "-"), &agents.join("-"));
    assert_ne!(first, second);
}

#[test]
fn a_bad_name_makes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("state");
    for name in [
        "",
        &"a".repeat(33),
        ".",
        "..",
        "a/b",
        "A",
        "é",
        "_",
        "b ",
        "z\n",
    ] {
        let output = create("--state-dir", &root, name);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("[a-z0-9-]"));
        assert!(!root.exists());
    }
}

#[test]
fn create_never_repairs_or_redirects_an_existing_identity() {
    let dir = tempfile::tempdir().unwrap();
    let device = dir.path().join("device");
    let agents = device.join("agents");
    let real = agents.join("first");
    let first = public(create("--device-dir", &device, "first"), &real);
    let other = agents.join("other");
    symlink(&real, &other).unwrap();
    let refused = |name| {
        let output = create("--device-dir", &device, name);
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("PRIVATE KEY"));
    };
    refused("other");
    for (path, bad, good) in [
        (&agents, 0o755, 0o700),
        (&real, 0o500, 0o700),
        (&real.join("device.key"), 0o644, 0o600),
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(bad)).unwrap();
        refused("first");
        assert_eq!(path.metadata().unwrap().mode() & 0o7777, bad);
        fs::set_permissions(path, fs::Permissions::from_mode(good)).unwrap();
    }
    assert_eq!(
        public(create("--device-dir", &device, "first"), &real),
        first
    );
    let file = real.join("device.key");
    fs::write(&file, "malformed test data").unwrap();
    refused("first");
    assert!(fs::read(&file).unwrap() == b"malformed test data");
}

#[test]
fn creators_converge_and_the_json_names_only_the_public_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dev");
    let spawn = |json: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_deve"));
        cmd.args(["agent", "create", "one", "--device-dir"])
            .arg(&path);
        if json {
            cmd.arg("--json");
        }
        cmd.stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let (plain, json) = (spawn(false), spawn(true));
    let key = public(plain.wait_with_output().unwrap(), &path.join("agents/one"));
    let out = json.wait_with_output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty());
    let expected = serde_json::json!({
        "command":"agent create", "outcome":"done",
        "result":{"key":key},
    });
    assert!(serde_json::from_slice::<serde_json::Value>(&out.stdout).ok() == Some(expected));
    assert!(out.stdout.iter().filter(|b| **b == b'\n').count() == 1);
}
