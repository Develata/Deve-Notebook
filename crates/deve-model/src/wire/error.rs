//! Refusals, their details and their effects.

use super::*;

object! { InvalidRequestDetail {
    reason: InvalidRequestReason,
} }

variants! { InvalidRequestReason {
    Binary => "Binary",
    Batch => "Batch",
    NotObject => "NotObject",
    Duplicate => "Duplicate",
    Unknown => "Unknown",
    Version => "Version",
    Method => "Method",
    HelloRepeated => "HelloRepeated",
} }

object! { InvalidParamsDetail<'a> {
    field: Text<'a>,
    rule: ParamRule,
} }

object! { SpliceIndex {
    index: u32,
} }

object! { ByteLimit {
    limit: u32,
} }

object! { HeadLimit {
    limit: u32,
} }

object! { IncompatibleDetail {
    reason: IncompatibleReason,
} }

variants! { IncompatibleReason {
    Version(SupportedVersions) => "version",
    Capability(MissingCapability) => "capability",
} }

object! { SupportedVersions {
    supported: Vec<u32>,
} }

object! { MissingCapability {
    index: u32,
} }

object! { BindDetail {
    reason: BindReason,
} }

variants! { BindReason {
    AlreadySent => "AlreadySent",
    AfterWrite => "AfterWrite",
    RootKey => "RootKey",
} }

object! { AssemblyLimitDetail {
    limit: AssemblyLimitKind,
} }

variants! { AssemblyLimitKind {
    Connection => "Connection",
    Host => "Host",
} }

object! { SessionKey {
    session_key: SignerKey,
} }

object! { ComputedDigest {
    computed: Digest,
} }

object! { HostRepo {
    repo: RepoId,
} }

object! { LastSent {
    sent: u64,
} }

object! { AnchorBranch {
    branch: BranchId,
} }

object! { PathPosition {
    component: u32,
} }

object! { PathFailure {
    version: Version,
    parent: NodeId,
    component: u32,
} }

object! { AmbiguousDetail<'a> {
    branch: BranchId,
    version: Version,
    parent: NodeId,
    component: u32,
    name: Text<'a> => |r, _| decode::bounded_text(r, 1, crate::request::MAX_NAME_LEN),
    candidates: Vec<Candidate>,
    next: Option<Token>,
} }

object! { Candidate {
    id: NodeId,
    kind: NodeKind,
} }

object! { FatalDetail {
    outcome: Option<FatalOutcome>,
} }

variants! { FatalOutcome {
    Unknown => "unknown",
} }

object! { StopCause {
    cause: ErrorCode => fatal_code,
} }

use crate::code::InvalidParamsReason;

macro_rules! rules {
    ($($rule:ident),*) => {
        /// The failed JSON, argument or binary-request rule.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum ParamRule {
            $(#[doc = stringify!($rule)] $rule,)*
            /// A P5-0 field bound.
            Field(InvalidParamsReason),
        }
        impl ParamRule {
            /// Stable spelling in InvalidParams.detail.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$rule => stringify!($rule),)*Self::Field(reason) => reason.name() }
            }
        }
        impl Decode<'_> for ParamRule {
            fn decode(raw: Raw<'_>, opt: Options) -> Result<Self> {
                let name = Text::decode(raw, opt)?;
                match name.as_ref() {
                    $(stringify!($rule) => Ok(Self::$rule),)*
                    _ => InvalidParamsReason::from_name(&name)
                        .map(Self::Field).ok_or_else(|| Self::Variant.into()),
                }
            }
        }
    }
}
rules!(
    Unknown,
    Duplicate,
    Missing,
    Null,
    Type,
    Surrogate,
    Integer,
    Hex,
    Base64,
    Variant,
    Order,
    Length,
    Value,
    Utf8,
    Trailing,
    Token,
    Mismatch,
    NoSuchPage,
    Unsupported
);

impl Encode for ParamRule {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        self.name().write_json(out)
    }
}

/// Connection state after answering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Connection {
    /// Keep the connection.
    Same,
    /// Close after any remaining answers.
    Closed,
}
/// Effect on the connection's assembly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Assembly {
    /// Keep the assembly.
    Same,
    /// Discard it.
    Gone,
    /// Discard only at a write.finish that found the assembly.
    WriteFinish,
    /// Discard at either kind of finish that found it.
    Finish,
}
/// Allowed carriers and state transitions in the wire error table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Disposition {
    /// JSON-RPC number when carried as an error.
    pub number: Option<i32>,
    /// May appear in stream.reset.
    pub reset: bool,
    /// WebSocket Close code when carried as a Close reason.
    pub close: Option<u16>,
    /// State after answering.
    pub connection: Connection,
    /// Lifetime of an open upload.
    pub assembly: Assembly,
}

macro_rules! errors {
    ($($code:ident $(($detail:ty))? => ($number:expr, $reset:expr, $close:expr, $conn:ident, $assembly:ident),)*) => {
        /// Code in an error, a reset or a Close reason.
        #[derive(Debug, Clone, Copy, Eq, PartialEq, Hash)]
        pub enum ErrorCode { $(#[doc = stringify!($code)] $code,)* }

        /// A JSON-RPC refusal with exactly the detail type of its code.
        #[derive(Debug, Clone, Eq, PartialEq)]
        pub enum Error<'a> {
            $($(#[doc = stringify!($code)] $code($detail),)?)*
        }

        impl ErrorCode {
            /// Stable S2 spelling.
            pub const fn name(self) -> &'static str {
                match self { $(Self::$code => errors!(@name $code),)* }
            }
            /// Includes reset-only and close-only codes.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $(s if s == Self::$code.name() => Some(Self::$code),)*
                    _ => None,
                }
            }
            /// Carrier and effects for this code.
            pub const fn disposition(self) -> Disposition {
                match self {
                    $(Self::$code => Disposition { number: $number, reset: $reset, close: $close,
                        connection: Connection::$conn, assembly: Assembly::$assembly },)*
                }
            }
        }
        impl<'a> Error<'a> {
            /// Code shared by message and data.
            pub const fn code(&self) -> ErrorCode {
                match self { $($(Self::$code(errors!(@ignore $detail)) => ErrorCode::$code,)?) * }
            }
            fn detail(&self) -> &dyn Encode {
                match self { $($(Self::$code(errors!(@bind v $detail)) => v,)?) * }
            }
            fn read(code: ErrorCode, raw: Raw<'a>, options: Options) -> Result<Self> {
                match code {
                    $($(ErrorCode::$code => Ok(Self::$code(<$detail>::decode(raw, options)?)),)?)*
                    _ => Err(ParamRule::Value.into())
                }
            }
        }
    };
    (@name InvalidParams) => { crate::code::INVALID_PARAMS};
    (@name $code:ident) => {Code::$code.name() };
    (@ignore $ty:ty) => {_};
    (@bind $v:ident $ty:ty) => { $v };
}

// Detail (only for JSON-RPC), number, reset, Close reason, connection, assembly.
errors! {
    ParseError(Empty) => (Some(-32700), false, None, Same, Same),
    InvalidRequest(InvalidRequestDetail) => (Some(-32600), false, None, Same, Same),
    MethodNotFound(Empty) => (Some(-32601), false, None, Same, WriteFinish),
    InvalidParams(InvalidParamsDetail<'a>) => (Some(-32602), false, None, Same, Finish),
    SplicesOutOfOrder(SpliceIndex) => (Some(-32602), false, None, Same, WriteFinish),
    AliasReserved(Empty) => (Some(-32602), false, None, Same, WriteFinish),
    MessageTooLarge(ByteLimit) => (Some(-32000), false, Some(1009), Closed, Gone),
    InvalidCallId => (None, false, Some(1008), Closed, Gone),
    DuplicateCallId => (None, false, Some(1008), Closed, Gone),
    OpenFailed(StartFailure) => (Some(-32000), false, Some(1011), Closed, Gone),
    HelloRequired(Empty) => (Some(-32000), false, None, Same, Same),
    IncompatibleClient(IncompatibleDetail) => (Some(-32000), false, Some(1008), Closed, Gone),
    BindNotAllowed(BindDetail) => (Some(-32000), false, None, Same, Same),
    BadSessionProof(Empty) => (Some(-32000), false, Some(1008), Closed, Gone),
    RequestTooLarge(ByteLimit) => (Some(-32000), false, None, Same, Same),
    AssemblyLimit(AssemblyLimitDetail) => (Some(-32000), false, None, Same, Same),
    UnknownUpload(Empty) => (Some(-32000), false, None, Same, Same),
    AssemblyBrokenGap(Empty) => (Some(-32000), false, None, Same, Gone),
    AssemblyBrokenPartChanged(Empty) => (Some(-32000), false, None, Same, Gone),
    AssemblyBrokenIdentityChanged(Empty) => (Some(-32000), false, None, Same, Gone),
    AssemblyBrokenPartTooLarge(Empty) => (Some(-32000), false, None, Same, Gone),
    AssemblyBrokenInvalidBase64(Empty) => (Some(-32000), false, None, Same, Gone),
    AssemblyBrokenIncomplete(Empty) => (Some(-32000), false, None, Same, Gone),
    CreatingKeyMismatch(SessionKey) => (Some(-32000), false, None, Same, Same),
    DigestMismatch(ComputedDigest) => (Some(-32000), false, None, Same, Finish),
    RepositoryMismatch(HostRepo) => (Some(-32000), false, None, Same, WriteFinish),
    RequestConflict(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    NotInitialized(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    InitLedgerNotEmpty(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    CommandNeedsHostSession(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    AuthorNotBound(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    ClockUnavailable(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    SignRefused(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    DeviceKeyUnavailable(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    BuilderDefect(Empty) => (Some(-32000), false, None, Same, WriteFinish),
    SnapshotTooLarge => (None, true, None, Same, Same),
    CursorInvalidScopeMismatch(Empty) => (Some(-32000), false, None, Same, Same),
    CursorInvalidNewGeneration(Empty) => (Some(-32000), false, None, Same, Same),
    CursorInvalidPrefixMismatch(Empty) => (Some(-32000), false, None, Same, Same),
    CursorInvalidEvicted(Empty) => (Some(-32000), true, None, Same, Same),
    CursorInvalidAheadOfHead(Empty) => (Some(-32000), false, None, Same, Same),
    CursorInvalidStateMismatch(Empty) => (Some(-32000), false, None, Same, Same),
    InvalidAck(LastSent) => (Some(-32000), false, None, Same, Same),
    PageCursorInvalidFrontierUnknown(Empty) => (Some(-32000), false, None, Same, Same),
    PageCursorInvalidAliasesChanged(Empty) => (Some(-32000), false, None, Same, Same),
    PageCursorInvalidReceiptChanged(Empty) => (Some(-32000), false, None, Same, Same),
    PageCursorInvalidWaitingExpired(Empty) => (Some(-32000), false, None, Same, Same),
    FrontierRefExpired(Empty) => (Some(-32000), false, None, Same, Same),
    FrontierTooWide(HeadLimit) => (Some(-32000), false, None, Same, Same),
    UnknownBase(Empty) => (Some(-32000), false, None, Same, Same),
    UnknownAnchor(Empty) => (Some(-32000), false, None, Same, Same),
    AnchorBranchMismatch(AnchorBranch) => (Some(-32000), false, None, Same, Same),
    InvalidPath(PathPosition) => (Some(-32000), false, None, Same, Same),
    PathNotFound(Box<PathFailure>) => (Some(-32000), false, None, Same, Same),
    PathNotADirectory(Box<PathFailure>) => (Some(-32000), false, None, Same, Same),
    AmbiguousPath(Box<AmbiguousDetail<'a>>) => (Some(-32000), false, None, Same, Same),
    ResourceExhaustedVersions(Empty) => (Some(-32000), true, None, Same, Same),
    ResourceExhaustedSubscriptions(Empty) => (Some(-32000), false, None, Same, Same),
    FolderCorrupt(Empty) => (Some(-32000), false, None, Same, Same),
    FolderVersionUnsupported(Empty) => (Some(-32000), false, None, Same, Same),
    FolderAlreadyAttached(Empty) => (Some(-32000), false, None, Same, Same),
    FolderInUse(Empty) => (Some(-32000), false, None, Same, Same),
    FolderHalted(Empty) => (Some(-32000), false, None, Same, Same),
    FolderRestored(Empty) => (Some(-32000), false, None, Same, Same),
    FolderIo(FolderIssue) => (Some(-32000), false, None, Same, Same),
    FolderAuthorMissing(FolderGrant) => (Some(-32000), false, None, Same, Same),
    FolderBoundElsewhere(Empty) => (Some(-32000), false, None, Same, Same),
    FolderUnsupported(FolderTrial) => (Some(-32000), false, None, Same, Same),
    LowSpace(Empty) => (Some(-32000), false, None, Same, Same),
    OldFilesFull(Empty) => (Some(-32000), false, None, Same, Same),
    PathBlocked(Empty) => (Some(-32000), false, None, Same, Same),
    NotUtf8(FolderIssue) => (Some(-32000), false, None, Same, Same),
    FileTooLarge(Empty) => (Some(-32000), false, None, Same, Same),
    KeptFull(Empty) => (Some(-32000), false, None, Same, Same),
    Ignored(Empty) => (Some(-32000), false, None, Same, Same),
    HardLinked(Empty) => (Some(-32000), false, None, Same, Same),
    WatcherFailed(Empty) => (Some(-32000), false, None, Same, Same),
    BaseNotRepresentable(Empty) => (Some(-32000), false, None, Same, Same),
    TooManyChanges(Empty) => (Some(-32000), false, None, Same, Same),
    CapacityExceeded(Empty) => (Some(-32000), false, None, Same, Same),
    NoFolder(Empty) => (Some(-32000), false, None, Same, Same),
    NeedsConfirmation(FolderConfirmation) => (Some(-32000), false, None, Same, Same),
    StoreCorrupt(FatalDetail) => (Some(-32000), false, Some(1011), Closed, Gone),
    StoreIo(FatalDetail) => (Some(-32000), false, Some(1011), Closed, Gone),
    CounterOverflow(FatalDetail) => (Some(-32000), false, Some(1011), Closed, Gone),
    StoreStopped(StopCause) => (Some(-32000), false, None, Closed, Gone),
}

impl Encode for Code {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        self.name().write_json(out)
    }
}
impl Encode for ErrorCode {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        self.name().write_json(out)
    }
}
impl Decode<'_> for ErrorCode {
    fn decode(raw: Raw<'_>, opt: Options) -> Result<Self> {
        Self::from_name(&Text::decode(raw, opt)?).ok_or_else(|| ParamRule::Variant.into())
    }
}
fn fatal_code(raw: Raw<'_>, opt: Options) -> Result<ErrorCode> {
    let code = ErrorCode::decode(raw, opt)?;
    if code.disposition().close != Some(1011) {
        return Err(ParamRule::Value.into());
    }
    Ok(code)
}
impl Encode for Error<'_> {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        struct Data<'a>(&'a Error<'a>);
        impl Encode for Data<'_> {
            fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
                encode::object(out, |o| {
                    o.put("code", &self.0.code())?;
                    o.put("detail", self.0.detail())
                })
            }
        }
        let code = self.code();
        encode::object(out, |o| {
            o.put("code", &code.disposition().number.expect("error carrier"))?;
            o.put("message", &code)?;
            o.put("data", &Data(self))
        })
    }
}
impl<'a> Decode<'a> for Error<'a> {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
        let mut envelope = Object::new(raw)?;
        let number: i32 = envelope.field("code", options)?;
        let message: ErrorCode = envelope.field("message", options)?;
        if message.disposition().number != Some(number) {
            return Err(ParamRule::Value.into());
        }
        let error = envelope.with("data", |v| {
            let mut data = Object::new(v)?;
            if data.field::<ErrorCode>("code", options)? != message {
                return Err(ParamRule::Mismatch.into());
            }
            let e = data.with("detail", |raw| Self::read(message, raw, options))?;
            data.finish()?;
            Ok(e)
        })?;
        envelope.finish()?;
        Ok(error)
    }
}

impl std::fmt::Display for Error<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code().name())
    }
}
impl std::error::Error for Error<'_> {}
