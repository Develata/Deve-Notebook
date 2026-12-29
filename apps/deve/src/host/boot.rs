use super::{
    Config, Env, Point, RunError,
    instance::Open,
    log::{Event, Log},
    serve, signals,
    stream::MIN_WINDOW_BYTES,
};
use crate::device::DeviceKey;
use deve_ledger::store::{ErrorClass, StoreError};
use deve_local::{
    endpoint::{self, Refusal, SocketName},
    key_file::{Directory, uid},
};
use deve_model::{
    SignerKey,
    code::Code,
    json::{Encode, Outgoing},
    wire::*,
};
use deve_protocol::{limits::HostLimits, server::Admission};
use std::{
    io::{self, Write},
    os::unix::fs::MetadataExt,
    sync::Arc,
    time::Instant,
};
use tokio::{net::UnixListener, task::LocalSet};

pub(super) struct Pipe(pub Option<Box<dyn Write + Send>>);
impl Pipe {
    pub fn send(&mut self, event: PipeEvent) {
        if let Some(pipe) = &mut self.0 {
            let _ = writeln!(pipe, "{}", PipeLine { event }.to_json()).and_then(|()| pipe.flush());
        }
    }
}

pub(super) fn failure(code: Code) -> StartFailure {
    StartFailure::new(code)
}

// No arbitrary error payloads (in particular no file or wire contents).
fn local_failure(step: &str, cause: impl std::fmt::Display) -> RunError {
    RunError::Start {
        failure: failure(Code::StoreIo),
        cause: Some(format!("{step}: {cause}")),
    }
}

/// The smallest `message_bytes` a host accepts. The widest reply the engine
/// thread sends is a receipt with 1,024 inline ops and a 64 KiB detail, 176,094
/// bytes under a 128-byte call ID (`ipc_call_id_receipt_size`); a reply that
/// does not fit would end the engine thread, so no legal configuration may allow it.
const MIN_MESSAGE_BYTES: u32 = 256 * 1024;

/// The longest message that brings one whole part of a write: under a call ID of 128 bytes,
/// and with every number at its widest.
fn part_message_bytes(part_bytes: u32) -> u64 {
    let part = Call::WritePart(WritePart {
        upload_id: u32::MAX,
        creating_key: SignerKey([0; 32]),
        request_id: [0; 16],
        digest: [0; 32],
        index: u32::MAX,
        data: PartData::new(""),
    });
    let envelope = Outgoing::Call(&"0".repeat(128), &part).encoded_len();
    envelope as u64 + 4 * u64::from(part_bytes).div_ceil(3)
}

/// Refuse limits under which this host could not keep what it says. A client relies on
/// them, and does not check one against the other.
fn check_limits(limits: &HostLimits) -> Result<(), RunError> {
    let wire = &limits.wire;
    if wire.message_bytes < MIN_MESSAGE_BYTES {
        return Err(local_failure(
            "limits",
            format_args!(
                "message_bytes {} is below the {MIN_MESSAGE_BYTES} a receipt needs",
                wire.message_bytes
            ),
        ));
    }
    if wire.request_bytes < wire.message_bytes {
        return Err(local_failure(
            "limits",
            format_args!(
                "request_bytes {} is below message_bytes {}: a request in one message could \
                 be over it",
                wire.request_bytes, wire.message_bytes
            ),
        ));
    }
    let part = part_message_bytes(wire.part_bytes);
    if part > wire.message_bytes.into() {
        return Err(local_failure(
            "limits",
            format_args!(
                "a part of part_bytes {} takes a message of {part} bytes, over message_bytes {}",
                wire.part_bytes, wire.message_bytes
            ),
        ));
    }
    let (least, most) = (limits.wire.window_min_bytes, limits.window_max_bytes);
    if least < MIN_WINDOW_BYTES || most < least {
        return Err(local_failure(
            "limits",
            format_args!(
                "windows of {least} to {most} bytes: the least must be at least the \
                 {MIN_WINDOW_BYTES} one push needs and no more than the most"
            ),
        ));
    }
    Ok(())
}

pub(super) fn io_failure(step: &str, e: io::Error) -> RunError {
    match e.raw_os_error() {
        Some(errno) => local_failure(step, format_args!("{:?} (errno {errno})", e.kind())),
        None => local_failure(step, format_args!("{:?}", e.kind())),
    }
}

pub(super) fn store_failure(e: StoreError) -> StartFailure {
    use StoreError::*;
    match e.class() {
        ErrorClass::Corrupt => return failure(Code::StoreCorrupt),
        ErrorClass::CounterOverflow => return failure(Code::CounterOverflow),
        ErrorClass::Other => {}
    }
    failure(match e {
        FolderRefused(_) => Code::BuilderDefect,
        FolderCorrupt(_) => Code::FolderCorrupt,
        FolderVersionUnsupported(found) => {
            let mut error = failure(Code::FolderVersionUnsupported);
            error.detail.found = Some(found.into());
            return error;
        }
        StoreMissing => Code::StoreMissing,
        StoreLocked => Code::StoreLocked,
        LocksUnsupported(_) => Code::LocksUnsupported,
        DerivedMissing => Code::DerivedMissing,
        SchemaUnsupported(found) => {
            let mut error = failure(Code::SchemaUnsupported);
            error.detail.found = Some(found);
            return error;
        }
        PinMismatch => Code::PinMismatch,
        // A descriptor that cannot bind the repository of this start.
        Descriptor(_) => Code::StoreCorrupt,
        LimitsLowered => Code::LimitsLowered,
        // No start code for a bad decoder configuration, stopped handle,
        // batch or feature-only faults. Never invent a stored schema number.
        NoDecoder(_) | StoreStopped | BatchTooLarge | Io(_) | Redb(_) | Commit(_) => Code::StoreIo,
        #[allow(unreachable_patterns)]
        _ => Code::StoreIo,
    })
}

pub(super) fn run(mut config: Config, env: Env, pipe: &mut Pipe) -> Result<(), RunError> {
    let start = Instant::now();
    let hooks = &env.hooks;
    hooks.reached(Point::Arguments);
    let runtime_dir = match &config.runtime_dir {
        Some(path) => path.clone(),
        None => endpoint::ensure_default().map_err(StartFailure::from)?,
    };
    let dir = Arc::new(endpoint::check(&runtime_dir, uid()).map_err(StartFailure::from)?);
    check_limits(&config.limits)?;
    config.limits.whole_text = super::WHOLE_TEXT;
    let admission =
        Admission::new(config.limits.clone()).map_err(|e| local_failure("Admission::new", e))?;
    let mut first = config.initial.take();
    if let Some(r) = &mut first {
        r.store = r.store.canonicalize().map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                RunError::from(failure(Code::StoreMissing))
            } else {
                io_failure("store canonicalize", e)
            }
        })?;
    }
    hooks.reached(Point::Device);
    let key_error = |e: crate::device::DeviceKeyError| RunError::Start {
        failure: failure(Code::DeviceKeyUnavailable),
        cause: Some(format!("DeviceKey::open: {e}")),
    };
    let lock = Directory::open_private(&config.device_dir)
        .map_err(|e| key_error(crate::device::directory_error(e)))?;
    // The directory lock elects a listener only. Every open still has to
    // obtain redb's own lock. The descriptor is close-on-exec.
    lock.file().try_lock().map_err(|error| {
        failure(match error {
            std::fs::TryLockError::WouldBlock => Code::DeviceLocked,
            std::fs::TryLockError::Error(_) => Code::LocksUnsupported,
        })
    })?;
    let name = SocketName::of(&lock).map_err(|e| io_failure("device identity", e))?;
    let path = dir.socket_path(&name).map_err(StartFailure::from)?;
    let device = DeviceKey::open_in(&lock).map_err(key_error)?;
    let (stop, _waiter) = signals::start(env.stop).map_err(|e| io_failure("signals::start", e))?;
    let process_log = Log::process(&dir, &name)
        .map_err(|e| StartFailure::from(Refusal::io(&path.with_extension("process.log"), e)))?;
    if first.is_some() {
        pipe.send(PipeEvent::Opening);
    }
    let budgets = super::size::Budgets::new(&config).map_err(|e| io_failure("versions", e))?;
    let mut open = Open {
        budgets,
        config,
        device,
        dir: dir.clone(),
        clock: env.clock.into(),
        options: env.options,
        hooks: hooks.clone(),
        anchor_clock: env.anchor_clock,
        #[cfg(feature = "testkit")]
        wrap_signer: env.wrap_signer,
        #[cfg(feature = "testkit")]
        tune_engine: env.tune_engine,
        #[cfg(feature = "testkit")]
        scope: env.engine_scope,
        #[cfg(feature = "testkit")]
        opening_scope: env.opening_scope,
    };
    let pools = super::sync::resources::Pools::new(&open.config, admission);
    let first_path = first.as_ref().map(|r| r.store.clone());
    let instance = first
        .map(|r| env.runtime.block_on(open.next().start(r, pools.clone())))
        .transpose()?;
    let log = instance
        .as_ref()
        .map_or_else(|| process_log.clone(), |i| i.log.clone());
    let remove = |meta: Option<&std::fs::Metadata>| match meta {
        Some(meta) => crate::endpoint::remove_if_same(&path, meta.dev(), meta.ino()),
        None => Ok(false),
    };
    let publish = || -> Result<_, Refusal> {
        hooks.reached(Point::BeforePublish);
        let checked = endpoint::check(&runtime_dir, uid())?;
        if !checked.same_as(&dir)? {
            return Err(Refusal::io(
                &runtime_dir,
                io::Error::from_raw_os_error(libc::ESTALE),
            ));
        }
        let (listener, meta) = match env.listener {
            Some(listener) => (listener, None),
            None => {
                let (listener, meta) =
                    crate::endpoint::publish_tracked(&checked, &name, env.before_unlink)?;
                (listener, Some(meta))
            }
        };
        let _entered = env.runtime.enter();
        match listener
            .set_nonblocking(true)
            .and_then(|()| UnixListener::from_std(listener))
        {
            Ok(listener) => Ok((listener, meta)),
            Err(e) => {
                remove(meta.as_ref())?;
                Err(Refusal::io(&path, e))
            }
        }
    };
    let (listener, meta) = match publish() {
        Ok(pair) => pair,
        Err(e) => {
            log.event(Event::PublishFailed);
            if let Some(instance) = instance {
                let _ = instance.worker.shutdown();
            }
            return Err(StartFailure::from(e).into());
        }
    };
    drop(dir);
    hooks.reached(Point::Published);
    if let Err(error) = hooks.before_ready() {
        drop(listener);
        let _ = remove(meta.as_ref());
        if let Some(instance) = instance {
            let _ = instance.worker.shutdown();
        }
        return Err(io_failure("before ready", error));
    }
    let mut server = serve::Process {
        open,
        instances: first_path.zip(instance).into_iter().collect(),
        _lock: lock,
        process_log,
        pools,
        peer_uid: env.peer_uid,
        challenge: {
            #[cfg(feature = "testkit")]
            let challenge = env.challenge;
            #[cfg(not(feature = "testkit"))]
            let challenge = super::os_challenge;
            challenge
        },
        stop,
    };
    let served = LocalSet::new().block_on(&env.runtime, async {
        log.event(Event::Ready);
        log.memory(&server.open.config);
        pipe.send(PipeEvent::Ready);
        pipe.0.take();
        hooks.reached(Point::Ready);
        server.run(listener).await
    });
    let removed = remove(meta.as_ref());
    if matches!(removed, Ok(true)) {
        hooks.reached(Point::SocketRemoved);
    }
    let mut closed = Ok(());
    for instance in server.instances.into_values() {
        match instance.worker.shutdown() {
            Ok(()) => instance
                .log
                .event(Event::Closed(start.elapsed().as_millis())),
            Err(error) if closed.is_ok() => closed = Err(error),
            Err(_) => (),
        }
    }
    hooks.reached(Point::Closed);
    closed?;
    removed?;
    Ok(served?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request in one message is within the request's limit, and a full part fits one
    /// message: a client has nothing to check.
    #[test]
    fn a_request_fits_however_it_is_sent() {
        let cause = |message, request, part| {
            let mut limits = HostLimits::default();
            (limits.wire.message_bytes, limits.wire.request_bytes) = (message, request);
            limits.wire.part_bytes = part;
            match check_limits(&limits) {
                Ok(()) => String::new(),
                Err(RunError::Start {
                    cause: Some(cause), ..
                }) => cause,
                Err(error) => panic!("{error}"),
            }
        };
        const M: u32 = MIN_MESSAGE_BYTES;
        assert_eq!(cause(M, M, M / 2), "");
        assert!(cause(M, M - 1, M / 2).starts_with("limits: request_bytes"));
        // The widest part, by the message that a client would send.
        let sent = |part: u32| {
            let data = "A".repeat(4 * part.div_ceil(3) as usize);
            let part = Call::WritePart(WritePart {
                upload_id: u32::MAX,
                creating_key: SignerKey([0xff; 32]),
                request_id: [0xff; 16],
                digest: [0xff; 32],
                index: u32::MAX,
                data: PartData::new(&data),
            });
            Outgoing::Call(&"9".repeat(128), &part).to_json().len()
        };
        let widest = (M / 2..M).take_while(|&part| cause(M, M, part).is_empty());
        let widest = widest.last().unwrap();
        assert!(sent(widest) <= M as usize && sent(widest + 1) > M as usize);
        assert!(cause(M, M, widest + 1).starts_with("limits: a part"));
    }

    #[test]
    fn message_limit_must_hold_the_widest_receipt() {
        let with = |message_bytes| {
            let mut limits = HostLimits::default();
            limits.wire.message_bytes = message_bytes;
            limits.wire.part_bytes = 1024;
            check_limits(&limits)
        };
        assert!(with(HostLimits::default().wire.message_bytes).is_ok());
        assert!(with(MIN_MESSAGE_BYTES).is_ok());
        let Err(RunError::Start {
            failure: report,
            cause: Some(cause),
        }) = with(MIN_MESSAGE_BYTES - 1)
        else {
            panic!("a message limit below the widest receipt was accepted")
        };
        assert_eq!(report, failure(Code::StoreIo));
        assert!(cause.starts_with("limits: message_bytes"), "{cause}");
    }

    #[test]
    fn windows_must_hold_one_push_and_be_ordered() {
        let with = |least, most| {
            let mut limits = HostLimits::default();
            limits.wire.window_min_bytes = least;
            limits.window_max_bytes = most;
            check_limits(&limits)
        };
        assert!(with(MIN_WINDOW_BYTES, MIN_WINDOW_BYTES).is_ok());
        for (least, most) in [
            (MIN_WINDOW_BYTES - 1, MIN_WINDOW_BYTES),
            (MIN_WINDOW_BYTES + 1, MIN_WINDOW_BYTES),
        ] {
            let Err(RunError::Start {
                cause: Some(cause), ..
            }) = with(least, most)
            else {
                panic!("windows of {least} to {most} bytes were accepted")
            };
            assert!(cause.starts_with("limits: windows"), "{cause}");
        }
    }

    #[test]
    fn local_io_causes_are_not_wire_details() {
        for step in ["SocketName::new", "signals::start", "Worker::start"] {
            let error = io_failure(step, io::Error::from_raw_os_error(libc::EAGAIN));
            let RunError::Start {
                failure: report,
                cause: Some(cause),
            } = error
            else {
                panic!("missing local diagnostic")
            };
            assert_eq!(report, failure(Code::StoreIo));
            assert_eq!(
                cause,
                format!("{step}: WouldBlock (errno {})", libc::EAGAIN)
            );
        }
    }
}
