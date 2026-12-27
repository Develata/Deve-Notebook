//! What a command sees of the journal before it works on anything.

use super::super::{
    Action, GRANT, Head, Patience, REVOKE_DEVICE, TargetKind, Want,
    fixtures::{Setup, command, edit, entry, id, target, write_private},
    step::{Answer, End, Open, Role, Unsendable},
};
use deve_local::state::StateError;
use deve_model::RepoId;
use std::{
    ffi::CString,
    fs,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt},
    time::Duration,
};

fn head_of(action: &Action) -> Head {
    Head {
        repo: action.repo,
        instance: action.instance.clone(),
        method: action.method.clone(),
        target: action.target.clone(),
        input: action.input.clone(),
        ..entry(1, command()).head
    }
}

#[test]
fn own_action() {
    let made = edit();
    let head = head_of(&made);
    let role = |change: &dyn Fn(&mut Action)| {
        let mut action = made.clone();
        change(&mut action);
        action.role(&head)
    };
    let same = Some(Role::Same);
    let elsewhere = target(TargetKind::Document, 4);
    assert_eq!(role(&|_| {}), same);
    assert_eq!(role(&|action| action.input = None), same, "by its ID");
    assert_eq!(
        role(&|action| action.target = Some(elsewhere.clone())),
        same,
        "the path now names another document"
    );
    assert_eq!(
        role(&|action| action.input = Some("/other".to_owned())),
        same,
        "the document has another path now"
    );
    assert_eq!(
        role(&|action| {
            action.target = Some(elsewhere.clone());
            action.input = None;
        }),
        None
    );
    assert_eq!(
        role(&|action| action.method = "doc.create".to_owned()),
        None
    );
    assert_eq!(role(&|action| action.instance = b"/moved".to_vec()), None);
    assert_eq!(role(&|action| action.repo = RepoId([7; 32])), None);

    // Two that have neither a target nor an input are not the same for that.
    let mut bare = made.clone();
    (bare.target, bare.input) = (None, None);
    assert_eq!(bare.role(&head_of(&bare)), None);

    // `revoke grant(G)` and `revoke device(K)` stay apart, also with equal bytes.
    let grant = Action {
        method: "revoke grant".to_owned(),
        target: Some(target(TargetKind::Grant, 8)),
        input: None,
        ..edit()
    };
    let device = Action {
        method: REVOKE_DEVICE.to_owned(),
        target: Some(target(TargetKind::Device, 8)),
        ..grant.clone()
    };
    assert_eq!(grant.role(&head_of(&grant)), same);
    assert_eq!(device.role(&head_of(&device)), same);
    assert_eq!(grant.role(&head_of(&device)), None);
    assert_eq!(device.role(&head_of(&grant)), None);
}

#[test]
fn a_revocation_finds_grants_of_every_store_path() {
    let grant = Action {
        method: GRANT.to_owned(),
        target: Some(target(TargetKind::Grantee, 8)),
        input: None,
        ..edit()
    };
    let revocation = Action {
        method: REVOKE_DEVICE.to_owned(),
        target: Some(target(TargetKind::Device, 8)),
        ..grant.clone()
    };
    let role = |change: &dyn Fn(&mut Action)| {
        let mut made = grant.clone();
        change(&mut made);
        revocation.role(&head_of(&made))
    };
    assert_eq!(role(&|_| {}), Some(Role::Revocation));
    let moved = role(&|made| made.instance = b"/moved".to_vec());
    assert_eq!(moved, Some(Role::Revocation));
    assert_eq!(role(&|made| made.repo = RepoId([7; 32])), None);
    let other = Some(target(TargetKind::Grantee, 9));
    assert_eq!(role(&|made| made.target.clone_from(&other)), None);
    // No other command looks at a grant that is not its own.
    assert_eq!(grant.role(&head_of(&revocation)), None);
}

#[test]
fn creation_order() {
    let setup = Setup::new();
    let journal = setup.journal();
    // Two made at once got the same number. The names decide, whoever reads.
    for (number, seq) in [(5, 3), (4, 3), (9, 1)] {
        let mut entry = entry(seq, command());
        entry.head.key = id(number).0;
        let path = setup
            .root
            .path("journal")
            .join(format!("{}.req", id(number)));
        write_private(&path, &entry.write(Vec::new()).unwrap());
    }
    let order = |journal: &super::super::Journal<'_>| -> Vec<u8> {
        let entries = journal.look().unwrap().entries;
        entries
            .iter()
            .map(|entry| entry.id.0.request_id[0])
            .collect()
    };
    assert_eq!(order(&journal), [9, 4, 5]);
    // The next one comes after all of them, whatever its name.
    setup.leave(&edit(), id(1), command());
    assert_eq!(order(&journal), [9, 4, 5, 1]);
    assert_eq!(
        journal.look().unwrap().entries[3]
            .head
            .as_ref()
            .unwrap()
            .seq,
        4
    );

    // At its largest value the number stays.
    let mut last = entry(u64::MAX, command());
    last.head.key = id(8).0;
    let path = setup.root.path("journal").join(format!("{}.req", id(8)));
    write_private(&path, &last.write(Vec::new()).unwrap());
    setup.leave(&edit(), id(2), command());
    assert_eq!(order(&journal), [9, 4, 5, 1, 2, 8]);
}

#[test]
fn the_first_entry_is_number_one() {
    let setup = Setup::new();
    setup.leave(&edit(), id(1), command());
    let look = setup.journal().look().unwrap();
    let head = look.entries[0].head.as_ref().unwrap();
    assert_eq!((head.seq, &head.method[..]), (1, "doc.edit"));
}

#[test]
fn a_damaged_entry() {
    let setup = Setup::new();
    let journal = setup.root.path("journal");
    setup.leave(&edit(), id(1), command());
    // A head that is cut short, a directory, a link, and a pipe.
    let entry = |n| journal.join(format!("{}.req", id(n)));
    write_private(&entry(2), &[0, 1, 0]);
    fs::create_dir(entry(3)).unwrap();
    fs::write(entry(3).join("kept"), []).unwrap();
    std::os::unix::fs::symlink(entry(1), entry(4)).unwrap();
    let pipe = CString::new(entry(5).as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a valid C string.
    #[allow(unsafe_code)]
    let made = unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) };
    assert_eq!(made, 0);
    let hex = "ab".repeat(32);
    for name in [
        "note.txt",
        "x.req",
        ".0123456789abcdef.tmp",
        &format!("{hex}.cut"),
        &format!("{hex}-{hex}.cut-1"),
        &format!("{}-{hex}.rej", id(7)),
    ] {
        fs::write(journal.join(name), []).unwrap();
    }
    let look = setup.journal().look().unwrap();
    let seen: Vec<_> = look
        .entries
        .iter()
        .map(|entry| (entry.id.0.request_id[0], entry.head.is_some()))
        .collect();
    let damaged = [(2, false), (3, false), (4, false), (5, false)];
    assert_eq!(seen, [&[(1, true)][..], &damaged].concat());
    for n in 1..=5 {
        assert_eq!(setup.journal().in_flight(id(n)).unwrap(), Some(false));
    }
    let mut unknown: Vec<_> = look
        .unknown
        .iter()
        .map(|name| name.to_str().unwrap())
        .collect();
    unknown.sort_unstable();
    let record = format!("{}-{hex}.rej", id(7));
    assert_eq!(unknown, [&record[..], "note.txt", "x.req"]);
    // None of them keeps another command from its write.
    setup.leave(&edit(), id(6), command());

    // Whoever works on one finds the same, and goes on with the next.
    let corrupt = End::Open(Open::Unsendable(Unsendable::Corrupt));
    for n in 2..=5 {
        for role in [Role::Same, Role::Revocation, Role::Resend, Role::List] {
            assert_eq!(setup.work(id(n), role), corrupt, "{n} {role:?}");
        }
    }
    assert_eq!(setup.host.sends(), [""; 0]);
    // It can be given up. That removes the link and not what it leads to, and a directory
    // stays with all that is in it.
    for n in [2, 4, 5] {
        assert_eq!(setup.work(id(n), Role::Abandon), End::Removed);
        assert!(entry(n).symlink_metadata().is_err(), "{n}");
    }
    let refused = setup.try_work(id(3), Role::Abandon, Duration::ZERO);
    assert!(matches!(refused, Err(StateError::Io { path, .. }) if path == entry(3)));
    assert!(entry(3).join("kept").exists());
    assert!(entry(1).exists());
}

/// A file of the journal that another user could have written, or can read, is not used.
/// The check is of the open file, and names it.
#[test]
fn an_entry_that_is_not_private_is_not_used() {
    let setup = Setup::new();
    setup.leave(&edit(), id(1), command());
    let path = setup.root.path("journal").join(format!("{}.req", id(1)));
    let mut journal = setup.journal();
    for mode in [0o640, 0o604, 0o620, 0o700, 0o400] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        let mut errors = vec![journal.look().map(drop).unwrap_err()];
        if mode & 0o200 != 0 {
            errors.push(journal.in_flight(id(1)).map(drop).unwrap_err());
            for role in [Role::Same, Role::Resend, Role::Abandon] {
                errors.push(setup.try_work(id(1), role, Duration::ZERO).unwrap_err());
            }
        }
        for error in errors {
            assert!(
                matches!(&error, StateError::Insecure { path: at } if *at == path),
                "{mode:o}: {error}"
            );
        }
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(journal.look().unwrap().entries.len(), 1);
    let mut work = journal.work(id(1), Role::Same, Patience::For(Duration::ZERO));
    assert!(matches!(work.run().unwrap(), Want::Status(_)));
    assert_eq!(setup.host.sends(), [""; 0]);
}

/// It may be an entry of the same action, so a command that cannot read it does not go on.
/// Its user should be able to.
#[test]
fn an_entry_that_the_system_does_not_give_stops_the_look() {
    let setup = Setup::new();
    setup.leave(&edit(), id(1), command());
    let path = setup.root.path("journal").join(format!("{}.req", id(1)));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let mut journal = setup.journal();
    for error in [
        journal.look().map(drop).unwrap_err(),
        journal
            .publish(&edit(), id(2).0, None, command())
            .map(drop)
            .unwrap_err(),
    ] {
        assert!(matches!(error, StateError::Insecure { path: at } if at == path));
    }
    assert_eq!(setup.files("journal").len(), 1);
    // A whole one that cannot be removed is not blamed for it.
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    setup.host.holds(id(1), Answer::Committed);
    let journal = setup.root.path("journal");
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o500)).unwrap();
    let error = setup
        .try_work(id(1), Role::Abandon, Duration::ZERO)
        .unwrap_err();
    assert!(matches!(error, StateError::Io { path: at, .. } if at == path));
    fs::set_permissions(&journal, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(setup.files("journal").len(), 1);
}

#[test]
fn a_read_creates_no_journal() {
    let setup = Setup::new();
    assert!(super::super::Journal::find(&setup.root).unwrap().is_none());
    assert_eq!(fs::read_dir(setup.path.join("root")).unwrap().count(), 0);
    setup.leave(&edit(), id(1), command());
    let journal = super::super::Journal::find(&setup.root).unwrap().unwrap();
    assert_eq!(journal.look().unwrap().entries.len(), 1);
    assert_eq!(setup.files("rejected"), [""; 0]);
}
