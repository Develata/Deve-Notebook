//! A single reader per process, coalescing bursts while a scan runs.
use deve_client::Files;
use deve_shell::{Inventory, Scan};
use std::{
    collections::VecDeque,
    sync::{Arc, mpsc},
    task::Waker,
};

pub(super) struct Reader {
    tx: mpsc::Sender<(Scan, Waker)>,
    rx: mpsc::Receiver<Arc<Inventory>>,
    pending: VecDeque<Scan>,
    running: bool,
    worker: std::thread::JoinHandle<()>,
}
impl Reader {
    pub fn new(files: Files) -> Result<Self, &'static str> {
        let (tx, jobs) = mpsc::channel::<(Scan, Waker)>();
        let (results, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("desktop-inventory".into())
            .spawn(move || {
                for (scan, waker) in jobs {
                    if results.send(Arc::new(scan.run(&files))).is_err() {
                        break;
                    }
                    waker.wake();
                }
            })
            .map_err(|_| "Cannot start the recovery reader.")?;
        Ok(Self {
            tx,
            rx,
            pending: Default::default(),
            running: false,
            worker,
        })
    }
    pub fn drive(&mut self, job: Option<Scan>, waker: Waker) -> Option<Arc<Inventory>> {
        if let Some(job) = job
            && !self.pending.contains(&job)
        {
            self.pending.push_back(job)
        }
        let reply = self.rx.try_recv().ok();
        if reply.is_some() {
            self.running = false
        }
        if !self.running
            && let Some(job) = self.pending.pop_front()
        {
            self.running = self.tx.send((job, waker)).is_ok()
        }
        reply
    }
    pub fn end(self) {
        drop(self.tx);
        let _ = self.worker.join();
    }
}
