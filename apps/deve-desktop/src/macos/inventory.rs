//! A single reader per process, coalescing bursts while a scan runs.
use deve_client::Files;
use deve_shell::{Inventory, Scan};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    task::Waker,
};

pub(super) struct Reader {
    tx: mpsc::Sender<Scan>,
    wake: Arc<Mutex<Option<Waker>>>,
    rx: mpsc::Receiver<Arc<Inventory>>,
    pending: VecDeque<Scan>,
    running: bool,
    worker: std::thread::JoinHandle<()>,
}
impl Reader {
    pub fn new(files: Files) -> Result<Self, &'static str> {
        let (tx, jobs) = mpsc::channel::<Scan>();
        let wake = Arc::new(Mutex::new(None::<Waker>));
        let destination = wake.clone();
        let (results, rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("desktop-inventory".into())
            .spawn(move || {
                for scan in jobs {
                    if results.send(Arc::new(scan.run(&files))).is_err() {
                        break;
                    }
                    if let Some(waker) = destination.lock().unwrap().as_ref() {
                        waker.wake_by_ref()
                    }
                }
            })
            .map_err(|_| "Cannot start the recovery reader.")?;
        Ok(Self {
            tx,
            wake,
            rx,
            pending: Default::default(),
            running: false,
            worker,
        })
    }
    pub fn drive(&mut self, job: Option<Scan>, waker: Waker) -> Option<Arc<Inventory>> {
        // The initiating view may have been closed. Transfer the wake
        // before looking for the result, so neither ordering loses it.
        *self.wake.lock().unwrap() = Some(waker);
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
            self.running = self.tx.send(job).is_ok()
        }
        reply
    }
    #[cfg(feature = "testkit")]
    pub fn idle(&self) -> bool {
        !self.running && self.pending.is_empty()
    }
    pub fn end(self) {
        drop(self.tx);
        let _ = self.worker.join();
    }
}
