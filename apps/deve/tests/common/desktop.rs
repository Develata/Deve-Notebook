//! Seed a previous session through the normal client and disk worker.
use crate::common::{Fixture, reads::Peer};
use deve_client::{Address, Attempt, Files, client};
use deve_editor::{Kept, Swap};
use std::path::Path;

pub async fn seed(f: &Fixture, peer: Peer, home: &Path, at: Address) {
    let (client, driver) = client(f.repo, f.instance(), Files::open(home).unwrap()).unwrap();
    let mut peer = Some(peer);
    let task = tokio::spawn(driver.run(move |_, _| {
        std::future::ready(Attempt {
            damaged: false,
            result: Ok(peer.take().unwrap()),
        })
    }));
    let mut document = client.open(at, true).unwrap();
    document.start().await.unwrap();
    document
        .close(vec![Kept {
            edit: None,
            perhaps: false,
            words: vec![Swap {
                gone: String::new(),
                come: "previous".into(),
            }],
        }])
        .await
        .unwrap();
    client.shutdown();
    task.await.unwrap();
}
