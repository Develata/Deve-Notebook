use super::*;
use crate::{files::tests::Scratch, seal::checked};
use deve_model::{
    OpId, RepoId,
    code::Code,
    wire::{Bytes, FailingOp, Rejection},
};

const KEY: SignerKey = SignerKey([2; 32]);
const ID: RequestId = [3; 16];
const DIGEST: Digest = [4; 32];

fn receipt(len: u64) -> Receipt {
    Receipt {
        repo: RepoId([1; 32]),
        creating_key: KEY,
        request_id: ID,
        digest: DIGEST,
        state: ReceiptState::Rejected(Rejection {
            code: Code::TooManyChanges,
            failing: Some(FailingOp {
                index: 7,
                op: Some(OpId([9; 32])),
            }),
        }),
        op_count: 0,
        detail_tag: 12,
        detail_bytes: len,
        fingerprint: [5; 32],
        ops: Vec::new(),
        detail: (len <= PAGE).then(|| Bytes(vec![6; len as usize])),
    }
}

fn expected(material: &[u8], detail: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = b"DEVE-REJECT\x01".to_vec();
    bytes.extend(KEY.0);
    bytes.extend(ID);
    bytes.extend(DIGEST);
    bytes.extend((material.len() as u64).to_be_bytes());
    bytes.extend(material);
    if let Some(detail) = detail {
        bytes.push(1);
        bytes.extend([5; 32]);
        let code = b"TooManyChanges";
        bytes.extend((code.len() as u64).to_be_bytes());
        bytes.extend(code);
        bytes.push(1);
        bytes.extend(7u32.to_be_bytes());
        bytes.push(1);
        bytes.extend([9; 32]);
        bytes.extend(12u16.to_be_bytes());
        bytes.extend((detail.len() as u64).to_be_bytes());
        bytes.extend(detail);
    } else {
        bytes.push(2);
    }
    bytes
}

#[test]
fn each_page_goes_straight_to_the_unpublished_file() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let r = receipt(2 * PAGE + 3);
    let start = || {
        files
            .record(KEY, ID, DIGEST, b"edit", Some(&r))
            .unwrap()
            .unwrap()
    };
    let p = vec![7; PAGE as usize];
    let mut w = start();
    let initial = w.temp.file.metadata().unwrap().len();
    let mut detail = vec![];
    for i in 0..2 {
        assert!(files.rejected().unwrap().is_empty());
        assert_eq!(
            w.next,
            RequestDetail {
                request_id: ID,
                digest: DIGEST,
                fingerprint: [5; 32],
                section: 2,
                page: i
            }
        );
        let part = vec![i as u8; PAGE as usize];
        w = w.append(&files, &part).unwrap().unwrap();
        detail.extend(part);
        assert_eq!(
            w.temp.file.metadata().unwrap().len(),
            initial + detail.len() as u64
        );
    }
    assert!(w.append(&files, &[8; 3]).unwrap().is_none());
    detail.extend([8; 3]);
    let records = files.rejected().unwrap();
    assert_eq!(records.len(), 1);
    let data = fs::read(records[0].path()).unwrap();
    assert_eq!(checked(&data).unwrap(), expected(b"edit", Some(&detail)));
    assert!(records[0].path().ends_with(format!(
        "{}-{}-{}.rej",
        hex(&KEY.0),
        hex(&ID),
        hex(&data[data.len() - 32..])
    )));
    assert!(start().append(&files, &[1]).is_err());
    assert!(
        start()
            .append(&files, &p)
            .unwrap()
            .unwrap()
            .append(&files, &p)
            .unwrap()
            .unwrap()
            .append(&files, &[1; 4])
            .is_err()
    );
    drop(start().append(&files, &p).unwrap());
    assert_eq!(files.rejected().unwrap(), records);
    assert_eq!(fs::read_dir(files.path()).unwrap().count(), 2);
}

#[test]
fn each_judgement_stays_until_explicit_disposal_in_its_directory() {
    let tmp = Scratch::new();
    let tmp2 = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let other = Files::open(&tmp2.0).unwrap();
    fs::write(tmp.0.join("unrelated.rej"), b"mine").unwrap();
    let mut bodies = Vec::new();
    for _ in 0..2 {
        for r in [None, Some(receipt(1)), Some(receipt(6))] {
            assert!(
                files
                    .record(KEY, ID, DIGEST, b"edit", r.as_ref())
                    .unwrap()
                    .is_none()
            );
        }
    }
    drop(files);
    let files = Files::open(&tmp.0).unwrap();
    let records = files.rejected().unwrap();
    assert_eq!(records.len(), 3);
    for record in records {
        bodies.push(checked(&fs::read(record.path()).unwrap()).unwrap().to_vec());
        assert!(other.dispose(&record).is_err());
        assert!(record.path().exists());
        files.dispose(&record).unwrap();
        assert!(!record.path().exists());
    }
    assert!(bodies.contains(&expected(b"edit", None)));
    for n in [1, 6] {
        assert!(bodies.contains(&expected(b"edit", Some(&vec![6; n]))));
    }
    assert!(files.rejected().unwrap().is_empty());
    assert_eq!(fs::read(tmp.0.join("unrelated.rej")).unwrap(), b"mine");
    let mut wrong = receipt(3);
    wrong.state = ReceiptState::Committed;
    assert!(
        files
            .record(KEY, ID, DIGEST, b"edit", Some(&wrong))
            .is_err()
    );
}

#[test]
fn a_published_name_is_not_yet_a_durable_record() {
    let tmp = Scratch::new();
    let files = Files::open(&tmp.0).unwrap();
    let temp = Temp::new(&tmp.0).unwrap();
    let out = Sealed::new(temp.file.try_clone().unwrap());
    let result = publish(&files, temp, out, KEY, ID, |dir| {
        assert_eq!(dir, tmp.0);
        assert_eq!(files.rejected().unwrap().len(), 1);
        Err(io::ErrorKind::ReadOnlyFilesystem.into())
    });
    assert_eq!(
        result.unwrap_err().kind(),
        io::ErrorKind::ReadOnlyFilesystem
    );
}

mod reader;

thread_local! {
    pub(super) static OWNED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
