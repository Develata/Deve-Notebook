//! One complete replacement per window. The file never contains a command
//! and is never a source of resends.
mod codec;

use crate::Address;
use deve_editor::Kept;
use deve_model::{
    RepoId, SignerKey,
    wire::{Bytes, Digest, ReceiptState, RequestId, RequestStatus, StatusOutcome},
};
use std::collections::BTreeSet;

pub(crate) type FileId = [u8; 16];

#[cfg_attr(test, derive(Clone))]
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Backup {
    pub repo: RepoId,
    pub store: Bytes,
    pub address: Address,
    pub key: SignerKey,
    pub takes: BTreeSet<FileId>,
    pub entries: Vec<Entry>,
}

#[cfg_attr(test, derive(Clone))]
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Entry {
    pub text: Kept,
    pub request: Option<(RequestId, Option<Digest>)>,
}

impl From<Kept> for Entry {
    fn from(text: Kept) -> Self {
        Self {
            text,
            request: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Found {
    Committed,
    Rejected,
    Conflict,
    Unknown,
}

impl From<StatusOutcome> for Found {
    fn from(status: StatusOutcome) -> Self {
        match status {
            StatusOutcome::Receipt(r) => match r.state {
                ReceiptState::Committed => Self::Committed,
                ReceiptState::Rejected(_) => Self::Rejected,
            },
            StatusOutcome::Unknown => Self::Unknown,
            // A claim belongs to a signed entry. This cannot be our receipt.
            StatusOutcome::RequestConflict | StatusOutcome::Waiting => Self::Conflict,
        }
    }
}

impl Backup {
    /// Build the ordered list without keeping a second copy of any text.
    pub fn checks(&self, store: &Bytes, key: SignerKey) -> impl Iterator<Item = RequestStatus> {
        let same = self.store == *store && self.key == key;
        self.entries.iter().filter(move |_| same).filter_map(|e| {
            let (request_id, digest) = e.request?;
            Some(RequestStatus {
                request_id,
                digest: digest.unwrap_or_default(),
            })
        })
    }

    /// Consume this file's answers before moving to the next. An unknown
    /// can still be in the writer's queue. The editor orders a skipped
    /// deletion out of the file before allowing another submission.
    pub fn restore(
        self,
        store: &Bytes,
        key: SignerKey,
        answers: &mut impl Iterator<Item = Found>,
    ) -> Option<Vec<Kept>> {
        let mut first = true;
        let mut kept = Vec::new();
        for Entry { mut text, request } in self.entries {
            text.edit = None;
            if let Some((_, digest)) = request {
                text.perhaps |= if self.store != *store || self.key != key {
                    true
                } else {
                    match answers.next()? {
                        Found::Committed => continue,
                        Found::Rejected => false,
                        Found::Conflict => true,
                        Found::Unknown => {
                            let mark = first || digest.is_some();
                            first = false;
                            mark
                        }
                    }
                };
            }
            kept.push(text);
        }
        Some(kept)
    }

    pub fn offline(self) -> impl Iterator<Item = Kept> {
        self.entries.into_iter().map(|e| Kept {
            edit: None,
            perhaps: true,
            ..e.text
        })
    }
}

#[cfg(test)]
pub(crate) fn example() -> Backup {
    use deve_editor::Swap;
    use deve_model::{BranchId, NodeId};
    Backup {
        repo: RepoId([1; 32]),
        store: Bytes(vec![0xfe, 2]),
        address: Address {
            branch: BranchId([3; 16]),
            doc: NodeId([4; 32]),
        },
        key: SignerKey([5; 32]),
        takes: BTreeSet::new(),
        entries: vec![
            Kept {
                edit: None,
                perhaps: false,
                words: vec![Swap {
                    gone: "a".into(),
                    come: "字🦀".into(),
                }],
            }
            .into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_editor::{EditId, Swap};

    fn pending() -> Backup {
        let mut b = example();
        for i in 1..=7 {
            b.entries.push(Entry {
                text: Kept {
                    edit: Some(EditId(i)),
                    perhaps: i == 2 || i == 7,
                    words: vec![Swap {
                        come: i.to_string(),
                        gone: String::new(),
                    }],
                },
                request: Some(([i as u8; 16], (i == 6).then_some([6; 32]))),
            });
        }
        b
    }

    #[test]
    fn resolve_each_file_before_joining_preserving_marks_and_order() {
        use Found::*;
        let (store, key) = (example().store, example().key);
        let b = pending();
        let checks: Vec<_> = b.checks(&store, key).collect();
        assert_eq!(checks.len(), 7);
        for (i, check) in checks.iter().enumerate() {
            assert_eq!(check.request_id, [i as u8 + 1; 16]);
            assert_eq!(check.digest, if i == 5 { [6; 32] } else { [0; 32] });
        }
        assert!(
            pending()
                .restore(&store, key, &mut std::iter::empty())
                .is_none()
        );
        let answers = [
            Rejected, Rejected, Conflict, Unknown, Unknown, Unknown, Committed,
        ];
        let mut found = answers.into_iter().chain(answers);
        for b in [b, pending()] {
            let kept = b.restore(&store, key, &mut found).unwrap();
            assert!(kept.iter().all(|k| k.edit.is_none()));
            let words: Vec<_> = kept
                .iter()
                .map(|k| (k.words[0].come.as_str(), k.perhaps))
                .collect();
            assert_eq!(
                words,
                [
                    ("字🦀", false),
                    ("1", false),
                    ("2", true),
                    ("3", true),
                    ("4", true),
                    ("5", false),
                    ("6", true)
                ]
            );
        }
        assert_eq!(found.next(), None);
    }

    #[test]
    fn a_different_key_or_store_gets_no_lookup_and_offline_marks_everything() {
        for (store, key) in [
            (Bytes(vec![2]), example().key),
            (example().store, SignerKey([1; 32])),
        ] {
            let b = pending();
            assert_eq!(b.checks(&store, key).count(), 0);
            let kept = b.restore(&store, key, &mut std::iter::empty()).unwrap();
            assert_eq!(kept.len(), 8);
            assert!(!kept[0].perhaps);
            assert!(kept[1..].iter().all(|k| k.edit.is_none() && k.perhaps));
        }
        assert!(pending().offline().all(|k| k.edit.is_none() && k.perhaps));
    }
}
