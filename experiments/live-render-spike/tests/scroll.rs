use live_render_spike::editor::*;
#[test]
fn dense_round_trip() {
    let mut s = CORPUS.to_string();
    let byte = |i| CORPUS.char_indices().nth(i).unwrap().0;
    s.replace_range(
        byte(44962)..byte(54946),
        &"$x_{000}$ 和 $y_{000}$\n\n$$\n\\frac{1}{1+x_{000}^2}\n$$\n\n".repeat(192),
    );
    let mut e = Editor::new(&s, true, 44000);
    let begin = e.at(e.text.rope.char_to_byte(44962));
    e.scroll = e.heights.prefix(begin) - 600.;
    e.layout(None, true);
    e.budget = std::time::Duration::from_secs(100);
    for step in [220., -220., 220.] {
        for _ in 1..=120 {
            let before = e.scroll;
            e.handle(Input::Scroll(step));
            assert!(e.slots.iter().all(|s| s.height.is_finite()));
            assert!((e.scroll - before) * step > 0.);
            assert_eq!(
                e.slots.iter().map(|s| s.height).sum::<f32>(),
                e.heights.prefix(e.slots.len())
            );
        }
    }
}
#[test]
fn code_cjk() {
    let e = Editor::new(
        "a\n\n- registry 头段两行维持 `部分承载`(据实,无谎报)。\n",
        true,
        0,
    );
    let s = &e.slots[2];
    for g in s
        .geo
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .flat_map(|r| &r.lines)
        .flat_map(|l| &l.glyphs)
    {
        assert!(g.w.is_finite());
        assert_ne!(g.glyph_id, 0);
    }
    assert!(s.height.is_finite());
}
