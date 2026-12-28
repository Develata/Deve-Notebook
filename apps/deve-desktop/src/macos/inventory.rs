//! A single reader per process, coalescing bursts while a scan runs.
use deve_client::Files;
use deve_shell::{Inventory, Scan};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, mpsc},
    task::Waker,
    time::{Duration, Instant},
};

fn delay(last: Option<Instant>, now: Instant) -> Duration {
    last.map_or(Duration::ZERO, |at| {
        Duration::from_secs(1).saturating_sub(now.saturating_duration_since(at))
    })
}
#[test]
fn scan_spacing() {
    let now = Instant::now();
    assert_eq!(delay(None, now), Duration::ZERO);
    assert_eq!(
        delay(Some(now), now + Duration::from_millis(300)),
        Duration::from_millis(700)
    );
    assert_eq!(
        delay(Some(now), now + Duration::from_secs(1)),
        Duration::ZERO
    );
}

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
                let mut last = None;
                while let Ok(scan) = jobs.recv() {
                    // drive keeps at most one job outstanding. A disconnect
                    // interrupts the delay without a timer on an idle window.
                    let wait = delay(last, Instant::now());
                    if !wait.is_zero() {
                        match jobs.recv_timeout(wait) {
                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Ok(_) => unreachable!("another scan before the first reply"),
                        }
                    }
                    last = Some(Instant::now());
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
