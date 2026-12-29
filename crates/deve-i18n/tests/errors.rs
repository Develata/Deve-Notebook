//! This is the only user of deve-model in this crate.
use deve_i18n::{Context, Locale, Platform, error};
use deve_model::wire::ErrorCode;

fn translated(code: &str) {
    for locale in [Locale::En, Locale::ZhCn] {
        let ctx = Context {
            locale,
            platform: Platform::Macos,
        };
        assert!(error(code, ctx).is_some_and(|s| !s.is_empty()), "{code}");
    }
}

#[test]
fn every_wire_code_has_a_decision() {
    use ErrorCode::*;
    // The same list drives both the check of real wire spellings and the
    // exhaustive match, so adding a variant breaks this test at compile time.
    macro_rules! check {
        ($($shown:ident),+ $(,)?) => {
            for code in [$($shown),+] {
                match code {
                    $($shown)|+ => translated(code.name()),
                    // No alias changes, repository creation or anchor commands.
                    AliasReserved | PageCursorInvalidAliasesChanged | InitLedgerNotEmpty
                    | UnknownAnchor | AnchorBranchMismatch => unreachable!(),
                    // The desktop uses this device directly. No session binding
                    // or signed entry upload with a waiting page.
                    BindNotAllowed | PageCursorInvalidWaitingExpired => unreachable!(),
                    // The connector shows the start code inside it.
                    OpenFailed => unreachable!(),
                    // The desktop opens and targets nodes by ID, never by path.
                    InvalidPath | PathNotFound | PathNotADirectory | AmbiguousPath => unreachable!(),
                    // The desktop calls no `folder.*` method. `deve folder` reports these.
                    FolderCorrupt | FolderVersionUnsupported | FolderBoundElsewhere | FolderUnsupported
                    | FolderHalted | FolderInUse | FolderAlreadyAttached | FolderRestored | FolderIo
                    | LowSpace | FolderAuthorMissing | OldFilesFull | PathBlocked | NotUtf8
                    | FileTooLarge | KeptFull | Ignored | HardLinked | WatcherFailed | NoFolder
                    | NeedsConfirmation => unreachable!(),
                }
            }
        };
    }
    check!(
        ParseError,
        InvalidRequest,
        MethodNotFound,
        InvalidParams,
        SplicesOutOfOrder,
        MessageTooLarge,
        InvalidCallId,
        DuplicateCallId,
        HelloRequired,
        IncompatibleClient,
        BadSessionProof,
        RequestTooLarge,
        AssemblyLimit,
        UnknownUpload,
        AssemblyBrokenGap,
        AssemblyBrokenPartChanged,
        AssemblyBrokenIdentityChanged,
        AssemblyBrokenPartTooLarge,
        AssemblyBrokenInvalidBase64,
        AssemblyBrokenIncomplete,
        CreatingKeyMismatch,
        DigestMismatch,
        RepositoryMismatch,
        RequestConflict,
        NotInitialized,
        CommandNeedsHostSession,
        AuthorNotBound,
        ClockUnavailable,
        SignRefused,
        DeviceKeyUnavailable,
        BuilderDefect,
        SnapshotTooLarge,
        CursorInvalidScopeMismatch,
        CursorInvalidNewGeneration,
        CursorInvalidPrefixMismatch,
        CursorInvalidEvicted,
        CursorInvalidAheadOfHead,
        CursorInvalidStateMismatch,
        InvalidAck,
        PageCursorInvalidFrontierUnknown,
        PageCursorInvalidReceiptChanged,
        FrontierRefExpired,
        FrontierTooWide,
        UnknownBase,
        ResourceExhaustedVersions,
        ResourceExhaustedSubscriptions,
        StoreCorrupt,
        StoreIo,
        CounterOverflow,
        CapacityExceeded,
        TooManyChanges,
        BaseNotRepresentable,
        StoreStopped,
    );
}

#[test]
fn client_codes_and_receipt_details_have_sentences() {
    for code in [
        "Connecting",
        "Settling",
        "Reconnecting",
        "Disconnected",
        "ClientDocumentLimit",
        "ClientRequestOrder",
        "ClientRandom",
        "ClientLocked",
        "ClientIo",
        "BackupUnreadable",
        "ClientProtocol",
        "ClientShutdown",
        "ClientWrongHost",
        "ClientRequestsFull",
        "ClientClosed",
        "HostKeyChanged",
        "SnapshotTimeout",
        "SlowAnswer",
        "ProgramMissing",
        "ConnectionLimit",
        "Incompatible",
        "PeerMismatch",
        "StartFailed",
        "StartTimeout",
        "StoreLocked",
        "DeviceLocked",
        "DeviceBusy",
        "FolderStopping",
        "RepeatedCrash",
        "LocalIo",
        "StoreMissing",
        "BaseConflict:MovedToTrash",
        "BaseConflict:GapBroken",
        "NodeChanged:name",
        "NodeChanged:parent",
        "WouldCreateCycle",
        "NameExists",
        "SigningRefused:NoGrant",
    ] {
        translated(code);
    }
    let ctx = Context {
        locale: Locale::ZhCn,
        platform: Platform::Linux,
    };
    assert!(
        error("BaseConflict:MovedToTrash", ctx)
            .unwrap()
            .contains("废纸篓")
    );
    assert_ne!(
        error("NodeChanged:name", ctx),
        error("NodeChanged:parent", ctx)
    );
}

#[test]
fn unknown_codes_have_no_sentence() {
    let ctx = Context {
        locale: Locale::En,
        platform: Platform::Macos,
    };
    for code in [
        "",
        "Surprise",
        "StoreIo:Unknown",
        "BaseConflict:Other",
        "BaseConflict:MovedToTrash:x",
        "authornotbound",
    ] {
        assert_eq!(error(code, ctx), None, "{code}");
    }
}
