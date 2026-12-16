use live_render_spike::{editor::*, host::Selection, mapping::Kind, pages::*};
use std::time::Duration;
fn snapshot(e: &Editor) -> Vec<(usize, usize, usize, i32)> {
    e.slots
        .iter()
        .enumerate()
        .flat_map(|(i, s)| {
            s.breaks
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .enumerate()
                .map(move |(j, p)| (i, j, p.page, p.used as i32))
        })
        .collect()
}
fn oracle(e: &Editor, wrong: bool) -> Vec<(usize, usize, usize, i32)> {
    let mut rows = vec![];
    let mut page = 0;
    let mut free = PAPER;
    for (i, s) in e.slots.iter().enumerate() {
        for (j, &h) in s.measures.iter().enumerate() {
            let height = h.min(PAPER);
            if height > free || wrong && j > 0 {
                page += 1;
                free = PAPER
            }
            rows.push((i, j, page, (PAPER - free) as i32));
            free -= height;
        }
    }
    rows
}
#[test]
fn incremental() {
    let text = format!(
        "start\n\n{}\n\n| A | B |\n|---|---|\n|{}| short |\n\n$$\n\\frac{{1}}{{x}}\n$$\n\n{}",
        "中文段落".repeat(330),
        "ab ".repeat(1500),
        "end\n\n".repeat(80)
    );
    let mut e = Editor::new(&text, true, 0);
    e.budget = Duration::from_secs(5);
    e.arrange(Some(Arrangement::default()));
    assert_eq!(snapshot(&e), oracle(&e, false));
    assert_ne!(snapshot(&e), oracle(&e, true));
    let table = e.slots.iter().find(|s| !s.block.rows.is_empty()).unwrap();
    assert_eq!(table.measures.len(), 2);
    assert!(table.measures[1] > PAPER);
    let breaks = &table.breaks.as_ref().unwrap().rows;
    assert_eq!(breaks[1].page, breaks[0].page + 1);
    let old = snapshot(&e);
    e.arrange(Some(Arrangement {
        columns: 2,
        zoom: 0.44,
        pan: -19.,
    }));
    assert_eq!(snapshot(&e), old);
    assert_eq!(e.cost.reflow, 0);
    e.handle(Input::Type("x".into()));
    assert_eq!(e.cost.reflow, 1);
    for i in [
        Input::Type("\n".into()),
        Input::Undo,
        Input::Type("\n\n".into()),
        Input::Undo,
    ] {
        e.handle(i);
        assert_eq!(snapshot(&e), oracle(&e, false));
    }
    for needle in ["short", "frac"] {
        let at = e.text.raw.find(needle).unwrap();
        e.handle(Input::Select(Selection::at(at)));
        e.handle(Input::Type("z".repeat(50)));
        assert_eq!(snapshot(&e), oracle(&e, false));
        e.handle(Input::Undo);
        e.handle(Input::Select(Selection::at(0)));
        assert_eq!(snapshot(&e), old);
    }
}
#[test]
fn cross_page() {
    let raw = format!("{}a\n\nb\n\nlast", "row\n\n".repeat(16));
    let start = raw.find("a\n").unwrap();
    let end = start + 4;
    let mut e = Editor::new(&raw, true, 0);
    e.arrange(Some(Arrangement::default()));
    let selection = Selection {
        anchor: end,
        active: start,
    };
    e.handle(Input::Select(selection));
    let page = |e: &Editor, i| e.slots[e.at(i)].breaks.as_ref().unwrap().rows[0].page;
    assert!(page(&e, end) > page(&e, start));
    let n = e.parses;
    let pre = "你好".repeat(80);
    let len = pre.len();
    e.handle(Input::Preedit(pre.clone(), Some(0..0)));
    let first = e.caret().unwrap();
    let i = e.at(start);
    let s = &e.slots[i];
    let b = &s.breaks.as_ref().unwrap().rows;
    assert!(b[0].page < b.last().unwrap().page);
    assert_eq!(
        s.geo
            .as_ref()
            .unwrap()
            .projection
            .pieces
            .iter()
            .filter(|p| p.kind == Kind::Transient)
            .count(),
        1
    );
    e.handle(Input::Preedit(pre.clone(), Some(len..len)));
    let last = e.caret().unwrap();
    assert_ne!(first.x, last.x);
    e.handle(Input::Scroll(15.));
    assert!((last.y - e.caret().unwrap().y - 15.).abs() < 0.51);
    e.handle(Input::Cancel);
    assert_eq!(e.text.sel, selection);
    assert_eq!(e.text.raw, raw);
    e.handle(Input::Preedit(pre, None));
    e.handle(Input::Preedit("".into(), None));
    assert_eq!(n, e.parses);
    e.handle(Input::Select(Selection::at(0)));
    e.handle(Input::Commit("你好".into()));
    assert_eq!(e.text.rev, 1);
    let mut expected = raw.clone();
    expected.replace_range(start..end, "你好");
    assert_eq!(e.text.raw, expected);
    e.handle(Input::Undo);
    assert_eq!(e.text.raw, raw);
    assert_eq!(e.text.rev, 2);
}
#[test]
fn progress() {
    let b = Breaks::flow(State::default(), &[PAPER * 2., 0., PAPER - 1., PAPER + 1.]);
    assert_eq!(
        b.rows.iter().map(|p| p.page).collect::<Vec<_>>(),
        [0, 1, 1, 2]
    );
}
