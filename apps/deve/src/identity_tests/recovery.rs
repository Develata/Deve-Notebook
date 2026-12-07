use super::*;
use crate::{
    device::Domain,
    drill::{CardInput, drill},
    entries::{self, DeviceRevocation},
    paper_card::PaperCard,
    root_file::{self, InitRootError},
};
use deve_ledger::{store::codec::Failing, verify_ed25519};
use deve_model::session::{TAG_LOCAL_SESSION, proof_message};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub(super) fn public_card_input() -> CardInput {
    // Independent transcription fixture: derive the indices using the BIP39
    // bit layout, and read the printed pin from the published P4a R1 vector.
    let mut bits = vec![1u8; 32];
    bits.push(Sha256::digest(&bits)[0]);
    let words = (0..24)
        .map(|i| {
            let index = (i * 11..i * 11 + 11).fold(0usize, |n, b| {
                (n << 1) | usize::from((bits[b / 8] >> (7 - b % 8)) & 1)
            });
            bip39::Language::English.word_list()[index]
        })
        .collect::<Vec<_>>()
        .join(" ");
    let vector = include_bytes!("../../tests/fixtures/root-payload-v1.bin");
    CardInput {
        version: 1,
        words: Zeroizing::new(words),
        nonce: "00".repeat(16),
        repo: vector[73..].iter().map(|b| format!("{b:02x}")).collect(),
    }
}

pub(super) fn record_entry(bytes: &[u8]) -> Entry {
    // Independent reader for assertions about the exact public on-disk bytes.
    assert_eq!(&bytes[..2], &[0, 1]);
    let repo = RepoId(bytes[2..34].try_into().unwrap());
    let instance_len = u32::from_be_bytes(bytes[34..38].try_into().unwrap()) as usize;
    let fields = &bytes[38 + instance_len..bytes.len() - 32];
    let key = RequestKey {
        creating_key: SignerKey(fields[..32].try_into().unwrap()),
        request_id: fields[32..48].try_into().unwrap(),
    };
    let request = &fields[84..];
    let frame = &request[43..];
    let entry = Entry::new(repo, key, vec![frame.to_vec()]).unwrap();
    assert_eq!(entry.encode(), request);
    assert_eq!(entry.digest(), fields[48..80]);
    assert_eq!(
        Sha256::digest(&bytes[..bytes.len() - 32]).as_slice(),
        &bytes[bytes.len() - 32..]
    );
    entry
}
fn rejected(answer: Settlement, code: &str, op: OpId) -> Receipt {
    let Settlement::Receipt(receipt) = answer else {
        panic!("expected rejection");
    };
    assert_eq!(
        receipt.state,
        ReceiptState::Rejected {
            code: code.into(),
            failing: Some(Failing {
                index: 0,
                op: Some(op)
            })
        }
    );
    receipt
}
fn grant_device(s: &mut Store, root: &RootPayload, target: u8, actor: ActorId, n: u64) -> OpId {
    let e = entries::grant(
        s,
        &RootSigner::new(root),
        key(2, n),
        &Cut::Tip,
        IntentId::from_u64(n),
        rights(target, actor),
    )
    .unwrap();
    committed(s.settle(&e, NOW).unwrap()).inline_ops[0].id
}
fn revoke_device(s: &mut Store, root: &RootPayload, target: u8, n: u64) -> OpId {
    let a = DeviceRevocation {
        cut: Cut::Tip,
        intent: IntentId::from_u64(n),
        device: who(target),
        reason: RevocationReason::Revoked,
    };
    let e = entries::revoke_device(s, &RootSigner::new(root), key(2, n), &a)
        .unwrap()
        .entry
        .unwrap();
    assert_eq!(
        deve_ledger::decode_frame(&e.frames()[0])
            .unwrap()
            .0
            .op
            .parents,
        s.identity_cut(&Cut::Tip, Grants::None).unwrap().heads
    );
    committed(s.settle(&e, NOW).unwrap())
        .inline_ops
        .last()
        .unwrap()
        .id
}
#[test]
fn second_device_proves_and_no_device_recovery_uses_old_namespace() {
    let tmp = TempDir::new().unwrap();
    let root = root(1);
    let repo = root.repo_id();
    let mut s = db(tmp.path(), &root);
    let g = submit(&mut s, 2, 1, vec![first(&root, 2, 1)]).inline_ops[0].id;
    let g2 = grant_device(&mut s, &root, 5, person(), 2);
    fixtures(5, 1);
    let key2 = DeviceKey::open_or_create(&tmp.path().join("device")).unwrap();
    let k = key2.public_key();
    assert_eq!(k, who(5));
    let msg = proof_message(repo, &[0x11; 32], k);
    let sig = key2.sign(Domain::LocalSession, &msg).unwrap();
    let tagged = [TAG_LOCAL_SESSION, &msg].concat();
    verify_ed25519(&tagged, &k, &sig).unwrap();
    assert!(verify_ed25519(&msg, &k, &sig).is_err());
    assert!(verify_ed25519(&[deve_ledger::TAG_OP_SIG, &msg].concat(), &k, &sig).is_err());
    assert!(verify_ed25519(&[TAG_LOCAL_SESSION, &tagged].concat(), &k, &sig).is_err());
    assert_eq!(
        s.identity_author(k).unwrap().session_author(who(2), k),
        None
    );
    assert_eq!(
        s.identity_author(who(2))
            .unwrap()
            .session_author(who(2), who(2)),
        Some(person())
    );
    let second = move_frame(repo, 5, person(), g2, &[], 3);
    let entry = Entry::new(repo, key(5, 3), vec![second]).unwrap();
    let r = committed(s.settle(&entry, NOW).unwrap());
    assert_eq!(r.key.creating_key, k);
    assert_eq!(
        s.status(key(2, 3), entry.digest()).unwrap(),
        RequestStatus::Unknown
    );
    revoke_device(&mut s, &root, 5, 4);
    let revoked = revoke_device(&mut s, &root, 2, 5);
    for device in [2, 5] {
        assert!(!s.identity_author(who(device)).unwrap().has_grant);
    }
    fixtures(7, 1);
    let new_key = DeviceKey::open_or_create(&tmp.path().join("replacement")).unwrap();
    let fingerprint: String = new_key
        .public_key()
        .0
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // D4's full public fingerprint from the independent frozen L0 vector.
    assert_eq!(
        fingerprint,
        "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c"
    );
    let g3 = grant_device(&mut s, &root, 7, person(), 6);
    submit(
        &mut s,
        7,
        7,
        vec![move_frame(repo, 7, person(), g3, &[], 7)],
    );
    let bad = move_frame(repo, 2, person(), g, &[revoked], 8);
    let bad_id = id(&bad);
    let e = Entry::new(repo, key(2, 8), vec![bad]).unwrap();
    let r = rejected(s.settle(&e, NOW).unwrap(), "Unauthorized:Revoked", bad_id);
    s.close().unwrap();
    let mut s = open(tmp.path(), &root);
    assert_eq!(
        s.status(e.key(), e.digest()).unwrap(),
        RequestStatus::Receipt(r.clone())
    );
    assert_eq!(s.settle(&e, NOW).unwrap(), Settlement::Receipt(r));
    submit(&mut s, 2, 9, vec![move_frame(repo, 2, person(), g, &[], 9)]);
}

#[test]
fn card_fields_pin_and_descriptor_must_all_agree() {
    let r = root(1);
    let pin = r.repo_id();
    let desc = descriptor(&r);
    drill(public_card_input(), pin, desc).unwrap();
    for fault in 0..7 {
        let mut input = public_card_input();
        let mut trusted = pin;
        let mut d = desc;
        match fault {
            0 => input.version = 2,
            1 => input.words = Zeroizing::new("abandon".into()),
            2 => input.words = Zeroizing::new("abandon ".repeat(24)),
            3 => input.nonce = "01".repeat(16),
            4 => input.repo = "00".repeat(32),
            5 => trusted = root(3).repo_id(),
            _ => d.nonce[0] ^= 1,
        }
        assert!(drill(input, trusted, d).is_err(), "field {fault}");
    }
}
#[test]
fn machine_loss_restores_history_from_disk_file_and_card() {
    fixtures(2, 1);
    let old = TempDir::new().unwrap();
    let p = Paths::new(old.path());
    let (actor, g, genesis) = created(p.create().unwrap());
    let r = root(1);
    let backup = TempDir::new().unwrap();
    let mut s = open(&p.store, &r);
    let old_op = move_frame(r.repo_id(), 2, actor, g, &[], 4);
    let old_id = id(&old_op);
    let e = Entry::new(r.repo_id(), key(2, 4), vec![old_op.clone()]).unwrap();
    let saved = committed(s.settle(&e, NOW).unwrap());
    s.close().unwrap();
    fs::copy(
        p.store.join("ledger.redb"),
        backup.path().join("ledger-backup"),
    )
    .unwrap();
    let encrypted = backup.path().join("root-backup.age");
    fs::copy(&p.root, &encrypted).unwrap();
    let card = PaperCard::encode(&r);
    old.close().unwrap(); // Lose the temporary machine, including config, keys and redb.
    for from_file in [true, false] {
        fixtures(5, 1);
        let fresh = TempDir::new().unwrap();
        let q = Paths::new(fresh.path());
        if from_file {
            root_file::restore(
                &encrypted,
                &q.root,
                r.repo_id(),
                pass(),
                pass(),
                UnlockOptions::Standard,
            )
            .unwrap();
        } else {
            card.restore(r.repo_id(), &q.root, pass(), UnlockOptions::Standard)
                .unwrap();
        }
        assert!(matches!(
            q.run(Mode::Adopt(r.repo_id())),
            Err(InitError::LedgerLost)
        ));
        assert!(!q.store.exists());
        fs::create_dir(&q.store).unwrap();
        fs::copy(
            backup.path().join("ledger-backup"),
            q.store.join("ledger.redb"),
        )
        .unwrap();
        let Initialized::Adopted { device, author, .. } = q.run(Mode::Adopt(r.repo_id())).unwrap()
        else {
            panic!("adopt")
        };
        assert_eq!(device, who(5));
        assert!(!author.has_grant);
        assert!(!q.config.join("init.request").exists());
        let mut s = open(&q.store, &r);
        assert_eq!(
            s.kept_body(&old_id).unwrap().unwrap(),
            parse_frame(&old_op).unwrap().body
        );
        assert_eq!(
            s.status(e.key(), e.digest()).unwrap(),
            RequestStatus::Receipt(saved.clone())
        );
        assert_eq!(
            s.status(genesis.key, genesis.digest).unwrap(),
            RequestStatus::Receipt(genesis.clone())
        );
        let confirmed = s.identity_author(who(2)).unwrap().author.unwrap();
        assert_eq!(confirmed, actor);
        let new_grant = grant_device(&mut s, &r, 5, confirmed, 5);
        let revoke = revoke_device(&mut s, &r, 2, 6);
        let f = move_frame(r.repo_id(), 2, actor, g, &[revoke], 7);
        let bad = id(&f);
        let e = Entry::new(r.repo_id(), key(2, 7), vec![f]).unwrap();
        rejected(s.settle(&e, NOW).unwrap(), "Unauthorized:Revoked", bad);
        submit(
            &mut s,
            5,
            8,
            vec![move_frame(r.repo_id(), 5, actor, new_grant, &[], 8)],
        );
    }
}
#[test]
fn lost_passphrase_lost_card_and_exposure_require_different_recoveries() {
    fixtures(2, 1);
    let dir = TempDir::new().unwrap();
    let p = Paths::new(dir.path());
    created(p.create().unwrap());
    let r = root(1);
    let pin = p.pin();
    let original = fs::read(&p.root).unwrap();
    let new_phrase = || Passphrase::from("public-replacement-passphrase".to_owned());
    let other = dir.path().join("restored.age");
    let card = PaperCard::encode(&r);
    card.restore(pin, &other, new_phrase(), UnlockOptions::Standard)
        .unwrap();
    assert_eq!(fs::read(&p.root).unwrap(), original);
    assert!(root_file::open(&other, pass(), UnlockOptions::Standard).is_err());
    let bytes = root_file::open(&other, new_phrase(), UnlockOptions::Standard).unwrap();
    let recovered = RootPayload::decode(&bytes).unwrap();
    let replacement = PaperCard::encode(&recovered);
    assert!(replacement.words.as_str() == public_card_input().words.as_str());
    drill(public_card_input(), pin, descriptor(&r)).unwrap();

    fixtures(5, 3);
    let fresh = TempDir::new().unwrap();
    let q = Paths::new(fresh.path());
    created(q.create().unwrap());
    let new_root = root(3);
    assert_ne!(new_root.public_key(), r.public_key());
    assert_ne!(new_root.nonce(), r.nonce());
    assert_ne!(q.pin(), pin);
    let mut s = open(&q.store, &new_root);
    let mut foreign = deve_ledger::decode_frame(&first(&r, 7, 3)).unwrap().0.op;
    foreign.repo = q.pin();
    foreign.parents = s.identity_cut(&Cut::Tip, Grants::None).unwrap().heads;
    let f = frame(&foreign, 1);
    let bad = id(&f);
    let e = Entry::new(s.repo(), key(5, 3), vec![f]).unwrap();
    rejected(s.settle(&e, NOW).unwrap(), "Unauthorized:RootOnly", bad);
    grant_device(&mut s, &new_root, 7, person(), 4);
    assert!(
        card.restore(q.pin(), &other, new_phrase(), UnlockOptions::Standard)
            .is_err()
    );
    assert!(
        card.restore(pin, &q.root, pass(), UnlockOptions::Standard)
            .is_err()
    );
    let mut wrong = PaperCard::encode(&r);
    wrong.nonce = "01".repeat(16);
    assert!(
        wrong
            .restore(pin, &other, new_phrase(), UnlockOptions::Standard)
            .is_err()
    );
}

#[test]
fn host_restart_without_root_and_init_peak_logn17() {
    fixtures(2, 1);
    let tmp = TempDir::new().unwrap();
    let p = Paths::new(tmp.path());
    let (_, _, receipt) = created(p.create().unwrap());
    fs::rename(&p.root, tmp.path().join("offline-root.age")).unwrap();
    let pin = p.pin();
    let s = Store::open(&p.store, pin, Options::default(), NOW).unwrap();
    assert_eq!(
        s.status(receipt.key, receipt.digest).unwrap(),
        RequestStatus::Receipt(receipt)
    );
    s.close().unwrap();
    assert!(matches!(
        p.create(),
        Err(InitError::Root(InitRootError::IdentityNeedsRestore))
    ));
}
