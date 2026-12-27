//! One current-thread runtime, shared launch policy and no engine.
use crate::Options;
use deve_client::{Address, Attempt, Client, ConnectError, Driver, FileError, Files, client};
use deve_local::{
    key_file::uid,
    launch::{self, FinalError, StartError, TimeoutReason},
    state,
};
use deve_model::{BranchId, RepoId, wire::Bytes};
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
        } => Later("ConnectionLimit".into()),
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
        let mut damaged = false;
        let result = match state::present(&self.options.store, &self.instance) {
            Err(_) => Err(ConnectError::Later("StoreMissing".into())),
            Ok(()) => {
                let mut config =
                    launch::Config::new(repo, instance, uid(), Duration::from_secs(30));
                config.runtime_dir = self.options.runtime.clone();
                config.hello.client.name = "deve-desktop".into();
                let local = self.clone();
                let env = launch::Env {
                    child: Box::new(move || {
                        launch::host_command(launch::Host {
                            program: &self.options.program,
                            store: &self.instance,
                            repo,
                            device_dir: &self.device,
                            runtime_dir: self.options.runtime.as_deref(),
                            extra: &[],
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

pub(super) struct Connection {
    pub client: Client,
    pub address: Address,
    driver: Driver,
    local: Arc<Local>,
}

impl Connection {
    pub fn prepare(options: Options) -> Result<Self, &'static str> {
        const STATE: &str = "Cannot use private desktop storage.";
        const STORE: &str = "Cannot find a repository for this store.";
        if !options.program.is_absolute() {
            return Err("Expected an absolute path to deve.");
        }
        let root = state::root(&options.root).map_err(|_| STATE)?;
        let instance = state::instance(&options.store).map_err(|_| STORE)?;
        let repo = state::repository(&root, &instance, None).map_err(|_| STORE)?;
        let path = root.join("desktop/client");
        state::outside(&path, &instance).map_err(|_| STATE)?;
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
        let bytes = Bytes(instance.as_os_str().as_bytes().to_vec());
        let (client, driver) = client(repo, bytes, files).map_err(|_| STATE)?;
        let address = Address {
            branch: BranchId::MAIN,
            doc: options.doc,
        };
        let local = Arc::new(Local {
            options,
            instance,
            device: root.path("device"),
        });
        Ok(Self {
            client,
            address,
            driver,
            local,
        })
    }

    pub fn start(self) -> Result<thread::JoinHandle<()>, &'static str> {
        let failed = "Cannot start the connection thread.";
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| failed)?;
        thread::Builder::new()
            .name("deve-connection".into())
            .spawn(move || {
                rt.block_on(
                    self.driver
                        .run(move |r, s| self.local.clone().connect(r, s)),
                )
            })
            .map_err(|_| failed)
    }
}
