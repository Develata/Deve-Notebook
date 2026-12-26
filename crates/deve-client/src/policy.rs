//! Retry a frozen command only on evidence from its own namespace.
//! The caller handles connection loss first, with the protocol's disposition.

use deve_model::wire::{ErrorCode, Receipt, ReceiptState, StatusOutcome};
use std::time::Duration;

pub(crate) const SLOW: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct Pause(u8);

impl Pause {
    pub fn next(&mut self) -> Duration {
        let delay = Duration::from_millis(100 << self.0);
        self.0 = (self.0 + 1).min(7);
        delay.min(SLOW)
    }
}

#[derive(Default)]
pub(crate) struct Damage(bool);

impl Damage {
    /// Call once per lost connection and once per connector outcome.
    /// Its first observation counts even beside success. A successful
    /// recovery can have met that same dying host again.
    pub fn ended(&mut self, reported: bool, connected: bool) -> bool {
        let second = self.0 && reported && !connected;
        self.0 |= reported;
        second
    }
}

pub(crate) enum Evidence {
    Hello {
        same_key: bool,
        sent: bool,
        blocked: Option<ErrorCode>,
    },
    Status(StatusOutcome),
    Answer(Box<Receipt>),
    Error(ErrorCode),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Next {
    Status,
    Send,
    Committed(Box<Receipt>),
    Record(Box<Receipt>),
    RecordConflict,
    Unknown,
    Retry(ErrorCode),
    Hold(ErrorCode),
    Invalid,
}

/// Nothing here depends on whether the editor still wants the answer.
pub(crate) fn decide(evidence: Evidence) -> Next {
    use ErrorCode::*;
    use Evidence::*;
    use StatusOutcome as Found;
    match evidence {
        Hello {
            same_key: false,
            blocked: Some(RequestConflict),
            ..
        } => Next::RecordConflict,
        Hello {
            same_key: false, ..
        } => Next::Unknown,
        Hello {
            blocked: Some(code),
            ..
        } if code != AuthorNotBound => Next::Hold(code),
        Hello { sent: true, .. } | Error(PageCursorInvalidReceiptChanged) => Next::Status,
        Hello { sent: false, .. } | Status(Found::Unknown) => Next::Send,
        Status(Found::RequestConflict) => Next::Hold(RequestConflict),
        // Waiting belongs only to signed entries. No resend on that evidence.
        Status(Found::Waiting) => Next::Invalid,
        Status(Found::Receipt(r)) | Answer(r) => match r.state {
            ReceiptState::Committed => Next::Committed(r),
            ReceiptState::Rejected(_) => Next::Record(r),
        },
        Error(
            code @ (RequestConflict | DigestMismatch | InvalidParams | SplicesOutOfOrder
            | RequestTooLarge | AuthorNotBound),
        ) => Next::Hold(code),
        Error(code) => Next::Retry(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::{RepoId, SignerKey, code::Code, wire::Rejection};

    #[test]
    fn recover_only_in_the_creating_namespace() {
        use ErrorCode::*;
        let hello = |same_key, sent, blocked| {
            decide(Evidence::Hello {
                same_key,
                sent,
                blocked,
            })
        };
        assert_eq!(hello(true, false, None), Next::Send);
        assert_eq!(hello(true, true, None), Next::Status);
        assert_eq!(hello(true, true, Some(AuthorNotBound)), Next::Status);
        assert_eq!(
            hello(false, true, Some(RequestConflict)),
            Next::RecordConflict
        );
        for code in [None, Some(AuthorNotBound), Some(DigestMismatch)] {
            assert_eq!(hello(false, true, code), Next::Unknown);
        }
        assert_eq!(decide(Evidence::Status(StatusOutcome::Unknown)), Next::Send);
        assert_eq!(
            decide(Evidence::Status(StatusOutcome::Waiting)),
            Next::Invalid
        );
        assert_eq!(
            decide(Evidence::Status(StatusOutcome::RequestConflict)),
            Next::Hold(RequestConflict)
        );
        for code in [
            RequestConflict,
            DigestMismatch,
            InvalidParams,
            SplicesOutOfOrder,
            RequestTooLarge,
        ] {
            assert_eq!(decide(Evidence::Error(code)), Next::Hold(code));
            assert_eq!(hello(true, true, Some(code)), Next::Hold(code));
        }
        assert_eq!(
            decide(Evidence::Error(AuthorNotBound)),
            Next::Hold(AuthorNotBound)
        );
        for code in [
            ClockUnavailable,
            SignRefused,
            DeviceKeyUnavailable,
            CommandNeedsHostSession,
            UnknownUpload,
        ] {
            assert_eq!(decide(Evidence::Error(code)), Next::Retry(code));
        }
        assert_eq!(
            decide(Evidence::Error(PageCursorInvalidReceiptChanged)),
            Next::Status
        );
    }

    #[test]
    fn a_lost_answer_and_a_direct_answer_have_the_same_end() {
        let mut r = Box::new(Receipt {
            repo: RepoId([1; 32]),
            creating_key: SignerKey([2; 32]),
            request_id: [3; 16],
            digest: [4; 32],
            state: ReceiptState::Committed,
            op_count: 0,
            detail_tag: 0,
            detail_bytes: 0,
            fingerprint: [5; 32],
            ops: vec![],
            detail: Some(deve_model::wire::Bytes(vec![])),
        });
        for rejected in [false, true] {
            let expected = if rejected {
                r.state = ReceiptState::Rejected(Rejection {
                    code: Code::TooManyChanges,
                    failing: None,
                });
                Next::Record(r.clone())
            } else {
                Next::Committed(r.clone())
            };
            assert_eq!(
                decide(Evidence::Status(StatusOutcome::Receipt(r.clone()))),
                expected
            );
            assert_eq!(decide(Evidence::Answer(r.clone())), expected);
        }
    }

    #[test]
    fn damage_counts_reports_not_connections_or_attempts() {
        for success in [true, false] {
            let mut count = Damage::default();
            assert!(!count.ended(false, true));
            assert!(!count.ended(true, success));
            assert!(!count.ended(false, false)); // 503
            assert!(!count.ended(true, true)); // successful recovery
            assert!(!count.ended(false, true));
            assert!(count.ended(true, false)); // the next loss or a failed connector
        }
    }

    #[test]
    fn exponential_pauses_are_bounded_even_after_many_losses() {
        let mut pause = Pause::default();
        for ms in [100, 200, 400, 800, 1600, 3200, 6400] {
            assert_eq!(pause.next(), Duration::from_millis(ms));
        }
        for _ in 0..300 {
            assert_eq!(pause.next(), Duration::from_secs(10));
        }
    }
}
