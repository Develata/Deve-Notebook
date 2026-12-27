//! The codes of the root key, its card and `init` (S2 §8, "P4's key files" and what the
//! errata add). Each `match` names every variant, so that a new one gets its code here.

use super::{super::output::Object, Failure};
use crate::{
    drill::DrillError,
    entries::EntryError,
    identity_ipc::HostError,
    identity_store::{CutError, SeamError},
    init::{InitError, Locations},
    journal,
    paper_card::{CardError, RestoreError},
    root_file::{FileRestoreError, IdentityConflict, InitRootError, RootFileError},
    root_payload::PayloadError,
    root_signer::RootSignError,
    session::{CallError, spelled},
};
use deve_ledger::store::{ErrorClass, Settlement, StoreError};
use deve_local::state::StateError;
use deve_model::{
    RepoId,
    code::Code,
    json::Encode,
    wire::{self, Empty},
};
use std::path::Path;

impl Failure {
    /// Somebody has to be asked, and nobody can be.
    pub fn terminal_required(what: &str) -> Self {
        Self::new(
            "TerminalRequired",
            format!("{what}, and this process has no terminal"),
        )
    }

    /// The terminal is there, and gives no answer.
    pub fn terminal_failed(what: &str, why: impl ToString) -> Self {
        Self::new(
            "TerminalRequired",
            format!("{what}, and the terminal failed: {}", why.to_string()),
        )
    }

    /// The configuration was not finished.
    pub fn no_descriptor(configuration: &Path) -> Self {
        Self::new(
            "RepoConfigCorrupt",
            format!("{configuration:?} has no repo.descriptor yet: `deve init` writes it"),
        )
    }

    /// The card was not written down, or could not be shown.
    pub fn card_refused(why: impl ToString) -> Self {
        Self::new("CardRefused", why.to_string())
    }

    /// An inherited descriptor gives no passphrase.
    pub fn descriptor(option: &str, why: impl ToString) -> Self {
        Self::new("InputUnreadable", format!("{option}: {}", why.to_string()))
    }

    /// No first request is there to recover from.
    fn no_record() -> Self {
        Self::new(
            "InitNoRecord",
            "this store has no first request here. Only if you know that no ledger was ever begun with this root, `deve init` makes one. Otherwise restore that ledger, and attach this machine to it with `deve init --adopt`",
        )
    }

    /// A state of the configuration that only its owner can put right.
    fn configuration(code: &str) -> Self {
        Self::new(
            code,
            "the files of the configuration do not belong together: keep them as they are, and see the guide on recovering a repository identity",
        )
    }

    /// Why `init` did not come to its end. The receipt of a rejected request is given apart
    /// from this. `repo` is known once the root file was opened.
    pub fn init(error: InitError, places: &Locations<'_>, repo: Option<RepoId>) -> Self {
        let text = error.to_string();
        let store = places.store;
        match error {
            InitError::RepoConfigCorrupt => Self::configuration("RepoConfigCorrupt"),
            InitError::InitRecordCorrupt => Self::configuration("InitRecordCorrupt"),
            InitError::InitDeviceChanged(record) => {
                let state = match record.admitted {
                    Some(true) => "is in the ledger",
                    Some(false) => "is not in the ledger",
                    None => "may be in the ledger or not",
                };
                // No grant can be the second one of a ledger that has none.
                let first = match record.admitted {
                    Some(true) => "",
                    _ => {
                        ". If that ledger has no grant at all, neither can help: see the guide on recovering a repository identity"
                    }
                };
                Self::new(
                    "InitDeviceChanged",
                    format!(
                        "the first grant, {}, was made for another device key than this one. It names the person {}, and {state}. `deve init --adopt` attaches this device, and `deve grant` lets it write{first}",
                        spelled(&record.grant),
                        spelled(&record.actor)
                    ),
                )
            }
            InitError::InitInstanceMismatch => Self::new(
                "InitInstanceMismatch",
                "the first request was made for a store at another place: move the store back there",
            ),
            InitError::InitNoRecord => Self::no_record(),
            InitError::InitNotRejected => Self::new(
                "InitNotRejected",
                "the first request was not rejected, so nothing may replace it: run `deve init`",
            ),
            InitError::NotGiven => Self::host_io(text),
            InitError::Deadline => Self::deadline(),
            InitError::InitLedgerNotEmpty => Self::new(
                "InitLedgerNotEmpty",
                "the store has a history already, and this first request is not in it: `deve init --adopt` attaches this machine to it",
            ),
            InitError::LedgerLost => Self::new(
                "LedgerLost",
                format!(
                    "the ledger that was at {store:?} is gone, or nothing is in it: restore it from a backup"
                ),
            ),
            InitError::IdentityConflict => IdentityConflict.into(),
            InitError::Settlement(settlement) => Self::settlement(*settlement),
            InitError::Root(error) => error.into(),
            InitError::Device(error) => error.into(),
            InitError::Io(error) => StateError::opening(places.config, error).into(),
            InitError::StoreIo(error) => Self::new("StoreIo", format!("{store:?}: {error}")),
            InitError::Random(error) => Self::random(error),
            InitError::Sign(error) => error.into(),
            InitError::Card(error) => Self::card_refused(error),
            InitError::Store(error) => error.into(),
            InitError::Host(error) => Self::host(error, store, repo),
        }
    }

    /// Why the host of `init` gave no answer.
    fn host(error: HostError, store: &Path, repo: Option<RepoId>) -> Self {
        let text = error.to_string();
        match error {
            // No host is started before the root file says which repository it is.
            HostError::Start(error) => Self::start(error, store, repo.expect("it is known")),
            HostError::Refused(refusal) => Self::call(CallError::Refused(refusal)),
            HostError::Deadline => Self::deadline(),
            HostError::ForeignKey => Self::new(
                "InitDeviceChanged",
                "the device key was replaced while this command ran: run it again",
            ),
            HostError::Device(error) => error.into(),
            HostError::Connection(_) | HostError::Protocol(_) | HostError::Io(_) => {
                Self::host_io(text)
            }
        }
    }

    /// Why nothing was signed. `at_tip`: the newest version was read. What did not fit one
    /// operation is kept by the caller.
    pub fn unsigned(error: EntryError, store: &Path, repo: RepoId, at_tip: bool) -> Self {
        let text = error.to_string();
        match error {
            EntryError::BaseNotRepresentable(draft) => {
                RootSignError::BaseNotRepresentable(Box::new(draft.detail)).into()
            }
            EntryError::NotAGrantAtCut => Self::new(
                "NotAGrantAtCut",
                "this ID is of no grant that the version has: `deve identity grants` lists them",
            ),
            EntryError::RevocationTooLarge {
                bytes,
                limit,
                grants,
            } => {
                let hint = (grants > 1).then_some("--batch");
                let detail = Object::new()
                    .put("bytes", &bytes)
                    .put("limit", &limit)
                    .put("grants", &(grants as u64))
                    .put("hint", &hint);
                Self {
                    detail: Some(detail.value().to_json()),
                    ..Self::new(
                        "RevocationTooLarge",
                        match hint {
                            Some(_) => format!(
                                "{grants} grants take a request of {bytes} bytes, and the host takes {limit}: nothing was sent. With --batch they are revoked in parts"
                            ),
                            None => format!(
                                "the revocation of one grant takes a request of {bytes} bytes, and the host takes {limit}: it was not sent"
                            ),
                        },
                    )
                }
            }
            EntryError::RepositoryMismatch => Self::new(
                "RepositoryMismatch",
                "the root file is another repository's",
            ),
            EntryError::NoGovernanceHead if at_tip => Self::not_initialized(),
            EntryError::NoGovernanceHead => Self::new(
                Code::NotInitialized.name(),
                "the version of --at has no grant yet",
            ),
            EntryError::Sign(error) => error.into(),
            EntryError::Read(CutError::UnknownBase(_)) => Self::new(
                Code::UnknownBase.name(),
                "the store does not have every operation of this version",
            ),
            EntryError::Read(CutError::Seam(error)) | EntryError::Store(error) => {
                Self::seam(error, store, repo)
            }
            EntryError::Request(_) => Self::too_large(crate::cli::write::request_limit()),
            EntryError::JournalCorrupt => Self::new("JournalCorrupt", text),
            EntryError::Random => Self::random(text),
        }
    }

    /// Why a read that belongs to a signature has no answer.
    pub fn seam(error: SeamError, store: &Path, repo: RepoId) -> Self {
        match error {
            SeamError::Store(error) => error.into(),
            SeamError::Host(HostError::ForeignKey) => Self::new(
                "JournalKeyUnavailable",
                "the request was made under another device key, which is not here",
            ),
            SeamError::Host(error) => Self::host(error, store, Some(repo)),
        }
    }

    /// No connection lasted for a question that is no request's.
    pub fn unanswered(why: &str) -> Self {
        Self::new(
            "RequestUnanswered",
            format!("the host gave no answer after three reconnections: {why}"),
        )
    }

    /// The final check of a revocation could not be finished, for this reason.
    pub fn unchecked(self) -> Self {
        let why = "whether the device has other rights left is not known, so run the command again";
        self.also(why)
    }

    /// The same failure, which says one more thing.
    pub fn also(mut self, more: &str) -> Self {
        let said = match self.start.as_mut().and_then(|start| start.hint.as_mut()) {
            Some(hint) => hint,
            None => &mut self.text,
        };
        said.push_str(". ");
        said.push_str(more);
        self
    }

    /// The host rejected a request under this code.
    pub fn refused(code: &str) -> Self {
        Self::new(code, "the host rejected the request")
    }

    /// Something about the record of a revocation in parts, which only its owner can end.
    pub fn stuck(code: &str, why: &str, cut: &Path) -> Self {
        Self::new(
            code,
            format!(
                "{why}: remove {cut:?} to end this action, and the next run with --batch begins a new one with what is still granted"
            ),
        )
    }

    /// Any answer about the first request but its commit.
    fn settlement(settlement: Settlement) -> Self {
        let refused = |error: wire::Error<'_>| Self::call(CallError::Refused(error.into()));
        match settlement {
            Settlement::Receipt(receipt) => match receipt.state {
                deve_ledger::store::ReceiptState::Rejected { code, .. } => Self::new(
                    &code,
                    "the host rejected the first request: `deve init --recover-rejected` replaces it",
                ),
                deve_ledger::store::ReceiptState::Committed => unreachable!("a commit is no error"),
            },
            Settlement::Waiting { .. } => Self::new(
                "RequestWaiting",
                "the first request waits for operations that this store does not have",
            ),
            Settlement::RequestConflict => refused(wire::Error::RequestConflict(Empty {})),
            Settlement::NotInitialized => Self::not_initialized(),
            Settlement::InitLedgerNotEmpty => refused(wire::Error::InitLedgerNotEmpty(Empty {})),
            Settlement::RepositoryMismatch => Self::new(
                "RepositoryMismatch",
                "the endpoint's host serves another repository",
            ),
            Settlement::EmptySignedEntry => unreachable!("a first request has one frame"),
        }
    }
}

impl From<journal::cut::CutError> for Failure {
    fn from(error: journal::cut::CutError) -> Self {
        use journal::cut::CutError as Cut;
        match error {
            Cut::InFlight { path } => Self::in_flight(&format!("{path:?}")),
            Cut::Corrupt { path } => {
                // The record of a batch begins with the name of its cut file.
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let action = name.split(['-', '.']).next().unwrap_or_default();
                Self::stuck(
                    "JournalCorrupt",
                    &format!(
                        "{path:?} is damaged or missing, or the recorded revocation has another --reason"
                    ),
                    &path.with_file_name(format!("{action}.cut")),
                )
            }
            Cut::Deadline => Self::deadline(),
            Cut::State(error) => error.into(),
        }
    }
}

/// `init` reaches the store through its host, which gives its own codes. These are the few
/// that this process finds itself.
impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        let code = match (&error, error.class()) {
            (StoreError::StoreMissing, _) => Code::StoreMissing,
            (_, ErrorClass::Corrupt) => Code::StoreCorrupt,
            (_, ErrorClass::CounterOverflow) => Code::CounterOverflow,
            (_, ErrorClass::Other) => Code::StoreIo,
        };
        Self::new(code.name(), error.to_string())
    }
}

impl Failure {
    /// The final check of `revoke device` found grants live whose revocation had committed.
    pub fn revocation_lost(count: usize) -> Self {
        Self::new(
            "RevocationLost",
            format!(
                "{count} of the revoked grants are live again: the store was put back to before their revocation. Revoke the device again"
            ),
        )
    }
}

impl From<RootFileError> for Failure {
    fn from(error: RootFileError) -> Self {
        let text = error.to_string();
        let code = match &error {
            RootFileError::CiphertextTooLarge => "RootCiphertextTooLarge",
            RootFileError::MalformedHeader => "RootMalformedHeader",
            RootFileError::WorkFactorAboveCap { log_n, cap } => {
                let hint = (*log_n == 18 && *cap < 18).then_some("--allow-logn-18");
                let detail = Object::new()
                    .put("log_n", &u32::from(*log_n))
                    .put("cap", &u32::from(*cap))
                    .put("hint", &hint);
                return Self {
                    detail: Some(detail.value().to_json()),
                    ..Self::new("RootWorkFactorAboveCap", text)
                };
            }
            RootFileError::WrongPassphraseOrDamagedStanza => "RootWrongPassphraseOrDamaged",
            RootFileError::DamagedAfterUnwrap => "RootDamagedAfterUnwrap",
            RootFileError::PayloadTooLarge => "RootPayloadTooLarge",
            RootFileError::MissingFile => "RootFileMissing",
            RootFileError::UnsafePath(_) => "UnsafePath",
            RootFileError::AlreadyExists => "RootFileConflict",
            RootFileError::EmptyPassphrase => "EmptyPassphrase",
            RootFileError::Encrypt => "RootEncryptFailed",
            RootFileError::VerificationMismatch => "RootVerificationMismatch",
            RootFileError::Lock(_) => "UnlockLockFailed",
            RootFileError::PathRefused(_) => "KeyPathRefused",
            RootFileError::Deadline => return Self::deadline(),
            RootFileError::Random(error) => return Self::random(error),
            RootFileError::Io(_) | RootFileError::Volatile { .. } => "KeyFileIo",
        };
        Self::new(code, text)
    }
}

impl From<PayloadError> for Failure {
    fn from(error: PayloadError) -> Self {
        let code = match &error {
            PayloadError::Length => "RootPayloadMalformed:length",
            PayloadError::Magic => "RootPayloadMalformed:magic",
            PayloadError::Version(_) => "RootPayloadMalformed:version",
            PayloadError::RepoMismatch => "RootPayloadInconsistent",
            PayloadError::PinMismatch => "RootPinMismatch",
        };
        Self::new(code, error.to_string())
    }
}

impl From<IdentityConflict> for Failure {
    fn from(error: IdentityConflict) -> Self {
        Self::new("IdentityConflict", error.to_string())
    }
}

impl From<InitRootError> for Failure {
    fn from(error: InitRootError) -> Self {
        let text = error.to_string();
        match error {
            InitRootError::File(error) => error.into(),
            InitRootError::Payload(error) => error.into(),
            InitRootError::IdentityConflict(error) => error.into(),
            InitRootError::IdentityNeedsRestore => Self::new(
                "IdentityNeedsRestore",
                "the root file of this repository is not there: `deve root restore` makes it from a backup or from the card",
            ),
            InitRootError::NoPassphrase => Self::terminal_required(&text),
        }
    }
}

impl From<FileRestoreError> for Failure {
    fn from(error: FileRestoreError) -> Self {
        match error {
            FileRestoreError::File(error) => error.into(),
            FileRestoreError::Payload(error) => error.into(),
        }
    }
}

impl From<CardError> for Failure {
    fn from(error: CardError) -> Self {
        let code = match &error {
            CardError::Version(_) => "CardMalformed:version",
            CardError::WordCount => "CardMalformed:word_count",
            CardError::UnknownWord => "CardMalformed:unknown_word",
            CardError::Checksum => "CardMalformed:checksum",
            CardError::Nonce => "CardMalformed:nonce",
            CardError::Repo => "CardMalformed:repo",
            CardError::RepoMismatch => "CardRepoMismatch",
        };
        Self::new(code, error.to_string())
    }
}

impl From<RestoreError> for Failure {
    fn from(error: RestoreError) -> Self {
        match error {
            RestoreError::Card(error) => error.into(),
            RestoreError::Payload(error) => error.into(),
            RestoreError::File(error) => error.into(),
        }
    }
}

impl From<DrillError> for Failure {
    fn from(error: DrillError) -> Self {
        match error {
            DrillError::Card(error) => error.into(),
            DrillError::Pin(error) => error.into(),
            DrillError::IdentityConflict => IdentityConflict.into(),
        }
    }
}

impl From<RootSignError> for Failure {
    fn from(error: RootSignError) -> Self {
        let text = error.to_string();
        match error {
            // The text of the ledger's error is its code.
            RootSignError::Invalid(error) => Self::new(
                &error.to_string(),
                "the root key signs no operation that breaks this rule",
            ),
            RootSignError::BaseNotRepresentable(detail) => Self {
                detail: super::super::detail::json(&detail).map(|detail| detail.to_json()),
                ..Self::new(
                    Code::BaseNotRepresentable.name(),
                    "the operation would name more versions than one can",
                )
            },
            RootSignError::RoundTrip => Self::new("SignRefused", text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{device::DeviceKeyError, init::ChangedDevice};
    use std::io;

    fn code(failure: impl Into<Failure>) -> String {
        failure.into().code
    }

    /// `grant` helps only where the ledger has a grant already.
    #[test]
    fn a_changed_device_is_told_what_may_not_help() {
        let nowhere = Path::new("/nowhere");
        let places = Locations {
            device: nowhere,
            config: nowhere,
            root: nowhere,
            store: nowhere,
        };
        for (admitted, first) in [(Some(true), false), (Some(false), true), (None, true)] {
            let record = ChangedDevice {
                actor: deve_model::ActorId([1; 32]),
                grant: deve_model::OpId([2; 32]),
                admitted,
            };
            let error = InitError::InitDeviceChanged(Box::new(record));
            let text = Failure::init(error, &places, None).text;
            assert!(text.contains("`deve grant` lets it write"), "{text}");
            assert_eq!(text.contains("has no grant at all"), first, "{text}");
        }
    }

    /// The time is not a failure of the files.
    #[test]
    fn the_time_has_one_code() {
        let over = || io::Error::from(deve_local::key_file::Refused::Time);
        assert_eq!(code(DeviceKeyError::from(over())), "DeadlineExceeded");
        assert_eq!(code(RootFileError::from(over())), "DeadlineExceeded");
        assert_eq!(code(journal::cut::CutError::Deadline), "DeadlineExceeded");
    }

    /// What no input can cause: a fault of the libraries, of the system or of the account's
    /// own directory.
    #[test]
    fn what_no_input_can_cause_has_its_code_too() {
        let io = || io::Error::other("none");
        for (error, expected) in [
            (RootFileError::Encrypt, "RootEncryptFailed"),
            (
                RootFileError::VerificationMismatch,
                "RootVerificationMismatch",
            ),
            (RootFileError::Lock(io()), "UnlockLockFailed"),
            (RootFileError::Random(io()), "RandomUnavailable"),
        ] {
            assert_eq!(code(error), expected);
        }
        assert_eq!(code(RootSignError::RoundTrip), "SignRefused");
        assert_eq!(code(DeviceKeyError::Encode), "DeviceKeyEncodeFailed");
        assert_eq!(code(DeviceKeyError::Random), "RandomUnavailable");
    }

    /// S2 §8: a path that §A.3 refuses, a link and a pipe are told from another failure.
    #[test]
    fn a_refused_path_is_no_failure_of_the_system() {
        let system = || io::Error::from_raw_os_error(libc::EIO);
        assert_eq!(code(RootFileError::PathRefused("why")), "KeyPathRefused");
        assert_eq!(code(DeviceKeyError::PathRefused("why")), "KeyPathRefused");
        assert_eq!(code(RootFileError::from(system())), "KeyFileIo");
        assert_eq!(code(DeviceKeyError::from(system())), "KeyFileIo");
        let link = io::Error::from_raw_os_error(libc::ELOOP);
        assert_eq!(code(RootFileError::from(link)), "KeyPathRefused");
    }

    /// The detail says what the user has to know to let it through.
    #[test]
    fn a_work_factor_above_the_cap_names_the_option_that_permits_it() {
        for (log_n, cap, hint) in [
            (18, 17, r#","hint":"--allow-logn-18""#),
            (19, 17, ""),
            (19, 18, ""),
        ] {
            let failure = Failure::from(RootFileError::WorkFactorAboveCap { log_n, cap });
            assert_eq!(failure.code, "RootWorkFactorAboveCap");
            assert_eq!(
                failure.detail.unwrap(),
                format!(r#"{{"log_n":{log_n},"cap":{cap}{hint}}}"#)
            );
            assert_eq!(failure.text.contains("--allow-logn-18"), !hint.is_empty());
        }
    }
}
