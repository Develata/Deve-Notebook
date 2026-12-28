use super::*;
use crate::{backup::example, files::tests::Scratch};
use deve_editor::EditId;
use std::{
    collections::HashSet,
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use tokio::sync::Semaphore;

fn take<T>(rx: &Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(15))
        .expect("worker signal")
}

fn batch(n: u64, ids: &mut Ids) -> Batch {
    let mut b = example();
    let mut text = b.entries.pop().unwrap().text;
    text.edit = Some(EditId(n));
    text.words[0].come = n.to_string();
    Batch::new(b.repo, b.store, b.address, b.key, vec![text], ids).unwrap()
}

fn place() -> OwnedSemaphorePermit {
    Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap()
}

#[test]
fn four_writes_one_held_and_only_the_newest_waiting() {
    let tmp = Scratch::new();
    let home = Files::open(&tmp.0).unwrap();
    let places = Arc::new(Semaphore::new(4));
    let mut writers = Vec::new();
    let mut releases = Vec::new();
    let (entered, seen) = mpsc::channel();
    for i in 0..4 {
        let (send, rx) = mpsc::channel();
        let (release, held) = mpsc::channel();
        releases.push(release);
        let entered = entered.clone();
        let home = home.clone();
        let disk = Disk::start(
            move |_| {
                let b = example();
                let (mut window, roots) = home.claim(b.repo, b.address)?;
                Ok((roots, move |b: &Backup| {
                    entered
                        .send((i, thread::current().id(), b.entries[0].text.edit))
                        .unwrap();
                    take(&held);
                    window.save(b)
                }))
            },
            move || send.send(()).unwrap(),
            places.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        take(&rx);
        assert!(disk.opening().unwrap().unwrap().is_empty());
        writers.push((disk, rx));
    }
    assert_eq!(places.available_permits(), 0);
    for (disk, _) in &writers {
        assert_eq!(disk.queue(batch(1, &mut Ids::default())), 1);
    }
    let events: Vec<_> = (0..4).map(|_| take(&seen)).collect();
    assert_eq!(events.iter().map(|e| e.1).collect::<HashSet<_>>().len(), 4);
    assert!(events.iter().all(|e| e.2 == Some(EditId(1))));
    let (blocked, done) = &writers[0];
    for n in 2..=12 {
        assert_eq!(blocked.queue(batch(n, &mut Ids::default())), n);
    }
    for i in 1..4 {
        releases[i].send(()).unwrap();
        take(&writers[i].1);
        assert_eq!(writers[i].0.status().durable, 1);
    }
    let b = example();
    assert_eq!(home.saved(b.repo, b.address).unwrap().texts.len(), 3);
    assert_eq!(blocked.status().durable, 0);
    releases[0].send(()).unwrap();
    take(done);
    assert_eq!(blocked.status().durable, 1);
    assert_eq!(take(&seen).2, Some(EditId(12)));
    releases[0].send(()).unwrap();
    take(done);
    assert_eq!(blocked.status().durable, 12);
    assert!(seen.try_recv().is_err());
    for (disk, rx) in writers {
        disk.stop();
        take(&rx);
        assert!(disk.status().stopped);
    }
    assert_eq!(places.available_permits(), 4);
    let recovered = home.claim(b.repo, b.address).unwrap().1;
    assert_eq!(recovered.len(), 4);
    assert_eq!(
        recovered
            .iter()
            .filter(|b| b.entries[0].text.words[0].come == "12")
            .count(),
        1
    );
}

#[test]
fn a_digest_added_during_a_write_goes_to_disk_without_another_backup() {
    let mut ids = Ids::default();
    let (send, rx) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let (writing, seen) = mpsc::channel();
    let disk = Disk::start(
        move |_| {
            Ok((vec![], move |b: &Backup| {
                writing.send(b.clone()).unwrap();
                take(&held);
                Ok(())
            }))
        },
        move || send.send(()).unwrap(),
        place(),
    )
    .unwrap();
    take(&rx);
    disk.sent();
    assert_eq!(disk.status().requested, 0);
    disk.queue(batch(1, &mut ids));
    let first = take(&seen);
    let ticket = ids.request(EditId(1)).unwrap();
    assert_eq!(first.entries[0].request, Some((ticket.id, None)));
    ticket.sent.set((first.key, [9; 32])).unwrap();
    disk.sent();
    assert_eq!(disk.status().requested, 2);
    release.send(()).unwrap();
    take(&rx);
    let next = take(&seen);
    assert_eq!(next.entries[0].request, Some((ticket.id, Some([9; 32]))));
    assert_eq!(next.entries[0].text, first.entries[0].text);
    disk.stop();
    release.send(()).unwrap();
    take(&rx);
    take(&rx);
    assert!(disk.status().stopped);
    assert_eq!(disk.status().durable, 2);
    let mut mixed = batch(1, &mut ids);
    mixed.file.key = SignerKey([7; 32]);
    let file = mixed.prepare();
    assert!(file.entries[0].text.perhaps);
    assert!(file.entries[0].request.is_none());
    assert_eq!(file.checks(&file.store, file.key).count(), 0);
}

#[test]
fn a_failed_write_cannot_release_a_submit_and_retries_by_itself() {
    let (done, rx) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let mut fail = true;
    let disk = Disk::start(
        move |_| {
            Ok((vec![], move |b: &Backup| {
                assert_eq!(b.entries[0].text.edit, Some(EditId(9)));
                if std::mem::take(&mut fail) {
                    return Err(io::ErrorKind::StorageFull.into());
                }
                take(&wait);
                Ok(())
            }))
        },
        move || done.send(()).unwrap(),
        place(),
    )
    .unwrap();
    take(&rx);
    let fence = disk.queue(batch(9, &mut Ids::default()));
    take(&rx);
    assert_eq!(disk.status().failed, Some(io::ErrorKind::StorageFull));
    assert!(disk.status().durable < fence);
    release.send(()).unwrap();
    take(&rx);
    assert_eq!(disk.status().failed, None);
    assert_eq!(disk.status().durable, fence);
    disk.stop();
    take(&rx);
    assert!(disk.status().stopped);
}

#[test]
fn no_close_signal_before_the_file_is_claimable_again() {
    let tmp = Scratch::new();
    let home = Files::open(&tmp.0).unwrap();
    let (tx, rx) = mpsc::channel();
    let b = example();
    let disk = Disk::open(home.clone(), b.repo, b.address, place(), move || {
        tx.send(()).unwrap()
    })
    .unwrap();
    take(&rx);
    assert!(disk.opening().unwrap().unwrap().is_empty());
    disk.queue(batch(9, &mut Ids::default()));
    disk.stop();
    take(&rx);
    take(&rx);
    assert!(disk.status().stopped);
    assert_eq!(disk.status().durable, 1);
    assert_eq!(home.claim(b.repo, b.address).unwrap().1.len(), 1);
}

#[test]
fn one_record_thread_drains_accepted_work_and_never_claims_a_failed_write() {
    let tmp = Scratch::new();
    let home = Files::open(&tmp.0).unwrap();
    let writer = Records::open(home).unwrap();
    let (sent, entered) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let signal = sent.clone();
    let first = writer
        .write(move |_| {
            signal.send(thread::current().id()).unwrap();
            take(&wait);
            Err(io::ErrorKind::StorageFull.into())
        })
        .unwrap();
    let worker = take(&entered);
    assert_ne!(worker, thread::current().id());
    let second = writer
        .write(move |f| {
            sent.send(thread::current().id()).unwrap();
            f.record(example().key, [8; 16], [4; 32], b"material", None)
        })
        .unwrap();
    assert!(writer.write(|_| Ok(None)).is_err());
    let mut stopped = writer.stop();
    assert!(matches!(
        stopped.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    release.send(()).unwrap();
    assert_eq!(
        first.blocking_recv().unwrap().err().unwrap().kind(),
        io::ErrorKind::StorageFull
    );
    assert_eq!(take(&entered), worker);
    stopped.blocking_recv().unwrap();
    assert!(second.blocking_recv().unwrap().unwrap().is_none());
    assert_eq!(Files::open(&tmp.0).unwrap().rejected().unwrap().len(), 1);
}

#[test]
fn both_an_unreadable_opening_and_a_failed_final_write_reach_the_shell() {
    let tmp = Scratch::new();
    let home = Files::open(&tmp.0).unwrap();
    let b = example();
    let (done, rx) = mpsc::channel();
    let path = home.path().join(format!(
        "{}{}.bak",
        crate::files::prefix(b.repo, b.address),
        crate::files::hex(&[5; 16])
    ));
    std::fs::write(&path, b"broken").unwrap();
    let disk = Disk::open(home, b.repo, b.address, place(), move || {
        done.send(()).unwrap()
    })
    .unwrap();
    take(&rx);
    assert!(disk.opening().unwrap().unwrap().is_empty());
    assert_eq!(disk.unreadable.get().unwrap(), &[path]);
    disk.stop();
    take(&rx);
    assert!(disk.status().stopped);
    let (done, rx) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let disk = Disk::start(
        move |_| {
            Ok((vec![], move |_: &Backup| {
                take(&wait);
                Err(io::ErrorKind::StorageFull.into())
            }))
        },
        move || done.send(()).unwrap(),
        place(),
    )
    .unwrap();
    take(&rx);
    let n = disk.queue(batch(2, &mut Ids::default()));
    disk.stop();
    release.send(()).unwrap();
    take(&rx);
    take(&rx);
    assert!(disk.status().stopped);
    assert!(disk.status().durable < n);
    assert_eq!(disk.status().failed, Some(io::ErrorKind::StorageFull));
}

#[test]
fn a_digest_cannot_rewrite_an_unrelated_takeover() {
    let disk = Disk::default();
    let fence = disk.queue(Batch {
        file: example(),
        tickets: Vec::new(),
    });
    disk.sent();
    assert_eq!(disk.status().requested, fence);
}

#[test]
fn a_click_prompts_the_failed_backup_without_a_new_fence() {
    use crate::{
        client,
        shell::tests::{begin, complete},
    };
    let dir = Scratch::new();
    let b = example();
    let (app, driver) = client(b.repo, b.store, Files::open(&dir.0).unwrap()).unwrap();
    let mut doc = begin(&app, true);
    let disk = driver.hub.live().pop().unwrap().disk.clone();
    let (retry, failed) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    *disk.before_retry.lock().unwrap() = Some(Box::new(move || {
        retry.send(()).unwrap();
        take(&wait);
    }));
    let mut fail = true;
    let (done, again) = mpsc::channel();
    *disk.before_write.lock().unwrap() = Some(Box::new(move |_| {
        if std::mem::take(&mut fail) {
            return Err(io::ErrorKind::StorageFull.into());
        }
        let _ = done.send(());
        Ok(())
    }));
    let fence = disk.queue(batch(1, &mut Ids::default()));
    take(&failed);
    assert!(disk.state.lock().unwrap().waiting(fence));
    app.try_now();
    let waiting = disk.state.lock().unwrap().waiting(fence);
    assert_eq!(disk.status().requested, fence);
    resume.send(()).unwrap();
    take(&again);
    complete(doc.close(vec![])).unwrap();
    complete(driver.records.stop()).unwrap();
    assert!(!waiting, "the same backup was left asleep");
}
