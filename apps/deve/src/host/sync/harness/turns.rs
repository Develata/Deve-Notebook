use super::*;
use deve_core::sync::{Block, Error, MemoryShare, Spill, Tape};
use std::sync::Mutex;
use tokio::sync::oneshot;

type Barrier = (
    oneshot::Sender<std::thread::ThreadId>,
    std::sync::mpsc::Receiver<()>,
);
#[derive(Clone)]
struct Slow(Arc<Mutex<Option<Barrier>>>);
struct Run(Slow, Vec<Block>);
impl Spill for Slow {
    fn open(&self) -> Result<Box<dyn Tape>, Error> {
        Ok(Box::new(Run(self.clone(), Vec::new())))
    }
}
impl Tape for Run {
    fn read(&self, i: usize) -> Result<Block, Error> {
        Ok(self.1[i])
    }
    fn append(&mut self, block: &Block) -> Result<(), Error> {
        if self.1.len() == 1 {
            let gate = self.0.0.lock().unwrap().take();
            if let Some((started, release)) = gate {
                started.send(std::thread::current().id()).unwrap();
                release
                    .recv_timeout(Duration::from_secs(10))
                    .map_err(|_| Error::Reset)?;
            }
        }
        self.1.push(*block);
        Ok(())
    }
}

#[test]
fn stalled_merge_leaves_ping_and_other_follower_live() {
    run(async {
        let a = Host::new(&["g1", "c0", "t0"]);
        let b = Host::new(&[]);
        let (mut x, mut left) = a.session(EndPoint::Dialler, 1);
        let (y, _) = b.session(EndPoint::Acceptor, 1);
        let (started, blocked) = oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        x.witness_pool = Some(
            MemoryShare::new(0)
                .follower(1 << 24, Slow(Arc::new(Mutex::new(Some((started, wait)))))),
        );
        let [tx, rx] = Link::pair();
        let writes = tx.1.clone();
        let first = start(x, tx, false);
        let second = start(y, rx, true);
        assert_ne!(blocked.await.unwrap(), std::thread::current().id());
        let (other, _) = a.session(EndPoint::Dialler, 2);
        tokio::time::pause();
        let (done, mut ready) = oneshot::channel();
        let task = tokio::task::spawn_local(async move {
            other
                .comparison
                .run(&other.queue, &other.follower, || Ok(()))
                .await
                .unwrap();
            done.send(()).unwrap();
        });
        for _ in 0..100_000 {
            if ready.try_recv().is_ok() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(task.is_finished());
        task.await.unwrap();
        let before = writes.0.borrow().0;
        tokio::time::advance(Duration::from_secs(11)).await;
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        assert!(writes.0.borrow().0 < before);
        assert!(!first.is_finished());
        tokio::time::resume();
        release.send(()).unwrap();
        observation(&mut left, true, 3).await;
        first.abort();
        let _ = first.await;
        let _ = second.await;
        a.close();
        b.close();
    });
}
