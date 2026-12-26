//! The work on one entry, on real files and with a host made of files.

use super::super::{
    EntryId, Patience, Reply, Status, Want,
    fixtures::{REPO, Setup, command, edit, id, signed},
    format::Hex,
    step::{After, Answer, End, Open, Role, Stand, Unsendable},
};
use deve_model::{ActorId, SignerKey, request::request_digest};
use sha2::{Digest, Sha256};
use std::{fs, time::Duration};

const ALL: [Role; 6] = [
    Role::Same,
    Role::SameAsks,
    Role::Revocation,
    Role::Resend,
    Role::List,
    Role::Abandon,
];

fn entry_name(id: EntryId) -> String {
    format!("{id}.req")
}

fn sent(id: EntryId, request: &[u8]) -> String {
    format!("{id} {}", Hex(&request_digest(request)))
}

#[test]
fn a_maker_that_is_not_disturbed_leaves_nothing() {
    let setup = Setup::new();
    assert_eq!(
        setup.make(&edit(), id(1), command()),
        End::Dequeued(Answer::Committed)
    );
    assert_eq!(setup.given(), ["Committed"]);
    assert_eq!(setup.host.sends(), [sent(id(1), &command())]);
    assert_eq!(setup.files("journal"), [""; 0]);
    assert_eq!(setup.files("rejected"), [""; 0]);
}

#[test]
fn a_restored_store_settles_again() {
    for judged in [Answer::Committed, Answer::Rejected] {
        let mut setup = Setup::new();
        // It committed, but its reader was gone.
        setup.host.reads = false;
        let end = setup.make(&edit(), id(1), command());
        assert_eq!(end, End::Open(Open::NotGiven));
        assert_eq!(After::all([end], Stand::Asks), After::NotGiven);
        assert_eq!(setup.files("journal"), [entry_name(id(1))]);
        setup.host.holds(id(1), Answer::Unknown);
        setup.host.judges(judged);
        setup.host.reads = true;
        assert_eq!(setup.work(id(1), Role::Same), End::Dequeued(judged));
        assert_eq!(setup.given(), [format!("{judged:?}")]);
        // The same bytes went out again, under the same ID.
        let expected = sent(id(1), &command());
        assert_eq!(setup.host.sends(), [expected.clone(), expected]);
        assert_eq!(setup.files("journal"), [""; 0]);
        assert_eq!(
            setup.files("rejected").len(),
            usize::from(judged == Answer::Rejected)
        );
    }
}

#[test]
fn resend_keeps_the_entry() {
    for judged in [Answer::Committed, Answer::Rejected] {
        let setup = Setup::new();
        setup.host.judges(judged);
        setup.leave(&edit(), id(1), command());
        for role in [Role::Resend, Role::Revocation, Role::List, Role::Resend] {
            assert_eq!(setup.work(id(1), role), End::Settled(judged));
            assert_eq!(After::all([End::Settled(judged)], Stand::Asks), After::GoOn);
            assert_eq!(setup.files("journal"), [entry_name(id(1))]);
            assert_eq!(setup.files("rejected"), [""; 0], "not theirs to record");
        }
        // The entry waited for its own action, which is given the result, once.
        assert_eq!(setup.given(), [""; 0]);
        assert_eq!(setup.work(id(1), Role::Same), End::Dequeued(judged));
        assert_eq!(setup.work(id(1), Role::Same), End::Gone);
        assert_eq!(setup.given(), [format!("{judged:?}")]);
        assert_eq!(setup.host.sends().len(), 1);
    }
}

#[test]
fn who_only_asks_never_sends() {
    for role in [Role::List, Role::SameAsks, Role::Abandon] {
        let setup = Setup::new();
        setup.leave(&edit(), id(1), command());
        let unknown = End::Open(Open::Host(Answer::Unknown));
        assert_eq!(setup.work(id(1), role), unknown);
        assert_eq!(setup.host.sends(), [""; 0]);
        assert_eq!(setup.files("journal"), [entry_name(id(1))]);
    }
}

#[test]
fn an_unsettled_send_leaves_the_entry() {
    for answer in [Answer::Waiting, Answer::Refused] {
        let setup = Setup::new();
        setup.host.judges(answer);
        let stays = End::Open(Open::Host(answer));
        assert_eq!(setup.make(&edit(), id(1), command()), stays);
        assert_eq!(After::all([stays], Stand::Asks), After::Confirm);
        // It is sent again each time, so a claim is judged anew.
        assert_eq!(setup.work(id(1), Role::Same), stays);
        assert_eq!(setup.work(id(1), Role::Resend), stays);
        assert_eq!(setup.host.sends().len(), 3);
        assert_eq!(setup.given(), [""; 0]);
        assert_eq!(setup.files("journal"), [entry_name(id(1))]);
    }
}

#[test]
fn a_lost_reply_is_asked_for_three_times() {
    let setup = Setup::new();
    setup.host.loses.set(3);
    let end = setup.make(&edit(), id(1), command());
    assert_eq!(end, End::Dequeued(Answer::Committed));
    assert_eq!(setup.host.sends().len(), 1, "the status answered");

    setup.host.loses.set(4);
    let end = setup.make(&edit(), id(2), command());
    assert_eq!(end, End::Open(Open::Unanswered));
    assert_eq!(setup.host.sends().len(), 2);
    // Abandoning needs an answer too.
    setup.host.loses.set(4);
    assert_eq!(setup.work(id(2), Role::Abandon), end);
    assert_eq!(setup.files("journal"), [entry_name(id(2))]);
    let end = setup.work(id(2), Role::Same);
    assert_eq!(end, End::Dequeued(Answer::Committed));
    assert_eq!(setup.host.effects().len(), 2);
}

#[test]
fn an_entry_that_cannot_be_sent() {
    fn corrupt(setup: &mut Setup) {
        let path = setup.root.path("journal").join(entry_name(id(1)));
        let mut bytes = fs::read(&path).unwrap();
        // In the request, which the head does not show.
        let at = bytes.len() - 40;
        bytes[at] ^= 1;
        fs::write(path, bytes).unwrap();
    }
    type Change = fn(&mut Setup);
    let cases: [(Change, Unsendable); 3] = [
        (corrupt, Unsendable::Corrupt),
        (
            |setup| setup.host.instance = b"/moved".to_vec(),
            Unsendable::Instance,
        ),
        (|setup| setup.host.keys.clear(), Unsendable::Key),
    ];
    for (change, why) in cases {
        for judged in [None, Some(Answer::Committed)] {
            let mut setup = Setup::new();
            setup.leave(&edit(), id(1), command());
            if let Some(answer) = judged {
                setup.host.holds(id(1), answer);
            }
            change(&mut setup);
            for role in ALL {
                let end = setup.work(id(1), role);
                if role == Role::Abandon {
                    assert_eq!(end, End::Removed, "{why:?}");
                    assert_eq!(setup.files("journal"), [""; 0]);
                } else {
                    assert_eq!(end, End::Open(Open::Unsendable(why)), "{role:?}");
                    assert_eq!(After::all([end], Stand::Asks), After::Confirm);
                    assert_eq!(setup.files("journal"), [entry_name(id(1))]);
                }
            }
            assert_eq!(setup.host.sends(), [""; 0]);
            assert_eq!(setup.given(), [""; 0]);
        }
    }
}

#[test]
fn abandon() {
    let setup = Setup::new();
    let end_of = |answer| {
        setup.leave(&edit(), id(1), command());
        setup.host.holds(id(1), answer);
        setup.work(id(1), Role::Abandon)
    };
    assert_eq!(end_of(Answer::Waiting), End::Removed);
    assert_eq!(setup.given(), [""; 0]);
    let mut given = Vec::new();
    for answer in [Answer::Committed, Answer::Rejected, Answer::Conflict] {
        assert_eq!(end_of(answer), End::Dequeued(answer));
        assert_eq!(setup.files("journal"), [""; 0]);
        given.push(format!("{answer:?}"));
        assert_eq!(setup.given(), given);
    }
    assert_eq!(
        setup.files("rejected").len(),
        2,
        "but for the committed one"
    );
    assert_eq!(setup.host.sends(), [""; 0]);
    assert_eq!(setup.work(id(1), Role::Abandon), End::Gone);
}

/// The host has another key now and does not know the request. A command goes to it from no
/// session any more, so it can be given up. A signed entry still goes.
#[test]
fn a_command_under_an_old_host_key_can_be_given_up() {
    let mut setup = Setup::new();
    let (own, other) = (setup.host.own, SignerKey([9; 32]));
    let unknown = End::Open(Open::Host(Answer::Unknown));
    let stranded = End::Open(Open::Host(Answer::Stranded));
    let refused = End::Open(Open::Host(Answer::Refused));
    setup.leave(&edit(), id(1), command());
    setup.host.own = other;
    assert_eq!(setup.work(id(1), Role::List), stranded);
    for role in [Role::Same, Role::Resend] {
        assert_eq!(setup.work(id(1), role), refused, "it is sent as any other");
    }
    // The key is back, and with it a resend could settle it.
    setup.host.own = own;
    assert_eq!(setup.work(id(1), Role::Abandon), unknown);
    assert_eq!(setup.files("journal"), [entry_name(id(1))]);

    setup.host.own = other;
    assert_eq!(setup.work(id(1), Role::Abandon), End::Removed);
    assert_eq!(setup.files("journal"), [""; 0]);
    setup.host.own = own;
    assert_eq!(setup.work(id(1), Role::Same), End::Gone);
    assert_eq!(setup.host.effects(), [""; 0], "it never takes effect");
    assert_eq!(setup.given(), [""; 0]);

    setup.host.own = other;
    setup.leave(&edit(), id(2), signed());
    assert_eq!(setup.work(id(2), Role::Abandon), unknown);
    let settled = End::Dequeued(Answer::Committed);
    assert_eq!(setup.work(id(2), Role::Same), settled);
}

/// The host has the same key, and its session another author now, or none (D128). No session
/// that is opened now sends the command, so it can be given up. A signed entry still goes.
#[test]
fn a_command_of_another_author_can_be_given_up() {
    let unknown = End::Open(Open::Host(Answer::Unknown));
    let unbound = End::Open(Open::Host(Answer::Unbound));
    let refused = End::Open(Open::Host(Answer::Refused));
    for other in [None, Some(ActorId([9; 32]))] {
        let mut setup = Setup::new();
        let own = setup.host.author;
        setup.leave(&edit(), id(1), command());
        setup.host.author = other;
        assert_eq!(setup.work(id(1), Role::List), unbound);
        for role in [Role::Same, Role::Resend] {
            let end = setup.work(id(1), role);
            assert_eq!(end, refused, "it is sent as any other");
        }
        // The grants are as they were, and a resend could settle it.
        setup.host.author = own;
        assert_eq!(setup.work(id(1), Role::Abandon), unknown);
        assert_eq!(setup.files("journal"), [entry_name(id(1))]);

        setup.host.author = other;
        assert_eq!(setup.work(id(1), Role::Abandon), End::Removed);
        assert_eq!(setup.files("journal"), [""; 0]);
        assert_eq!(setup.given(), [""; 0]);

        setup.leave(&edit(), id(2), signed());
        assert_eq!(setup.work(id(2), Role::Abandon), unknown);
        let settled = End::Dequeued(Answer::Committed);
        assert_eq!(setup.work(id(2), Role::Same), settled);
    }
}

/// The bytes of a rejected record, put together by hand from P7's table.
pub(super) fn record(entry: &[u8], outcome: &[u8]) -> (String, Vec<u8>) {
    let mut bytes = vec![0, 1];
    bytes.extend((entry.len() as u32).to_be_bytes());
    bytes.extend(entry);
    bytes.extend(outcome);
    let checksum = Sha256::digest(&bytes);
    bytes.extend(checksum);
    (format!("{}-{}.rej", id(1), Hex(&checksum)), bytes)
}

pub(super) fn rejected(setup: &Setup) -> Vec<u8> {
    let rejection = setup.host.rejection();
    let mut outcome = vec![1];
    outcome.extend(rejection.fingerprint);
    outcome.extend((rejection.code.len() as u32).to_be_bytes());
    outcome.extend(rejection.code.as_bytes());
    // The failing op's index, and no ID.
    outcome.extend([1, 0, 0, 0, 3, 0]);
    outcome.extend(rejection.detail_tag.to_be_bytes());
    outcome.extend(rejection.detail_bytes.to_be_bytes());
    outcome.extend(setup.host.detail());
    outcome
}

#[test]
fn a_record_holds_every_page() {
    for inline in [false, true] {
        let mut setup = Setup::new();
        setup.host.inline = inline;
        setup.host.judges(Answer::Rejected);
        setup.leave(&edit(), id(1), command());
        let path = setup.root.path("journal").join(entry_name(id(1)));
        let entry = fs::read(path).unwrap();
        // Its reader is gone the first time, so the record is there before the entry goes.
        setup.host.reads = false;
        assert_eq!(setup.work(id(1), Role::Same), End::Open(Open::NotGiven));
        let (name, bytes) = record(&entry, &rejected(&setup));
        assert_eq!(setup.files("rejected"), [&name[..]]);
        let path = setup.root.path("rejected").join(&name);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(setup.files("journal"), [entry_name(id(1))]);
        // A damaged one is replaced.
        fs::write(&path, b"damaged").unwrap();
        setup.host.reads = true;
        let end = setup.work(id(1), Role::Same);
        assert_eq!(end, End::Dequeued(Answer::Rejected));
        assert_eq!(setup.files("rejected"), [name]);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

/// What was checked is what is kept, also when the file is damaged while the host judges.
#[test]
fn a_record_is_made_of_what_was_checked() {
    let mut setup = Setup::new();
    setup.host.inline = true;
    setup.leave(&edit(), id(1), command());
    let path = setup.root.path("journal").join(entry_name(id(1)));
    let entry = fs::read(&path).unwrap();
    let mut journal = setup.journal();
    let mut work = journal.work(id(1), Role::Same, Patience::For(Duration::ZERO));
    assert!(matches!(work.run().unwrap(), Want::Status(_)));
    fs::write(&path, b"damaged").unwrap();
    let status = Status::Rejected(setup.host.rejection());
    work.reply(Reply::Status(status)).unwrap();
    assert!(matches!(work.run().unwrap(), Want::Give(Answer::Rejected)));
    let (name, bytes) = record(&entry, &rejected(&setup));
    let path = setup.root.path("rejected").join(name);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

/// Each page is asked for by its number, and stands at its place. One of another length is
/// no answer, and after a lost one it starts again. That the host gives the page it was
/// asked for is its own to keep: nothing here compares the whole with the fingerprint.
#[test]
fn a_record_has_the_pages_in_their_order() {
    let setup = Setup::new();
    setup.host.judges(Answer::Rejected);
    setup.leave(&edit(), id(1), command());
    let mut journal = setup.journal();
    let mut work = journal.work(id(1), Role::Same, Patience::For(Duration::ZERO));
    let ask = |work: &mut super::super::Work<'_>| {
        assert!(matches!(work.run().unwrap(), Want::Status(_)));
        let rejection = setup.host.rejection();
        work.reply(Reply::Status(Status::Rejected(rejection)))
            .unwrap();
        assert!(matches!(work.run().unwrap(), Want::Page { number: 0, .. }));
    };
    let pages = setup.host.detail();
    let pages: Vec<_> = pages.chunks(65_536).map(<[u8]>::to_vec).collect();
    assert_ne!(pages[0], pages[1], "their order can be seen");
    ask(&mut work);
    // The last page is shorter than the first.
    work.reply(Reply::Page(pages[2].clone())).unwrap();
    assert_eq!(setup.files("rejected"), [""; 0]);
    ask(&mut work);
    work.reply(Reply::Page(pages[0].clone())).unwrap();
    assert!(matches!(work.run().unwrap(), Want::Page { number: 1, .. }));
    work.reply(Reply::Lost).unwrap();
    ask(&mut work);
    for (n, page) in pages.iter().enumerate() {
        let wanted = work.run().unwrap();
        assert!(matches!(wanted, Want::Page { number, .. } if number == n as u64));
        work.reply(Reply::Page(page.clone())).unwrap();
    }
    assert!(matches!(work.run().unwrap(), Want::Give(Answer::Rejected)));
    drop(work);
    let entry = setup.root.path("journal").join(entry_name(id(1)));
    let (name, bytes) = record(&fs::read(entry).unwrap(), &rejected(&setup));
    assert_eq!(setup.files("rejected"), [&name[..]]);
    let record = setup.root.path("rejected").join(name);
    assert_eq!(fs::read(record).unwrap(), bytes);
}

/// A page that the host refuses is an answer: no whole record can be made, so the entry
/// stays, and nobody asks for ever.
#[test]
fn a_refused_page_leaves_the_entry() {
    let setup = Setup::new();
    setup.leave(&edit(), id(1), command());
    let mut journal = setup.journal();
    let mut work = journal.work(id(1), Role::Same, Patience::For(Duration::ZERO));
    assert!(matches!(work.run().unwrap(), Want::Status(_)));
    let rejection = setup.host.rejection();
    work.reply(Reply::Status(Status::Rejected(rejection)))
        .unwrap();
    assert!(matches!(work.run().unwrap(), Want::Page { number: 0, .. }));
    work.reply(Reply::Status(Status::Refused)).unwrap();
    let end = work.run().unwrap();
    assert!(matches!(
        end,
        Want::End(End::Open(Open::Host(Answer::Refused)))
    ));
    drop(work);
    assert_eq!(setup.files("journal"), [entry_name(id(1))]);
    // Whoever publishes there next removes what was begun.
    assert_eq!(
        setup.work(id(1), Role::Same),
        End::Dequeued(Answer::Committed)
    );
}

#[test]
fn records_of_one_request() {
    let mut setup = Setup::new();
    let abandoned = |setup: &Setup, request: Vec<u8>, answer| {
        setup.leave(&edit(), id(1), request);
        let path = setup.root.path("journal").join(entry_name(id(1)));
        let entry = fs::read(path).unwrap();
        setup.host.holds(id(1), answer);
        for role in ALL {
            if answer == Answer::Conflict && role != Role::Abandon {
                // Everybody else only reports it.
                let end = setup.work(id(1), role);
                assert_eq!(end, End::Open(Open::Host(answer)), "{role:?}");
            }
        }
        let end = setup.work(id(1), Role::Abandon);
        assert_eq!(end, End::Dequeued(answer));
        entry
    };
    let mut names = Vec::new();
    // Two requests with one ID, and the second judged twice with different receipts.
    for request in [command(), signed()] {
        let entry = abandoned(&setup, request, Answer::Conflict);
        names.push(record(&entry, &[2]).0);
    }
    for fingerprint in [1, 2] {
        setup.host.fingerprint = fingerprint;
        let entry = abandoned(&setup, signed(), Answer::Rejected);
        names.push(record(&entry, &rejected(&setup)).0);
    }
    names.sort();
    assert_eq!(setup.files("rejected"), names);
}

#[test]
#[should_panic(expected = "not this repository's request")]
fn a_request_to_another_repository_gets_no_entry() {
    let setup = Setup::new();
    let mut action = edit();
    action.repo.0[0] ^= 1;
    assert_ne!(action.repo, REPO);
    let _ = setup.journal().publish(&action, id(1).0, None, command());
}
