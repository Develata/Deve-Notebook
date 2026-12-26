//! What `notify` reports, beside a tight loop that looks at one file.

use notify::{Config, Event, PollWatcher, RecommendedWatcher, RecursiveMode, Watcher};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Lines = Arc<Mutex<Vec<(Duration, String)>>>;

fn note(lines: &Lines, start: Instant, text: String) {
    lines
        .lock()
        .expect("not poisoned")
        .push((start.elapsed(), text));
}

/// Prints `ready`, then watches until standard input closes.
pub fn run(dir: &Path, how: &str, file: Option<&str>) -> io::Result<()> {
    let dir = dir.canonicalize()?;
    let start = Instant::now();
    let lines: Lines = Arc::default();

    let handler = {
        let (lines, dir) = (Arc::clone(&lines), dir.clone());
        move |event: notify::Result<Event>| match event {
            Ok(event) => {
                let names: Vec<_> = event
                    .paths
                    .iter()
                    .map(|p| p.strip_prefix(&dir).unwrap_or(p).display().to_string())
                    .collect();
                let rescan = if event.need_rescan() { " RESCAN" } else { "" };
                note(
                    &lines,
                    start,
                    format!("event {:?} {}{rescan}", event.kind, names.join(" -> ")),
                );
            }
            Err(error) => note(&lines, start, format!("watch error {error}")),
        }
    };
    let poll = Config::default().with_poll_interval(Duration::from_millis(400));
    let mut watcher: Box<dyn Watcher> = match how {
        "native" => {
            Box::new(RecommendedWatcher::new(handler, Config::default()).map_err(io::Error::other)?)
        }
        "poll" => Box::new(PollWatcher::new(handler, poll).map_err(io::Error::other)?),
        "poll-hash" => Box::new(
            PollWatcher::new(handler, poll.with_compare_contents(true))
                .map_err(io::Error::other)?,
        ),
        _ => panic!("native, poll or poll-hash"),
    };
    watcher
        .watch(&dir, RecursiveMode::Recursive)
        .map_err(io::Error::other)?;

    let stop = Arc::new(AtomicBool::new(false));
    let looker = file.map(|file| {
        let (path, stop, lines) = (dir.join(file), Arc::clone(&stop), Arc::clone(&lines));
        std::thread::spawn(move || {
            let mut last = None;
            while !stop.load(Ordering::Relaxed) {
                let now = fs::symlink_metadata(&path)
                    .ok()
                    .map(|m| (m.ino(), m.size()));
                if now != last {
                    note(
                        &lines,
                        start,
                        match now {
                            Some((ino, size)) => format!("look  inode {ino} size {size}"),
                            None => "look  absent".to_owned(),
                        },
                    );
                    last = now;
                }
                std::thread::sleep(Duration::from_micros(50));
            }
        })
    });

    std::thread::sleep(Duration::from_millis(300));
    println!("ready");
    io::stdout().flush()?;
    io::stdin().read_to_end(&mut Vec::new())?;
    std::thread::sleep(Duration::from_millis(1200));
    stop.store(true, Ordering::Relaxed);
    if let Some(looker) = looker {
        looker.join().expect("the loop does not panic");
    }
    drop(watcher);
    let mut lines = lines.lock().expect("not poisoned").clone();
    lines.sort();
    for (at, text) in lines {
        println!("{:>8.1} ms  {text}", at.as_secs_f64() * 1000.0);
    }
    Ok(())
}

/// How many of `count` new files the watcher names, and whether it says that it
/// lost some.
pub fn burst(dir: &Path, count: usize) -> io::Result<()> {
    let seen = Arc::new(Mutex::new((std::collections::BTreeSet::new(), 0_usize)));
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().expect("not poisoned");
    let handler = {
        let (seen, gate) = (Arc::clone(&seen), Arc::clone(&gate));
        move |event: notify::Result<Event>| {
            // A slow consumer: nothing is read before the burst is over.
            drop(gate.lock());
            let mut seen = seen.lock().expect("not poisoned");
            if let Ok(event) = event {
                seen.1 += usize::from(event.need_rescan());
                seen.0.extend(event.paths);
            }
        }
    };
    let mut watcher =
        RecommendedWatcher::new(handler, Config::default()).map_err(io::Error::other)?;
    let dir = dir.canonicalize()?;
    watcher
        .watch(&dir, RecursiveMode::Recursive)
        .map_err(io::Error::other)?;
    std::thread::sleep(Duration::from_millis(300));
    for index in 0..count {
        fs::write(dir.join(format!("{index}.md")), "x")?;
    }
    drop(held);
    std::thread::sleep(Duration::from_secs(4));
    let seen = seen.lock().expect("not poisoned");
    let named = (0..count)
        .filter(|i| seen.0.contains(&dir.join(format!("{i}.md"))))
        .count();
    println!(
        "{count} files written: {named} named by events, {} events say RESCAN",
        seen.1
    );
    Ok(())
}
