use crate::{
    Context,
    msg::{problem as p, status},
};

/// A cause for a known code. Match the entire spelling, including details.
/// On `None` display a general message such as [status::stopped] with the
/// original code. Never infer a suggested action from a prefix.
pub fn error(code: &str, ctx: Context) -> Option<&'static str> {
    let message = match code {
        // Answers and interruptions during document and tree operations.
        "ParseError" | "InvalidRequest" | "InvalidCallId" | "DuplicateCallId" => p::invalid,
        "MethodNotFound" => p::unknown_command,
        "InvalidParams" | "SplicesOutOfOrder" => p::arguments,
        "MessageTooLarge" | "RequestTooLarge" | "TooManyChanges" => p::too_large,
        "HelloRequired" | "CommandNeedsHostSession" | "EndpointRefused" => p::connection,
        "IncompatibleClient" | "Incompatible" => p::incompatible,
        "CreatingKeyMismatch" | "BadSessionProof" | "BadSignature" => p::identity,
        "AssemblyLimit" => p::transfer_full,
        "UnknownUpload"
        | "AssemblyBroken:Gap"
        | "AssemblyBroken:PartChanged"
        | "AssemblyBroken:IdentityChanged"
        | "AssemblyBroken:PartTooLarge"
        | "AssemblyBroken:InvalidBase64"
        | "AssemblyBroken:Incomplete"
        | "DigestMismatch" => p::transfer,
        "RepositoryMismatch" | "WrongRepository" | "ClientWrongHost" | "PinMismatch" => {
            p::wrong_repo
        }
        "RequestConflict" => p::conflict,
        "NotInitialized" => p::uninitialized,
        "AuthorNotBound" => p::author,
        "ClockUnavailable" => p::clock,
        "SignRefused" => p::signing,
        "DeviceKeyUnavailable" => p::no_key,
        "BuilderDefect" => p::build,
        "SnapshotTooLarge" => p::snapshot,
        "CursorInvalid:ScopeMismatch"
        | "CursorInvalid:NewGeneration"
        | "CursorInvalid:PrefixMismatch"
        | "CursorInvalid:Evicted"
        | "CursorInvalid:AheadOfHead"
        | "CursorInvalid:StateMismatch"
        | "InvalidAck" => p::refresh,
        "PageCursorInvalid:ReceiptChanged" => p::result_changed,
        "PageCursorInvalid:FrontierUnknown" | "FrontierRefExpired" | "UnknownBase" => p::version,
        "FrontierTooWide" | "BaseNotRepresentable" => p::wide,
        "ResourceExhausted:Versions" | "ResourceExhausted:Subscriptions" => p::busy,
        "StoreCorrupt" => p::damaged,
        "StoreIo" => p::disk,
        "CounterOverflow" | "CapacityExceeded" => p::capacity,
        "StoreStopped" => p::stopped,

        // Rejected edits and changes of the tree come from receipts.
        "BaseConflict:RunBroken"
        | "BaseConflict:GapBroken"
        | "BaseConflict:AmbiguousSlide"
        | "OutOfRange" => p::overlap,
        "BaseConflict:MovedToTrash" => p::trashed,
        "NodeNotInBase" | "TargetUnplaced" | "NodeNotPlaced:node" | "UnknownNode"
        | "UnknownDocument" => p::item_missing,
        "TargetTrashed" => p::item_trashed,
        "NodeChanged:name" => p::renamed,
        "NodeChanged:parent" => p::moved,
        "NodeNotPlaced:parent"
        | "NodeNotPlaced:dst"
        | "NotADirectoryTarget:parent"
        | "NotADirectoryTarget:dst"
        | "NotADirectory" => p::folder,
        "NotTrashedInBase" => p::not_trashed,
        "DescendantsChanged" => p::children,
        "NameExists" => p::name_taken,
        "WouldCreateCycle" => p::cycle,
        "SigningRefused:Revoked" | "Unauthorized:Revoked" => p::revoked,
        "SigningRefused:LeaseExpired" => p::expired,
        "SigningRefused:NoGrant"
        | "Unauthorized:GrantNotInPast"
        | "Unauthorized:NotAGrant"
        | "Unauthorized:SignerMismatch"
        | "Unauthorized:AuthorNotGranted"
        | "Unauthorized:BranchNotGranted"
        | "Unauthorized:CapabilityNotGranted" => p::permission,
        "DependsOnRejectedRequest" | "DependsOnRejected" => p::previous,
        "InvalidName" => p::name,
        "EmptyUndo" => p::undo,
        "EmptyOperation" => status::refused,
        "DependsOnHeld" => p::waiting,

        // The shared client and the local desktop connector.
        "Connecting" => status::connecting,
        "Settling" => status::settling,
        "ConnectionLimit" => status::busy,
        "ProgramMissing" => status::missing,
        "BackupUnreadable" => status::read_failed,
        "ClientClosed" => status::closed,
        "ClientDocumentLimit" => p::limit,
        "ClientRequestOrder" => p::order,
        "ClientRandom" => p::random,
        "ClientLocked" => p::locked,
        "ClientIo" | "LocalIo" => p::local_io,
        "ClientProtocol" => p::protocol,
        "ClientShutdown" => p::shutdown,
        "ClientRequestsFull" => p::full,
        "SlowAnswer" => p::slow,
        "SnapshotTimeout" => p::timeout,
        "HostKeyChanged" => p::key_changed,
        "Disconnected" => p::disconnected,
        "Reconnecting" => p::reconnecting,
        "PeerMismatch" => p::peer,
        "StartTimeout" => p::start_timeout,
        "StartFailed" => p::start_failed,
        "StoreLocked" => p::store_locked,
        "DeviceLocked" => p::device_locked,
        "DeviceBusy" => p::device_busy,
        "FolderStopping" => p::folder_stopping,
        "RepeatedCrash" => p::repeated_crash,
        "StoreMissing" => p::store_missing,
        "LocksUnsupported" => p::locks,
        "LimitsLowered" => p::limits,
        "DerivedMissing" => p::index,
        "SchemaUnsupported" => p::schema,
        _ => return None,
    };
    Some(message(ctx))
}
