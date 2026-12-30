//! One current-thread runtime, shared launch policy and no engine.
use crate::Options;
use deve_client::{Attempt, Client, ConnectError, Driver, FileError, Files, client};
use deve_local::{
    key_file::uid,
    launch::{self, FinalError, StartError, TimeoutReason},
    state,
};
use deve_model::{RepoId, wire::Bytes};
use std::{os::unix::ffi::OsStrExt, path::PathBuf, sync::Arc, thread, time::Duration};
use tokio::net::UnixStream;

struct Local {
    options: Options,
    instance: PathBuf,
    device: PathBuf,
}

fn refused(error: StartError, program: &std::path::Path) -> ConnectError {
    use ConnectError::{Final, Later};
    match error {
        StartError::Final(FinalError::Repository) => Final("ClientWrongHost".into()),
        StartError::Final(FinalError::Version | FinalError::Capability)
        | StartError::Incompatible(_) => Final("Incompatible".into()),
        StartError::Final(FinalError::Peer) => Later("PeerMismatch".into()),
        StartError::Failed { failure, .. } => match failure.code.name() {
            "PinMismatch" | "RepositoryMismatch" | "WrongRepository" => {
                Final("ClientWrongHost".into())
            }
            "StoreCorrupt" => Final("StoreCorrupt".into()),
            code => Later(code.into()),
        },
        StartError::HostStartTimeout {
            reason: TimeoutReason::ConnectionLimit,
            ..
        } => Final("ConnectionLimit".into()),
        StartError::HostStartTimeout { .. } => Later("StartTimeout".into()),
        StartError::HostDied { .. } => Later("StartFailed".into()),
        StartError::StoreLocked => Later("StoreLocked".into()),
        StartError::Io(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && matches!(program.try_exists(), Ok(false)) =>
        {
            Later("ProgramMissing".into())
        }
        StartError::Io(_) => Later("LocalIo".into()),
    }
}

#[test]
fn terminal_refusals_are_not_retried() {
    for (error, expected) in [
        (FinalError::Repository, "ClientWrongHost"),
        (FinalError::Version, "Incompatible"),
        (FinalError::Capability, "Incompatible"),
    ] {
        assert!(
            matches!(refused(StartError::Final(error), &std::env::current_exe().unwrap()),
            ConnectError::Final(code) if code.as_str() == expected),
            "{error:?}"
        );
    }
}

#[test]
fn other_missing_paths_do_not_blame_the_program() {
    let error = StartError::Io(std::io::ErrorKind::NotFound.into());
    assert!(matches!(refused(error, &std::env::current_exe().unwrap()),
        ConnectError::Later(code) if code.as_str() == "LocalIo"));
}

impl Local {
    async fn connect(self: Arc<Self>, repo: RepoId, instance: Bytes) -> Attempt<UnixStream> {
        // All drivers run on one LocalSet. start_after builds and spawns
        // the child synchronously in one poll. Only the waits can overlap.
        let mut damaged = false;
        let result = match state::present(&self.options.store, &self.instance) {
            Err(_) => Err(ConnectError::Later("StoreMissing".into())),
            Ok(()) => {
                let mut config = launch::Config::new(
                    repo,
                    instance,
                    self.device.clone(),
                    uid(),
                    Duration::from_secs(30),
                );
                config.runtime_dir = self.options.runtime.clone();
                config.hello.client.name = "deve-desktop".into();
                let local = self.clone();
                let env = launch::Env {
                    child: Box::new(move || {
                        launch::host_command(launch::Host {
                            program: &self.options.program,
                            device_dir: &self.device,
                            runtime_dir: self.options.runtime.as_deref(),
                        })
                    }),
                };
                launch::start_after(config, env, &mut damaged)
                    .await
                    .map_err(|e| refused(e, &local.options.program))
            }
        };
        Attempt { result, damaged }
    }
}

pub(super) struct Network {
    pub files: Files,
    pub options: Options,
    jobs:
        tokio::sync::mpsc::UnboundedSender<(Driver, Arc<Local>, tokio::sync::oneshot::Sender<()>)>,
    worker: Option<thread::JoinHandle<()>>,
}

const STATE: &str = "Cannot use private desktop storage.";
const STORE: &str = "Cannot find a repository for this store.";

impl Network {
    pub fn new(options: Options) -> Result<Self, &'static str> {
        if !options.program.is_absolute() {
            return Err("Expected an absolute path to deve.");
        }
        let root = state::root(&options.root).map_err(|_| STATE)?;
        if !options.store.as_os_str().is_empty() {
            let instance = state::instance(&options.store).map_err(|_| STORE)?;
            state::outside(&root.join("desktop/client"), &instance).map_err(|_| STATE)?;
        }
        let path = root.join("desktop/client");

        let root = state::StateRoot::open(&root).map_err(|_| STATE)?;
        let desktop = root.directory("desktop").map_err(|_| STATE)?;
        desktop
            .open_or_create_private_child(c"client")
            .map_err(|_| STATE)?;
        desktop.sync().map_err(|_| STATE)?;
        crate::macos::exclude(&path).map_err(|_| STATE)?;
        let files = Files::open(path).map_err(|e| match e {
            FileError::Locked => "Deve is running",
            _ => STATE,
        })?;
        let (jobs, mut rx) = tokio::sync::mpsc::unbounded_channel::<(
            Driver,
            Arc<Local>,
            tokio::sync::oneshot::Sender<()>,
        )>();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| STATE)?;
        let worker = thread::Builder::new()
            .name("deve-connection".into())
            .spawn(move || {
                tokio::task::LocalSet::new().block_on(&rt, async move {
                    let mut tasks = tokio::task::JoinSet::new();
                    while let Some((driver, local, done)) = rx.recv().await {
                        while tasks.try_join_next().is_some() {}
                        tasks.spawn_local(async move {
                            driver.run(move |r, s| local.clone().connect(r, s)).await;
                            let _ = done.send(());
                        });
                    }
                    while tasks.join_next().await.is_some() {}
                });
            })
            .map_err(|_| STATE)?;
        Ok(Self {
            options,
            files,
            worker: Some(worker),
            jobs,
        })
    }
    pub fn identify(&self, store: &std::path::Path) -> Result<(RepoId, PathBuf), &'static str> {
        let root = state::root(&self.options.root).map_err(|_| STATE)?;
        let instance = state::instance(store).map_err(|_| STORE)?;
        state::outside(&root.join("desktop/client"), &instance).map_err(|_| STATE)?;
        let repo = state::repository(&root, &instance, None).map_err(|_| STORE)?;
        Ok((repo, instance))
    }
    pub fn start(
        &self,
        repo: RepoId,
        instance: PathBuf,
    ) -> Result<(Client, tokio::sync::oneshot::Receiver<()>), &'static str> {
        let bytes = Bytes(instance.as_os_str().as_bytes().to_vec());
        let (client, driver) = client(repo, bytes, self.files.clone()).map_err(|_| STATE)?;
        let local = Arc::new(Local {
            options: Options {
                store: instance.clone(),
                ..self.options.clone()
            },
            instance,
            device: state::root(&self.options.root)
                .map_err(|_| STATE)?
                .join("device"),
        });
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.jobs.send((driver, local, tx)).map_err(|_| STATE)?;
        Ok((client, rx))
    }
    pub fn finish(mut self, waived: bool) {
        drop(self.jobs);
        if let Some(worker) = self.worker.take()
            && crate::macos::join_worker(waived, worker.is_finished())
        {
            let _ = worker.join();
        }
    }
}
#[test]
fn stalled_hello_does_not_block_another_repository() {
    use deve_local::endpoint::SocketName;
    use std::{
        fs,
        os::unix::{fs::DirBuilderExt, net::UnixListener},
        task::{Context, Waker},
    };
    let dir = PathBuf::from(format!(
        "/tmp/deve-connect-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let _enter = runtime.enter();
    let device = dir.join("device");
    fs::DirBuilder::new().mode(0o700).create(&device).unwrap();
    let listener =
        UnixListener::bind(dir.join(SocketName::new(&device).unwrap().as_str())).unwrap();
    listener.set_nonblocking(true).unwrap();
    let start = |id| {
        let repo = RepoId([id; 32]);
        let store = dir.join(id.to_string());
        fs::create_dir(&store).unwrap();
        let client = Arc::new(Local {
            options: Options {
                root: dir.clone(),
                program: dir.join("absent"),
                runtime: Some(dir.clone()),
                store: store.clone(),
                doc: None,
            },
            instance: store.clone(),
            device: device.clone(),
        });
        Box::pin(client.connect(repo, Bytes(store.as_os_str().as_bytes().to_vec())))
    };
    let mut first = start(1);
    let mut second = start(2);
    let cx = &mut Context::from_waker(Waker::noop());
    assert!(first.as_mut().poll(cx).is_pending());
    let _held = listener.accept().unwrap();
    assert!(second.as_mut().poll(cx).is_pending());
    let reached = listener.accept().is_ok();
    fs::remove_dir_all(dir).unwrap();
    assert!(reached, "second repository never reached its host");
}
#[test]
fn connector_sentences() {
    use deve_shell::{Lang, Locale, Platform};
    for locale in [Locale::En, Locale::ZhCn] {
        let l = Lang {
            locale,
            platform: Platform::Macos,
        };
        let source = include_str!("connector.rs")
            .split("fn connector_sentences")
            .next()
            .unwrap();
        for line in source.lines() {
            for c in
                line.split('"').skip(1).step_by(2).filter(|c| {
                    c.starts_with(char::is_uppercase) && c.chars().all(char::is_alphabetic)
                })
            {
                assert_ne!(
                    deve_shell::explain_connection(l, c),
                    deve_shell::explain_connection(l, "FutureFailure").replace("FutureFailure", c),
                    "{c}"
                )
            }
        }
    }
}
