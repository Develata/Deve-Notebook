//! Refusals must survive a failed record write, even if the peer
//! changes while the only remaining work is local.
use super::*;
use std::fs;

#[test]
fn refusal_waits_for_its_record() {
    run(block_record(false));
}

#[test]
fn conflict_outlives_the_connection() {
    run(block_record(true));
}

async fn block_record(conflict: bool) {
    let mut f = Fixture::initialized();
    let home = f.base.path().join("client");
    let away = home.with_file_name("away");
    let path = home.clone();
    let (front, traffic) = behind(&mut f, move |s| {
        if method(s) == "doc.create" {
            // The file has been loaded and this call can be answered.
            fs::rename(&path, path.with_file_name("away")).unwrap();
            if conflict {
                return relay::answered(s, &Error::RequestConflict(Empty {}));
            }
        }
        Fate::Pass
    });
    let mut host = f.start();
    if !conflict {
        make_doc(&f, &mut peer(&host).await, "").await;
    }
    let app = Shell::at(&front, &home);
    let mut t = open(&app).await;
    let id = t
        .submit(create(NodeId::ROOT, NodeKind::Doc, "one.md"))
        .unwrap();
    let original = given(&mut t, id).await;
    assert_eq!(
        event(&mut t).await,
        TreeEvent::Waiting {
            id,
            code: "ClientIo".into()
        }
    );
    let count = |suffix: &str| {
        fs::read_dir(&away)
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|v| v == suffix)
            })
            .count()
    };
    assert_eq!(count("tree"), 1);
    assert_eq!(count("rej"), 0);
    if conflict {
        drop(host);
        app.attempting(2).await;
        let (_, other) = common::recovery::other_key(&f);
        assert_ne!(other, original.key);
        host = f.start_with(|config, _| config.device_dir = f.base.path().join("other"));
    }
    fs::rename(away, home).unwrap();
    if conflict {
        app.allow(1);
    } else {
        app.client.try_now();
    }
    let result = ended(&mut t, id).await;
    let code = if conflict {
        "RequestConflict"
    } else {
        "NameExists"
    };
    assert_eq!(result.state, TreeState::Refused(code.into()));
    let records = app.files.rejected().unwrap();
    assert_eq!(records.len(), 1);
    let record = records[0].read().unwrap();
    assert_eq!(record.id, id);
    assert_eq!(record.key, original.key);
    assert_eq!(record.code.name(), code);
    assert_eq!(record.receipt.is_none(), conflict);
    let methods = traffic.methods();
    assert_eq!(methods.iter().filter(|m| *m == "doc.create").count(), 1);
    assert_eq!(methods.iter().any(|m| m == "request.status"), !conflict);
    t.shown(id).unwrap();
    t.close().await.unwrap();
    app.stop().await;
    drop(host);
}
