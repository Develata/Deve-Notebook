//! No connection or runtime. The test supplies the editor and each receipt.
use super::*;
use deve_editor::{Name, NameRun, Names, Revision, RunId, Start, Text};
pub fn start(text: &str) -> Start {
    let names = Names::new([NameRun::new(
        Name {
            run: RunId([2; 32]),
            offset: 0,
        },
        text.chars().count() as u32,
    )
    .unwrap()])
    .unwrap();
    Start::new(Revision(0), Text::try_from(text).unwrap(), names)
}
pub fn window(test: impl FnOnce(&mut Shell)) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "deve-window-{}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let files = deve_client::Files::open(&dir).unwrap();
    let (client, driver) = deve_client::client(
        deve_model::RepoId([42; 32]),
        deve_model::wire::Bytes(vec![1; 32]),
        files,
    )
    .unwrap();
    let mut s = Shell::repository(
        client,
        deve_model::BranchId::MAIN,
        None,
        vec![],
        EN,
        str::cmp,
    )
    .unwrap();
    s.doc = Id([1; 32]);
    s.tabs = tabs::Tabs::new(s.doc);
    s.active.editor = Some(Editor::open(start("abc"), 0).unwrap());
    s.active.refresh(Scroll::Keep, false);
    for i in 1..=32 {
        s.side.insert(&deve_model::wire::Node {
            id: Id([i; 32]),
            parent: Id::ROOT,
            kind: if i == 2 { NodeKind::Dir } else { NodeKind::Doc },
            name: format!("n{i:02}").into(),
        });
    }
    s.sync_ui();
    test(&mut s);
    drop(s);
    drop(driver);
    std::fs::remove_dir_all(dir).unwrap();
}
pub fn poll(s: &mut Shell, t: u64) -> Option<Effect> {
    s.poll(t, &mut Context::from_waker(std::task::Waker::noop()))
}
pub fn load(s: &mut Shell, text: &str) {
    let mut e = Editor::open(start(text), 0).unwrap();
    e.take(0, HostEvent::Access(deve_editor::Access::ReadWrite));
    s.active.input.limit = 1000;
    s.active.editor = Some(e);
    s.active.document = Some(
        s.client
            .as_ref()
            .unwrap()
            .open(
                Address {
                    doc: s.doc,
                    branch: s.branch,
                },
                true,
            )
            .unwrap(),
    );
    s.active.refresh(Scroll::Keep, false);
    s.sync_ui();
}
pub fn present(s: &mut Shell, layer: PanelId) {
    let p = s.panels()[layer as usize];
    let r = p.frame.unwrap();
    let mut pixels = vec![0; r.width as usize * r.height as usize * 4];
    s.draw(layer, &mut pixels, r.width as u32).unwrap();
    s.presented(p);
}
