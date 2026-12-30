//! Each invocation opens a separate process and database handle.
use crate::{cuts::Version, store::Site, wire::*};
use std::{env, fs};

fn batch(stage: usize) -> Vec<Vec<u8>> {
    (0..stage)
        .map(|i| fs::read(format!("event-{i}")).unwrap())
        .collect()
}

pub fn run(mode: &str, context: Id) {
    let n = env::args().nth(2).unwrap().parse::<usize>().unwrap();
    let local = env::args().nth(3).unwrap() == "local";
    let raw = batch(n + 1);
    let log = Site::open("work", context);
    let current = &raw[n - 1];
    let (id, r) = decode(context, current).unwrap();
    let nonce = r.nonce;
    match mode {
        "prepare" => {
            for earlier in &raw[..n - 1] {
                log.submit(earlier, local).unwrap();
            }
        }
        "write" => {
            log.submit(current, local).unwrap();
            panic!("unreached stop point")
        }
        "recover" => {
            let before = log.read();
            let count = before.frames.len();
            assert!(count == n || count == n - 1);
            assert_eq!(before.frames, raw[..count]);
            let done = count == n;
            assert_eq!(log.answer(nonce), (local && done).then_some(id));
            let owner = match n {
                2 | 3 => None,
                5 | 6 => Some(name(&raw[4])),
                _ => unreachable!(),
            };
            let expected = match n {
                2 | 3 | 5 => 7,
                6 => 5,
                _ => unreachable!(),
            };
            let old = before.since(n - 1, owner, context);
            assert_eq!(old.len(), usize::from(done));
            let at = Version::at(owner, id);
            if done {
                assert_eq!(old[0], (n, at.clone(), expected));
            } else {
                assert_eq!(before.history.image(&at), Err("missing"));
                let main = before.history.tip(None).unwrap();
                assert_eq!(
                    before.history.image(&main),
                    Ok(match n {
                        2 => 1,
                        3 => 7,
                        _ => 6,
                    })
                );
            }
            assert_eq!(log.submit(current, local), Ok(id));
            let published = log.read();
            assert_eq!(published.frames, raw[..n]);
            assert_eq!(
                published.since(n - 1, owner, context),
                [(n, at.clone(), expected)]
            );
            assert_eq!(log.answer(nonce), local.then_some(id));
            log.submit(&raw[n], false).unwrap();
            assert_eq!(log.submit(current, local), Ok(id));
            let later = log.read();
            assert_eq!(later.frames, raw);
            assert_eq!(later.history.image(&at), Ok(expected));
            println!("{}", if done { "new" } else { "old" });
        }
        _ => panic!("unknown mode"),
    }
}
