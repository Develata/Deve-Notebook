//! Handshake, binding, repository status and startup.

use super::*;

object! { Hello<'a> {
    version: u32 => protocol_version,
    client: ClientInfo<'a>,
    required_capabilities: TextList,
    repo: RepoId,
    instance: Bytes,
    descriptor: Option<Creation>,
} }

object! { Creation {
    root_key: SignerKey,
    nonce: [u8;16],
} }

object! { HelloResult {
    version: u32 => result_version,
    capabilities: TextList,
    repo: RepoId,
    instance: Bytes,
    host_key: SignerKey,
    author: Option<ActorId>,
    challenge: Bytes32,
    limits: Limits,
} }

object! { ClientInfo<'a> {
    name: Text<'a>,
    version: Text<'a>,
} }

object! { Limits {
    message_bytes: u32,
    request_bytes: u32,
    part_bytes: u32,
    parts: u32,
    assemblies_bytes: u64,
    assembly_ms: u32,
    snapshot_bytes: u64,
    window_min_bytes: u32,
    read_deadline_ms: u32,
} }

object! { SessionBind {
    key: SignerKey,
    signature: Signature,
} }

object! { SessionBindResult {
    key: SignerKey,
    author: Option<ActorId>,
} }

object! { RepoStatusResult {
    repo: RepoId,
    instance: Bytes,
    state: RepoState,
    readable_versions: Vec<u16>,
} }

variants! { RepoState {
    Uninitialized => "uninitialized",
    Initialized => "initialized",
} }

object! { PipeLine {
    event: PipeEvent,
} }

variants! { PipeEvent {
    Opening => "opening",
    Ready => "ready",
    Failed(StartFailure) => "failed",
} }

object! { StartFailure {
    code: Code => start_code,
    detail: StartDetail,
} }

impl StartFailure {
    /// A failure without an endpoint path, OS error or format number.
    pub fn new(code: Code) -> Self {
        Self {
            code,
            detail: StartDetail {
                path: None,
                reason: None,
                errno: None,
                found: None,
            },
        }
    }
}

object! { StartDetail {
    path: Option<Bytes>,
    reason: Option<EndpointReason>,
    errno: Option<u32>,
    found: Option<u32>,
} }

variants! { EndpointReason {
    Missing => "Missing",
    NotADirectory => "NotADirectory",
    Owner => "Owner",
    Mode => "Mode",
    Acl => "Acl",
    TooLong => "TooLong",
    NameInUse => "NameInUse",
    Io => "Io",
} }

fn protocol_version(raw: Raw<'_>, options: Options) -> Result<u32> {
    let v = u32::decode(raw, options)?;
    if v != 1 {
        return Err(Error::IncompatibleClient(IncompatibleDetail {
            reason: IncompatibleReason::Version(SupportedVersions { supported: vec![1] }),
        })
        .into());
    }
    Ok(v)
}
fn result_version(raw: Raw<'_>, options: Options) -> Result<u32> {
    let v = u32::decode(raw, options)?;
    if v != 1 {
        return Err(ParamRule::Value.into());
    }
    Ok(v)
}
fn start_code(raw: Raw<'_>, options: Options) -> Result<Code> {
    use Code::*;
    match Code::unrecorded(&Text::decode(raw, options)?) {
        Some(
            c @ (StoreMissing
            | StoreLocked
            | DeviceLocked
            | DeviceBusy
            | FolderStopping
            | RepeatedCrash
            | LocksUnsupported
            | FolderCorrupt
            | FolderVersionUnsupported
            | BuilderDefect
            | StoreCorrupt
            | StoreIo
            | CounterOverflow
            | PinMismatch
            | LimitsLowered
            | DerivedMissing
            | DeviceKeyUnavailable
            | SchemaUnsupported
            | EndpointRefused),
        ) => Ok(c),
        _ => Err(ParamRule::Value.into()),
    }
}
