//! Receipt codes of S2 §8 and the P5 errata, including B5's frozen names.

use std::fmt;

pub(crate) const INVALID_PARAMS: &str = "InvalidParams";

macro_rules! spelling {
    ($code:ident) => {
        stringify!($code)
    };
    ($code:ident $wire:literal) => {
        $wire
    };
}

macro_rules! codes {
    (
        $( $tag:literal => { $( $recorded:ident => $name:literal, )+ } )+
        unrecorded { $( $unrecorded:ident $(=> $wire:literal)?, )+ }
    ) => {
        /// An outcome or protocol code. A recorded code has exactly one S1 detail tag.
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
        pub enum Code {
            $( $( #[doc = $name] $recorded, )+ )+
            $( #[doc = stringify!($unrecorded)] $unrecorded, )+
            /// InvalidParams with a field-bounds reason in its detail.
            InvalidParams(InvalidParamsReason),
        }

        impl Code {
            /// The stable full code string used by S2 and B5.
            pub const fn name(self) -> &'static str {
                match self {
                    $( $( Self::$recorded => $name, )+ )+
                    $( Self::$unrecorded => spelling!($unrecorded $($wire)?), )+
                    Self::InvalidParams(_) => INVALID_PARAMS,
                }
            }

            /// The S1 §3 detail tag if this code can appear in a receipt.
            pub const fn detail_tag(self) -> Option<u16> {
                match self {
                    $( $( Self::$recorded )|+ => Some($tag), )+
                    $( Self::$unrecorded )|+ | Self::InvalidParams(_) => None,
                }
            }

            pub(crate) fn unrecorded(name: &str) -> Option<Self> {
                match name {
                    $( spelling!($unrecorded $($wire)?) => Some(Self::$unrecorded), )+
                    _ => None,
                }
            }

            /// Look up the full name of a receipt code.
            pub fn from_recorded_name(name: &str) -> Option<Self> {
                match name {
                    $( $( $name => Some(Self::$recorded), )+ )+
                    _ => None,
                }
            }
        }
    };
}

codes! {
    0x0010 => {
        BaseConflictRunBroken => "BaseConflict:RunBroken",
        BaseConflictGapBroken => "BaseConflict:GapBroken",
        BaseConflictAmbiguousSlide => "BaseConflict:AmbiguousSlide",
        BaseConflictMovedToTrash => "BaseConflict:MovedToTrash",
    }
    0x0011 => {
        BaseNotRepresentable => "BaseNotRepresentable",
    }
    0x0012 => {
        NodeNotInBase => "NodeNotInBase",
        TargetTrashed => "TargetTrashed",
        TargetUnplaced => "TargetUnplaced",
        NodeChangedName => "NodeChanged:name",
        NodeChangedParent => "NodeChanged:parent",
        NodeNotPlacedNode => "NodeNotPlaced:node",
        NodeNotPlacedParent => "NodeNotPlaced:parent",
        NodeNotPlacedDst => "NodeNotPlaced:dst",
        NotADirectoryTargetParent => "NotADirectoryTarget:parent",
        NotADirectoryTargetDst => "NotADirectoryTarget:dst",
        NotTrashedInBase => "NotTrashedInBase",
        DescendantsChanged => "DescendantsChanged",
        NameExists => "NameExists",
        WouldCreateCycle => "WouldCreateCycle",
    }
    0x0013 => {
        SigningRefusedRevoked => "SigningRefused:Revoked",
        SigningRefusedLeaseExpired => "SigningRefused:LeaseExpired",
        SigningRefusedNoGrant => "SigningRefused:NoGrant",
        AliasNotAuthorizedRevoked => "AliasNotAuthorized:Revoked",
        AliasNotAuthorizedLeaseExpired => "AliasNotAuthorized:LeaseExpired",
        AliasNotAuthorizedNoGrant => "AliasNotAuthorized:NoGrant",
    }
    0x0000 => {
        DependsOnRejectedRequest => "DependsOnRejectedRequest",
        UnknownBase => "UnknownBase",
        AliasChanged => "AliasChanged",
        // B5 frame-level copy refusals and static op rejections.
        MalformedFraming => "Malformed{framing}",
        MalformedRules => "Malformed{rules}",
        MalformedSize => "Malformed{size}",
        MalformedTrailing => "Malformed{trailing}",
        MalformedCombination => "Malformed{combination}",
        MalformedDeps => "Malformed{deps}",
        MalformedUndoTarget => "Malformed{undo-target}",
        MalformedAnchorName => "Malformed{anchor-name}",
        MalformedAuthors => "Malformed{authors}",
        MalformedScope => "Malformed{scope}",
        MalformedCaps => "Malformed{caps}",
        MalformedGrantee => "Malformed{grantee}",
        MalformedRepo => "Malformed{repo}",
        MalformedTarget => "Malformed{target}",
        MalformedBranch => "Malformed{branch}",
        MalformedSigner => "Malformed{signer}",
        MalformedAuthor => "Malformed{author}",
        MalformedGrant => "Malformed{grant}",
        MalformedIntent => "Malformed{intent}",
        MalformedParents => "Malformed{parents}",
        MalformedAuthDeps => "Malformed{auth_deps}",
        MalformedPayload => "Malformed{payload}",
        MalformedPos => "Malformed{pos}",
        MalformedText => "Malformed{text}",
        MalformedLen => "Malformed{len}",
        MalformedChild => "Malformed{child}",
        MalformedNodeKind => "Malformed{node-kind}",
        MalformedNewParent => "Malformed{new_parent}",
        MalformedName => "Malformed{name}",
        MalformedTargetAuthor => "Malformed{target_author}",
        MalformedTargetIntent => "Malformed{target_intent}",
        MalformedTargets => "Malformed{targets}",
        MalformedMessage => "Malformed{message}",
        MalformedFrontier => "Malformed{frontier}",
        MalformedActorKind => "Malformed{actor-kind}",
        MalformedLabel => "Malformed{label}",
        MalformedMain => "Malformed{main}",
        MalformedProposals => "Malformed{proposals}",
        MalformedLeaseTerm => "Malformed{lease_term}",
        MalformedEnrolment => "Malformed{enrolment}",
        MalformedReason => "Malformed{reason}",
        UnsupportedRules => "UnsupportedRules",
        ReservedKind => "ReservedKind",
        InvalidRevert => "InvalidRevert",
        EmptyOperation => "EmptyOperation",
        InvalidName => "InvalidName",
        ReservedNode => "ReservedNode",
        WrongRepository => "WrongRepository",
        BadSignature => "BadSignature",
        // B5 stateful op rejections and holds.
        DependsOnRejected => "DependsOnRejected",
        RulesVersionRegression => "RulesVersionRegression",
        WrongParentDag => "WrongParentDag",
        BranchViolation => "BranchViolation",
        UnknownDocument => "UnknownDocument",
        InvalidRevocation => "InvalidRevocation",
        InvalidAnchorNotInPast => "InvalidAnchor:NotInPast",
        InvalidAnchorNotAntichain => "InvalidAnchor:NotAntichain",
        InvalidAnchorNotVisible => "InvalidAnchor:NotVisible",
        UnauthorizedRootOnly => "Unauthorized:RootOnly",
        UnauthorizedRootCannotWrite => "Unauthorized:RootCannotWrite",
        UnauthorizedGrantNotInPast => "Unauthorized:GrantNotInPast",
        UnauthorizedNotAGrant => "Unauthorized:NotAGrant",
        UnauthorizedSignerMismatch => "Unauthorized:SignerMismatch",
        UnauthorizedAuthorNotGranted => "Unauthorized:AuthorNotGranted",
        UnauthorizedBranchNotGranted => "Unauthorized:BranchNotGranted",
        UnauthorizedCapabilityNotGranted => "Unauthorized:CapabilityNotGranted",
        UnauthorizedRevoked => "Unauthorized:Revoked",
        OutOfRange => "OutOfRange",
        EmptyUndo => "EmptyUndo",
        UnknownNode => "UnknownNode",
        NotADirectory => "NotADirectory",
        DependsOnHeld => "DependsOnHeld",
        CapacityExceeded => "CapacityExceeded",
        // One `doc.edit` plans too many ops (D137).
        TooManyChanges => "TooManyChanges",
    }
    unrecorded {
        AuthorNotBound,
        CommandNeedsHostSession,
        ClockUnavailable,
        RequestConflict,
        AliasReserved,
        SplicesOutOfOrder,
        InitLedgerNotEmpty,
        NotInitialized,
        UnknownAnchor,
        AnchorBranchMismatch,
        ParseError,
        InvalidRequest,
        MethodNotFound,
        MessageTooLarge,
        InvalidCallId,
        DuplicateCallId,
        HelloRequired,
        IncompatibleClient,
        BindNotAllowed,
        BadSessionProof,
        RequestTooLarge,
        AssemblyLimit,
        UnknownUpload,
        AssemblyBrokenGap => "AssemblyBroken:Gap",
        AssemblyBrokenPartChanged => "AssemblyBroken:PartChanged",
        AssemblyBrokenIdentityChanged => "AssemblyBroken:IdentityChanged",
        AssemblyBrokenPartTooLarge => "AssemblyBroken:PartTooLarge",
        AssemblyBrokenInvalidBase64 => "AssemblyBroken:InvalidBase64",
        AssemblyBrokenIncomplete => "AssemblyBroken:Incomplete",
        CreatingKeyMismatch,
        DigestMismatch,
        RepositoryMismatch,
        SignRefused,
        DeviceKeyUnavailable,
        BuilderDefect,
        SnapshotTooLarge,
        CursorInvalidScopeMismatch => "CursorInvalid:ScopeMismatch",
        CursorInvalidNewGeneration => "CursorInvalid:NewGeneration",
        CursorInvalidPrefixMismatch => "CursorInvalid:PrefixMismatch",
        CursorInvalidEvicted => "CursorInvalid:Evicted",
        CursorInvalidAheadOfHead => "CursorInvalid:AheadOfHead",
        CursorInvalidStateMismatch => "CursorInvalid:StateMismatch",
        InvalidAck,
        PageCursorInvalidFrontierUnknown => "PageCursorInvalid:FrontierUnknown",
        PageCursorInvalidAliasesChanged => "PageCursorInvalid:AliasesChanged",
        PageCursorInvalidReceiptChanged => "PageCursorInvalid:ReceiptChanged",
        PageCursorInvalidWaitingExpired => "PageCursorInvalid:WaitingExpired",
        FrontierRefExpired,
        FrontierTooWide,
        InvalidPath,
        PathNotFound,
        PathNotADirectory,
        AmbiguousPath,
        ResourceExhaustedVersions => "ResourceExhausted:Versions",
        ResourceExhaustedSubscriptions => "ResourceExhausted:Subscriptions",
        StoreCorrupt,
        StoreIo,
        CounterOverflow,
        StoreStopped,
        StoreMissing,
        StoreLocked,
        DeviceLocked,
        DeviceBusy,
        FolderStopping,
        RepeatedCrash,
        OpenFailed,
        LocksUnsupported,
        PinMismatch,
        LimitsLowered,
        DerivedMissing,
        SchemaUnsupported,
        EndpointRefused,
        // Local folder outcomes never add a request or a receipt tag.
        FolderCorrupt,
        FolderVersionUnsupported,
        FolderBoundElsewhere,
        FolderUnsupported,
        FolderHalted,
        FolderInUse,
        FolderAlreadyAttached,
        FolderRestored,
        FolderIo,
        LowSpace,
        FolderAuthorMissing,
        OldFilesFull,
        PathBlocked,
        NotUtf8,
        FileTooLarge,
        KeptFull,
        Ignored,
        HardLinked,
        WatcherFailed,
        NoFolder,
        NeedsConfirmation,
    }
}

/// The field-bounds reason carried in the detail of an InvalidParams error.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum InvalidParamsReason {
    /// The command names ROOT or TRASH as the node to change.
    ReservedNode,
    /// The name breaks the rules of its field.
    InvalidName,
    /// The anchor's message exceeds its byte limit.
    MessageTooLong,
}

impl InvalidParamsReason {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        [Self::ReservedNode, Self::InvalidName, Self::MessageTooLong]
            .into_iter()
            .find(|r| r.name() == name)
    }

    /// The reason name carried in the detail.
    pub const fn name(self) -> &'static str {
        match self {
            Self::ReservedNode => "ReservedNode",
            Self::InvalidName => "InvalidName",
            Self::MessageTooLong => "MessageTooLong",
        }
    }
}

impl Code {
    /// The sub-code in the code string, if any.
    pub fn sub_code(self) -> Option<&'static str> {
        let name = self.name();
        if let Some((_, sub)) = name.split_once(':') {
            return Some(sub);
        }
        name.split_once('{')
            .and_then(|(_, sub)| sub.strip_suffix('}'))
    }

    /// Whether this outcome can be recorded in a request receipt.
    ///
    /// The flag is per code, not per context: S2 §8 also answers some
    /// recordable codes outside a receipt (`UnknownBase` as a read error,
    /// `BaseNotRepresentable` as a CLI refusal), where nothing is recorded.
    pub const fn is_recorded(self) -> bool {
        self.detail_tag().is_some()
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}
