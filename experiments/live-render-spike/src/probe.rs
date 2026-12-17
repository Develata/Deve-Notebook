use super::{Display, measure::*};
use live_render_spike::{editor::*, host::Selection, layout::Cell, pages::Arrangement};
use std::{
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
fn usage() -> (u64, usize, usize, usize) {
    // SAFETY: Both Darwin APIs initialize their output structs. NULL selects all malloc zones.
    unsafe {
        let mut r: libc::rusage = std::mem::zeroed();
        let mut m: libc::malloc_statistics_t = std::mem::zeroed();
        assert_eq!(libc::getrusage(libc::RUSAGE_SELF, &mut r), 0);
        libc::malloc_zone_statistics(std::ptr::null_mut(), &mut m);
        let us = |t: libc::timeval| (t.tv_sec * 1000000 + t.tv_usec as i64) as u64;
        (
            us(r.ru_utime) + us(r.ru_stime),
            r.ru_maxrss as usize,
            m.size_in_use,
            m.max_size_in_use,
        )
    }
}
fn memory(name: &str, e: &Editor) {
    #[cfg(feature = "alloc-probe")]
    {
        crate::alloc_probe::note(name);
        if std::env::args().nth(1).as_deref() == Some("alloc") {
            return;
        }
    }
    sleep(Duration::from_millis(300));
    let (cpu, rss, heap, peak) = usage();
    let sizes: Vec<_> = e
        .slots
        .iter()
        .filter_map(|s| s.geo.as_ref().map(|g| g.bytes()))
        .collect();
    let (_, _, rasters, outline) = e.math.cache_sizes();
    println!(
        "MEM {name} cpu_us={cpu} rss_peak={rss} heap={heap} heap_peak={peak} resident={} geometry={} largest={} layout={} raster={rasters} outline={outline} glyphs={} queue={} {:?}",
        sizes.len(),
        sizes.iter().sum::<usize>(),
        sizes.iter().max().unwrap_or(&0),
        e.math.layout_bytes(),
        e.glyphs.image_cache.len(),
        usize::from(e.pending.is_some()),
        e.math.counters()
    );
    for (cmd, flag) in [("footprint", "-p"), ("vmmap", "--summary")] {
        let out = Command::new(cmd)
            .args([flag, &std::process::id().to_string()])
            .output()
            .unwrap();
        println!("{cmd} {}", out.status);
        for line in String::from_utf8_lossy(&out.stdout).lines().filter(|s| {
            s.to_ascii_lowercase().contains("footprint")
                || s.contains("TOTAL")
                || s.contains("MALLOC")
                || s.contains("IOSurface")
        }) {
            println!("{}", line.trim())
        }
        if !out.status.success() {
            println!("{}", String::from_utf8_lossy(&out.stderr))
        }
    }
}
pub fn setup(d: &mut Display, live: bool, paged: bool) -> Editor {
    let t = Instant::now();
    let mut e = Editor::new(CORPUS, live, 50000);
    let load = t.elapsed();
    let t = Instant::now();
    if paged {
        e.arrange(Some(Arrangement::default()))
    }
    let paging = t.elapsed();
    d.draw(&mut e);
    println!(
        "OPEN live={live} paged={paged} load={load:?} page={paging:?} blocks={} scroll={} caret={:?}",
        e.slots.len(),
        e.scroll,
        e.caret()
    );
    assert!(e.caret().is_some());
    e
}
// Height corrections above the viewport also change the scroll coordinate.
// Use a shared row near the middle of the screen to measure actual movement.
pub struct ScrollWitness {
    base: usize,
    row: usize,
    y: f32,
}
impl ScrollWitness {
    pub fn new(e: &Editor) -> Self {
        let f = e
            .visible
            .iter()
            .min_by(|a, b| {
                let distance = |f: &Fragment| {
                    (f.y + 0.5 * e.slots[f.block].measures[f.row] * f.scale - VIEW / 2.).abs()
                };
                distance(a).total_cmp(&distance(b))
            })
            .expect("visible scroll reference");
        Self {
            base: e.slots[f.block].base,
            row: f.row,
            y: f.y,
        }
    }
    pub fn movement(self, e: &Editor) -> f32 {
        let f = e
            .visible
            .iter()
            .find(|f| e.slots[f.block].base == self.base && f.row == self.row)
            .expect("scroll step lost the reference row");
        self.y - f.y
    }
}
fn series(
    d: &mut Display,
    e: &mut Editor,
    name: &str,
    inputs: impl IntoIterator<Item = Input>,
    interval: u64,
) {
    let mut log = Log::default();
    let start = usage().0;
    let mut min = f32::MAX;
    let mut max = f32::MIN;
    let mut moved = 0;
    let mut drawn = 0;
    let check_scroll = name.starts_with("S2-") || name.ends_with("-S1");
    let mut travel = Vec::with_capacity(120);
    for input in inputs {
        let t = Instant::now();
        let prev = e.scroll;
        let witness = check_scroll.then(|| ScrollWitness::new(e));
        let before = e.math.counters();
        log.input(d, e, input, 0);
        let after = e.math.counters();
        if after.raster_hits + after.rasterizations > before.raster_hits + before.rasterizations {
            drawn += 1;
        }
        if let Some(w) = witness {
            travel.push(w.movement(e));
        }
        let delta = e.scroll - prev;
        min = min.min(delta);
        max = max.max(delta);
        if delta.abs() > 0.01 {
            moved += 1
        }
        if let Some(dt) = Duration::from_millis(interval).checked_sub(t.elapsed()) {
            sleep(dt)
        }
    }
    let cpu = usage().0 - start;
    log.write(name);
    println!(
        "CHECK {name} cpu_us={cpu} n={} moved={moved} min={min} max={max} clipped={} rev={} caret={} hash={} errors={} drawn={drawn} {:?}",
        log.len(),
        e.clipped,
        e.rev.doc,
        e.text.sel.active,
        hash(&e.text.raw),
        e.slots
            .iter()
            .filter_map(|s| s.geo.as_ref())
            .map(|g| g.projection.errors)
            .sum::<usize>(),
        e.math.counters()
    );
    if name.contains("-math-") {
        assert_eq!(drawn, 120);
        assert!(e.caret().is_some() || name.ends_with("S1"));
    }
    if check_scroll {
        let expected = if name.ends_with("-S1") {
            36.
        } else if name.ends_with("return") {
            -220.
        } else {
            220.
        };
        let low = travel.iter().copied().fold(f32::INFINITY, f32::min);
        let high = travel.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        println!("TRAVEL {name} {} {low} {high}", travel.len());
        assert_eq!(travel.len(), 120);
        assert!(travel.iter().all(|d| (d - expected).abs() <= 0.01));
    }
}
pub fn matrix(d: &mut Display, rounds: usize) {
    for r in 0..rounds {
        for k in 0..8 {
            let i = if r % 2 == 0 { k } else { 7 - k };
            let (paged, live, typing) = (i & 4 > 0, i & 2 > 0, i & 1 == 0);
            let name = format!(
                "{}-{}-{}-{}",
                r + 1,
                if paged { "paged" } else { "continuous" },
                if live { "live" } else { "source" },
                if typing { "T1" } else { "S1" }
            );
            let mut e = setup(d, live, paged);
            let key = if typing {
                Input::Type("x".into())
            } else {
                Input::Scroll(36.)
            };
            series(d, &mut e, &name, std::iter::repeat_n(key, 120), 40);
            verify(&e, typing, 120);
        }
    }
}
// Additional cells, separate from the original eight and the native protocol.
// Scalar 50,000 edits the denominator of display formula 096 with its live companion.
pub fn math_matrix(d: &mut Display) {
    let text = dense(true);
    for r in 1..=3 {
        for k in 0..4 {
            let i = if r == 2 { 3 - k } else { k };
            let (paged, typing) = (i >= 2, i % 2 == 0);
            let name = format!(
                "{r}-{}-math-{}",
                if paged { "paged" } else { "continuous" },
                if typing { "T1" } else { "S1" }
            );
            let mut e = Editor::new(&text, true, 50000);
            let byte = e.text.sel.active;
            assert_eq!(e.text.rope.len_chars(), 100000);
            assert!(e.slots[e.at(byte)].mode.companion);
            if paged {
                e.arrange(Some(Arrangement::default()));
            }
            d.draw(&mut e);
            println!(
                "START {name} byte={byte} hash={} {:?}",
                hash(&text),
                e.math.counters()
            );
            assert!(e.math.counters().rasterizations > 0);
            let key = if typing {
                Input::Type("x".into())
            } else {
                Input::Scroll(36.)
            };
            series(d, &mut e, &name, std::iter::repeat_n(key, 120), 40);
            let mut expected = text.clone();
            if typing {
                expected.insert_str(byte, &"x".repeat(120));
            }
            assert_eq!(e.text.sel.active, byte + if typing { 120 } else { 0 });
            assert_eq!(e.text.raw, expected);
            assert_eq!(e.text.rope, expected.as_str());
        }
    }
}
pub fn stress(d: &mut Display) {
    println!(
        "sizes glyph={} cell={} shape_glyph={} shape_span={} line={}",
        size_of::<cosmic_text::LayoutGlyph>(),
        size_of::<Cell>(),
        size_of::<cosmic_text::ShapeGlyph>(),
        size_of::<cosmic_text::ShapeSpan>(),
        size_of::<live_render_spike::layout::Line>()
    );
    {
        let mut e = Editor::new("", true, 0);
        d.draw(&mut e);
        memory("empty", &e);
    }
    {
        let mut e = setup(d, true, false);
        memory("loaded", &e);
        series(
            d,
            &mut e,
            "memory-typing",
            std::iter::repeat_n(Input::Type("x".into()), 120),
            0,
        );
        verify(&e, true, 120);
        memory("typed", &e);
    }
    for unique in [false, true] {
        let text = dense(unique);
        let mut e = Editor::new(&text, true, 44000);
        d.draw(&mut e);
        let begin = e.at(e.text.rope.char_to_byte(44962));
        e.scroll = e.heights.prefix(begin) - 600.;
        e.layout(None, true);
        let label = if unique { "unique" } else { "repeat" };
        for (pass, step) in [("cold", 220.), ("return", -220.), ("warm", 220.)] {
            series(
                d,
                &mut e,
                &format!("S2-{label}-{pass}"),
                std::iter::repeat_n(Input::Scroll(step), 120),
                0,
            );
            if pass == "cold" && unique {
                memory("dense", &e)
            }
        }
        if unique {
            memory("evicted", &e)
        }
    }
    let mut e = setup(d, true, true);
    memory("paged", &e);
    e.arrange(Some(Arrangement {
        columns: 2,
        zoom: 0.45,
        pan: -30.,
    }));
    d.draw(&mut e);
    memory("zoom", &e);
    e.arrange(None);
    d.draw(&mut e);
    memory("restored", &e);
    let s = "abc **bold** [link](url) $x$\n\n# Title\n\n$$\n\\frac{1}{x}\n$$\n\n| a | b |\n|---|---|\n| c | d |\n\nend";
    let mut e = Editor::new(s, true, 0);
    d.draw(&mut e);
    for (case, points) in [
        ("C1", vec![0, 7, 15, 26]),
        (
            "C2",
            vec![
                0,
                s.find("Title").unwrap(),
                s.find("frac").unwrap(),
                s.find(" a |").unwrap(),
            ],
        ),
    ] {
        series(
            d,
            &mut e,
            case,
            points
                .into_iter()
                .cycle()
                .take(120)
                .map(|a| Input::Select(Selection::at(a))),
            0,
        );
    }
    e.handle(Input::Select(Selection::at(0)));
    series(
        d,
        &mut e,
        "T2",
        ["# ", "- ", "$", "`\u{60}\u{60}\n"]
            .into_iter()
            .cycle()
            .take(60)
            .flat_map(|s| [Input::Type(s.into()), Input::Undo]),
        0,
    );
    assert_eq!(e.text.raw, s);
    e.attribution = true;
    series(
        d,
        &mut e,
        "D1",
        (0..120).map(|i| Input::Review((i % 2 == 0).then_some(4..27))),
        0,
    );
    let raw = format!("{}a\n\nb\n\nlast", "row\n\n".repeat(16));
    let mut e = Editor::new(&raw, true, 0);
    e.arrange(Some(Arrangement::default()));
    let a = raw.find("a\n").unwrap();
    e.handle(Input::Select(Selection {
        anchor: a + 4,
        active: a,
    }));
    series(
        d,
        &mut e,
        "I4-synthetic",
        [
            Input::Preedit("你好".repeat(80), Some(480..480)),
            Input::Preedit("".into(), None),
            Input::Commit("你好".into()),
            Input::Undo,
            Input::Select(Selection {
                anchor: a + 4,
                active: a,
            }),
        ]
        .into_iter()
        .cycle()
        .take(120),
        0,
    );
    assert_eq!(e.text.raw, raw);
    series(
        d,
        &mut e,
        "I2-synthetic",
        [Input::Preedit("nihao".into(), Some(3..3)), Input::Cancel]
            .into_iter()
            .cycle()
            .take(120),
        0,
    );
    e.handle(Input::Preedit("zhongguo".into(), Some(2..2)));
    series(
        d,
        &mut e,
        "I3-synthetic",
        [Input::Scroll(18.), Input::Scroll(-18.)]
            .into_iter()
            .cycle()
            .take(120),
        0,
    );
    e.handle(Input::Cancel);
    assert_eq!(e.text.raw, raw);
    let mut e = setup(d, true, true);
    series(
        d,
        &mut e,
        "P1",
        [Input::Type("\n".into()), Input::Undo]
            .into_iter()
            .cycle()
            .take(120),
        0,
    );
    let breaks = |e: &Editor| e.slots.iter().map(|s| s.breaks.clone()).collect::<Vec<_>>();
    let before = breaks(&e);
    series(
        d,
        &mut e,
        "P2",
        [
            Input::Arrange(Arrangement {
                columns: 2,
                zoom: 0.45,
                pan: -24.,
            }),
            Input::Arrange(Arrangement::default()),
        ]
        .into_iter()
        .cycle()
        .take(120),
        0,
    );
    assert_eq!(before, breaks(&e));
    let mut tiny = Editor::new("text\n\n$x$", true, 0);
    tiny.budget = Duration::ZERO;
    series(
        d,
        &mut tiny,
        "forced-fallback",
        [Input::Type("x".into()), Input::Undo]
            .into_iter()
            .cycle()
            .take(120),
        0,
    );
    assert_eq!(tiny.text.raw, "text\n\n$x$");
    if cfg!(feature = "alloc-probe") {
        return;
    }
    let mut e = setup(d, true, false);
    let mut log = Log::default();
    for _ in 0..5 {
        sleep(Duration::from_secs(3));
        log.input(d, &mut e, Input::Type("x".into()), 0)
    }
    verify(&e, true, 5);
    log.write("F1");
}
