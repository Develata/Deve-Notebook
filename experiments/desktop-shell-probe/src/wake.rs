//! Can the main thread wait for a document of deve-client without a runtime,
//! with a waker that only says "look again"? No host and no driver runs.

use deve_client::{Address, Files, client};
use deve_model::{BranchId, NodeId, RepoId, wire::Bytes};
use objc2::MainThreadMarker;
use std::os::unix::fs::DirBuilderExt;
use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::task::{Context, Poll, Wake};
use std::time::Duration;

/// In a product this signals the run loop of the main thread.
struct Signal(Sender<()>);

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        let _ = self.0.send(());
    }
}

pub fn run(_mtm: MainThreadMarker) {
    let home = std::env::temp_dir().join(format!("deve-probe-{}", std::process::id()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .unwrap();
    let files = Files::open(home.join("client")).unwrap();
    let (app, driver) = client(RepoId([1; 32]), Bytes(b"/nowhere".to_vec()), files).unwrap();
    let address = Address {
        branch: BranchId::MAIN,
        doc: NodeId([2; 32]),
    };
    let mut document = app.open(address, true).unwrap();

    let (send, woken) = channel();
    let waker = Arc::new(Signal(send)).into();
    let mut context = Context::from_waker(&waker);
    {
        let mut start = pin!(document.start());
        // The disk claims its file first, and that can wake it once or twice.
        let mut looks = 0;
        while start.as_mut().poll(&mut context).is_pending() {
            looks += 1;
            if woken.recv_timeout(Duration::from_millis(300)).is_err() {
                break;
            }
        }
        println!("waiting after {looks} looks, and nothing polls");
        let other = app.clone();
        let thread = std::thread::spawn(move || other.shutdown());
        woken
            .recv_timeout(Duration::from_secs(5))
            .expect("a wake from the other thread");
        thread.join().unwrap();
        match start.as_mut().poll(&mut context) {
            Poll::Ready(Err(error)) => println!("woken by another thread: {error}"),
            Poll::Ready(Ok(_)) => println!("a document without a host?"),
            Poll::Pending => println!("woken for nothing"),
        }
    }
    drop((document, driver, app));
    std::fs::remove_dir_all(&home).unwrap();
}
