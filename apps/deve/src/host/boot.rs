use super::{
    Config, Env, Point, RunError,
    engine::{HostClock, Services, Worker},
    log::{Event, Log},
    serve, signals,
    stream::MIN_WINDOW_BYTES,
};
use crate::{
    device::{DeviceKey, KeyStore},
    endpoint::{self, Refusal, SocketName},
    key_file::uid,
};
use deve_core::Engine;
use deve_ledger::store::{Store, StoreError};
use deve_model::{code::Code, json::Encode, wire::*};
use deve_protocol::{
    limits::HostLimits,
    server::{Admission, Context},
};
use std::{
    io::{self, Write},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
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

fn failure(code: Code) -> StartFailure {
    StartFailure {
        code,
        detail: StartDetail {
            path: None,
            reason: None,
            errno: None,
            found: None,
        },
    }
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

fn check_limits(limits: &HostLimits) -> Result<(), RunError> {
    if limits.wire.message_bytes < MIN_MESSAGE_BYTES {
        return Err(local_failure(
            "limits",
            format_args!(
                "message_bytes {} is below the {MIN_MESSAGE_BYTES} a receipt needs",
                limits.wire.message_bytes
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

fn io_failure(step: &str, e: io::Error) -> RunError {
    match e.raw_os_error() {
        Some(errno) => local_failure(step, format_args!("{:?} (errno {errno})", e.kind())),
        None => local_failure(step, format_args!("{:?}", e.kind())),
    }
}

pub(super) fn store_failure(e: StoreError) -> StartFailure {
    use StoreError::*;
    failure(match e {
        StoreMissing => Code::StoreMissing,
        StoreLocked => Code::StoreLocked,
        LocksUnsupported(_) => Code::LocksUnsupported,
        StoreCorrupt(_) | Descriptor(_) => Code::StoreCorrupt,
        DerivedMissing => Code::DerivedMissing,
        SchemaUnsupported(found) => {
            let mut error = failure(Code::SchemaUnsupported);
            error.detail.found = Some(found);
            return error;
        }
        PinMismatch => Code::PinMismatch,
        LimitsLowered => Code::LimitsLowered,
        CounterOverflow => Code::CounterOverflow,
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
    let dir = endpoint::check(&runtime_dir, uid()).map_err(StartFailure::from)?;
    check_limits(&config.limits)?;
    let admit = |config: &Config| {
        Admission::new(config.limits.clone()).map_err(|e| local_failure("Admission::new", e))
    };
    // Reject invalid budgets before Opening. Only the engine can supply the
    // whole-text setting for the admission shared by sessions.
    admit(&config)?;
    let store_dir = config.store.canonicalize().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            failure(Code::StoreMissing).into()
        } else {
            io_failure("store canonicalize", e)
        }
    })?;
    let name =
        SocketName::new(config.repo, &store_dir).map_err(|e| io_failure("SocketName::new", e))?;
    let path = endpoint::socket_path(dir.path(), &name).map_err(StartFailure::from)?;
    hooks.reached(Point::Device);
    // The wire code stays one value. The variants of DeviceKeyError name only
    // the kind of refusal and an OS error, never key bytes, so the cause that
    // tells a missing file from a loose mode goes to the diagnostics.
    let device = DeviceKey::open(&config.device_dir).map_err(|e| RunError::Start {
        failure: failure(Code::DeviceKeyUnavailable),
        cause: Some(format!("DeviceKey::open: {e}")),
    })?;
    let host_key = device.public_key();

    pipe.send(PipeEvent::Opening);
    hooks.reached(Point::Opening);
    // Only `init` hands the host a descriptor, and only then may it publish a
    // store. `create` checks the descriptor against the pin only when it
    // publishes, and opens an existing store exactly as `open` does, so the
    // binding is checked here first: a descriptor of another repository is
    // refused whether or not a store exists.
    let mut options = env.options;
    options.replica_budget = config.replica_budget;
    let store = match &config.descriptor {
        Some(descriptor)
            if deve_ledger::repo_id(&descriptor.root_key, &descriptor.nonce) != config.repo =>
        {
            Err(StoreError::Descriptor(
                deve_ledger::LedgerError::DescriptorMismatch,
            ))
        }
        Some(descriptor) => {
            Store::create(&store_dir, descriptor, config.repo, options, &*env.clock)
        }
        None => Store::open(&store_dir, config.repo, options, &*env.clock),
    }
    .map_err(store_failure)?;
    hooks.reached(Point::StoreOpened);
    let context = Context {
        repo: config.repo,
        host_key,
        root_key: store.root_key(),
        instance: Bytes(store_dir.as_os_str().as_bytes().to_vec()),
        challenge: Bytes32([0; 32]),
    };
    let (stop, _waiter) = signals::start(env.stop).map_err(|e| io_failure("signals::start", e))?;
    let clock: HostClock = env.clock.into();
    let command_clock = clock.clone();
    #[cfg(feature = "testkit")]
    let signer: Box<dyn deve_core::DeviceSigner + Send> = match env.wrap_signer {
        Some(wrap) => wrap(device),
        None => Box::new(device),
    };
    #[cfg(not(feature = "testkit"))]
    let signer: Box<dyn deve_core::DeviceSigner + Send> = Box::new(device);
    let mut engine = Engine::new(
        store,
        &store_dir,
        config.view_budget,
        signer,
        Box::new(move || command_clock()),
    )
    .map_err(store_failure)?;
    // The CLI asks no host before it refuses a whole text.
    debug_assert_eq!(engine.accepts_whole_text(), super::WHOLE_TEXT);
    // For the log's anchor report: two clock reads per check.
    engine.time_anchor_checks(env.anchor_clock);
    #[cfg(feature = "testkit")]
    if let Some(tune) = env.tune_engine {
        tune(&mut engine);
    }
    config.limits.whole_text = engine.accepts_whole_text();
    let admission = admit(&config)?;
    let session = engine.open_session(host_key).map_err(store_failure)?;
    hooks.reached(Point::EngineBuilt);
    let log = match Log::open(&dir, &name) {
        Ok(log) => log,
        Err(e) => {
            let _ = engine.close();
            return Err(StartFailure::from(Refusal::io(&path.with_extension("log"), e)).into());
        }
    };
    let reports = Some(log.clone());
    let instance = &context.instance.0;
    let services = Services {
        clock,
        hooks: hooks.clone(),
        log: reports,
        #[cfg(feature = "testkit")]
        scope: env.engine_scope,
    };
    let mut worker = Worker::start(engine, session, host_key, &config, instance, services)
        .map_err(|e| io_failure("Worker::start", e))?;
    let remove = |meta: Option<&std::fs::Metadata>| match meta {
        Some(meta) => endpoint::remove_if_same(&path, meta.dev(), meta.ino()),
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
                    endpoint::publish_tracked(&checked, &name, env.before_unlink)?;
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
            let _ = worker.shutdown();
            return Err(StartFailure::from(e).into());
        }
    };
    drop(dir);
    hooks.reached(Point::Published);
    if let Err(error) = hooks.before_ready() {
        drop(listener);
        let _ = remove(meta.as_ref());
        let _ = worker.shutdown();
        return Err(io_failure("before ready", error));
    }
    let server = serve::Server {
        context,
        config,
        admission,
        peer_uid: env.peer_uid,
        challenge: {
            #[cfg(feature = "testkit")]
            let challenge = env.challenge;
            #[cfg(not(feature = "testkit"))]
            let challenge = super::os_challenge;
            challenge
        },
        worker: &mut worker,
        log: &log,
        stop,
    };
    let served = LocalSet::new().block_on(&env.runtime, async {
        log.event(Event::Ready);
        pipe.send(PipeEvent::Ready);
        pipe.0.take();
        hooks.reached(Point::Ready);
        server.run(listener).await
    });
    let removed = remove(meta.as_ref());
    if matches!(removed, Ok(true)) {
        hooks.reached(Point::SocketRemoved);
    }
    let closed = worker.shutdown();
    if closed.is_ok() {
        log.event(Event::Closed(start.elapsed().as_millis()));
    }
    hooks.reached(Point::Closed);
    closed?;
    removed?;
    Ok(served?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_limit_must_hold_the_widest_receipt() {
        let with = |message_bytes| {
            let mut limits = HostLimits::default();
            limits.wire.message_bytes = message_bytes;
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
