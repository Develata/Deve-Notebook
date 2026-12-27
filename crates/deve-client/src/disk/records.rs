//! A single writer for all rejected requests. Each step either gives the
//! driver back a partially written file for its next page, or reports the
//! result after publication. A stopped writer is never a receipt.
use crate::{Files, files::Writing};
use std::{io, sync::mpsc, thread};
use tokio::sync::oneshot;

type Result = io::Result<Option<Box<Writing>>>;
type Job = Box<dyn FnOnce(&Files) + Send>;

pub(crate) struct Records {
    send: mpsc::SyncSender<Job>,
    stopped: oneshot::Receiver<()>,
}

impl Records {
    pub fn open(files: Files) -> io::Result<Self> {
        let (send, jobs) = mpsc::sync_channel::<Job>(1);
        let (done, stopped) = oneshot::channel();
        thread::Builder::new()
            .name("deve-rejected".into())
            .spawn(move || {
                for job in jobs {
                    job(&files);
                }
                drop(files);
                let _ = done.send(());
            })?;
        Ok(Self { send, stopped })
    }

    pub fn write(
        &self,
        step: impl FnOnce(&Files) -> Result + Send + 'static,
    ) -> io::Result<oneshot::Receiver<Result>> {
        let (answer, receive) = oneshot::channel();
        self.send
            .try_send(Box::new(move |files| {
                let _ = answer.send(step(files));
            }))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
        Ok(receive)
    }

    pub fn stop(self) -> oneshot::Receiver<()> {
        self.stopped
    }
}
