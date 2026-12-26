//! Pixels and the batch a host draws instead. The test faces have known outlines.

use super::pane::{Pane, after, by, caret, resources};
use crate::{
    DisplayList, ExternalState, Layer, Mode, Palette, Scroll, Size,
    raster::{self, Target},
};

pub(super) fn palette() -> Palette {
    Palette {
        paper: [250, 249, 245, 255],
        text: [11, 12, 16, 255],
        faint: [84, 85, 86, 255],
        link: [40, 50, 200, 255],
        code: [90, 23, 130, 255],
        panel: [222, 225, 227, 255],
        rule: [110, 114, 120, 255],
        error: [204, 35, 43, 255],
        accent: [10, 130, 100, 255],
        alerts: [1, 2, 3, 4, 5].map(|x| [x, 33, 45, 255]),
        placeholder: [201, 206, 216, 255],
        floating: [255, 240, 211, 255],
        dimmed: 120,
    }
}

fn list(pane: &Pane) -> DisplayList {
    let mut out = DisplayList::default();
    pane.show().paint(&mut out);
    out
}

fn paint(pane: &Pane, list: &DisplayList, layer: Layer, pixels: &mut [u8]) {
    let target = Target {
        pixels,
        width: pane.size.width() as u32,
        height: pane.size.height() as u32,
        scale: 1.0,
        layer,
    };
    raster::draw(list, &mut pane.res.borrow_mut(), target).unwrap();
}

#[test]
fn a_palette_changes_only_ink_and_the_stamp() {
    let mut pane = Pane::new("Black $x^2$ and [blue](a)", Mode::Preview, 220.0, 48.0);
    let before = pane.update(Scroll::Keep);
    let mut out = list(&pane);
    let glyphs = out.glyphs().to_owned();
    let allocation = out.glyphs().as_ptr();
    let lines = pane.screen();
    let work = pane.view.work();
    let shaped = pane.res.borrow().fonts.work();
    assert!(out.runs().iter().any(|r| r.color == palette().text));
    assert!(out.runs().iter().any(|r| r.color == palette().link));
    pane.settings.palette.text = [239, 240, 242, 255];
    pane.settings.palette.paper = [8, 12, 15, 255];
    let next = pane.update(Scroll::Keep);
    assert_ne!(before.stamp, next.stamp);
    pane.show().paint(&mut out);
    assert_eq!(glyphs, out.glyphs());
    assert_eq!(allocation, out.glyphs().as_ptr());
    assert_eq!(pane.screen(), lines);
    assert_eq!(pane.view.work(), work);
    assert_eq!(pane.res.borrow().fonts.work(), shaped);
    assert!(
        out.runs()
            .iter()
            .any(|r| r.color == pane.settings.palette.text)
    );
    assert!(!out.runs().iter().any(|r| r.color == palette().text));
    assert_eq!(next.stamp, pane.update(Scroll::Keep).stamp);
}

#[test]
fn selections_stand_between_the_paper_and_the_glyphs() {
    let mut pane = Pane::new("x", Mode::Preview, 80.0, 40.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let mut pixels = vec![0; 80 * 40 * 4];
    paint(&pane, &out, Layer::Background, &mut pixels);
    assert!(pixels.chunks_exact(4).all(|p| p == palette().paper));
    let mut rects = Vec::new();
    pane.show().rects(0..1, &mut rects).unwrap();
    assert_eq!(rects.len(), 1);
    let r = rects[0];
    let selection = [50, 130, 255, 255];
    let offset = |x: usize, y: usize| (y * 80 + x) * 4;
    for y in r.y as usize..(r.y + r.height) as usize {
        for x in r.x as usize..(r.x + r.width) as usize {
            let at = offset(x, y);
            pixels[at..at + 4].copy_from_slice(&selection);
        }
    }
    paint(&pane, &out, Layer::Content, &mut pixels);
    let pixel = |x, y| &pixels[offset(x, y)..][..4];
    assert_eq!(pixel(12, 3), selection);
    assert_eq!(pixel(12, 12), palette().text);
    assert_eq!(pixel(15, 12), palette().paper);
}

fn content(pane: &Pane, out: &DisplayList) -> Vec<u8> {
    let mut pixels = vec![0; pane.size.width() as usize * pane.size.height() as usize * 4];
    paint(pane, out, Layer::Content, &mut pixels);
    pixels
}

fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> &[u8] {
    &pixels[4 * (width * y + x)..][..4]
}

/// Read the font back from the list, as a host with another painter would.
fn origins(out: &DisplayList, c: char) -> Vec<[f32; 2]> {
    use cosmic_text::skrifa::{FontRef, MetadataProvider};
    let mut found = Vec::new();
    for run in out.runs() {
        let file = out.font(run.face).unwrap();
        let font = FontRef::from_index((*file.data).as_ref(), file.index).unwrap();
        if let Some(id) = font.charmap().map(c) {
            for g in &out.glyphs()[run.glyphs.clone()] {
                if u32::from(g.id) == id.to_u32() {
                    found.push([g.x, g.y]);
                }
            }
        }
    }
    found
}

#[test]
fn a_ligature_and_a_right_to_left_word_have_the_places_that_rects_gives_them() {
    let text = "fi אב中";
    let mut pane = Pane::new(text, Mode::Preview, 160.0, 60.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let ink = content(&pane, &out);
    assert_eq!(out.glyphs().len(), 5); // one fi, one space, two Hebrew, one Han
    assert!(origins(&out, 'f').is_empty());
    assert!(origins(&out, 'i').is_empty());
    assert_eq!(out.glyphs()[0].x, 10.0);
    assert!(origins(&out, 'ב')[0][0] < origins(&out, 'א')[0][0]);
    for (i, c) in text.char_indices().skip(3) {
        let [x, y] = origins(&out, c)[0];
        let mut rects = Vec::new();
        pane.show().rects(i..i + c.len_utf8(), &mut rects).unwrap();
        assert_eq!(rects[0].x, x);
        assert_eq!(
            pixel(&ink, 160, x.ceil() as usize, y as usize - 1),
            palette().text
        );
    }
}

#[test]
fn the_list_follows_the_screen_and_empties_every_array() {
    let mut pane = Pane::new(
        "- ![cat](cat.png) $x$\n\nword\n\nother\n\nz",
        Mode::Preview,
        180.0,
        40.0,
    );
    pane.update(Scroll::Keep);
    let mut out = list(&pane);
    assert_eq!(out.externals().len(), 1);
    assert!(!out.paths().is_empty() && !out.segments().is_empty());
    assert!(origins(&out, 'z').is_empty());
    pane.update(by(1000.0));
    pane.show().paint(&mut out);
    assert_eq!(origins(&out, 'z').len(), 1);
    assert!(
        out.externals().is_empty() && out.paths().is_empty() && out.segments().is_empty(),
        "{:?} {:?} {:?}",
        pane.screen(),
        out.externals(),
        out.paths()
    );
    // A partially visible row still belongs to this list.
    let letters = pane
        .show()
        .lines()
        .map(|line| line.text.len())
        .sum::<usize>();
    assert_eq!(out.glyphs().len(), letters);
    assert_eq!(out.runs().len(), 1);
    assert_eq!(out.rectangles().len(), 1);
    pane.size = Size::ZERO;
    pane.update(Scroll::Keep);
    pane.show().paint(&mut out);
    assert!(out.order(Layer::Background).is_empty() && out.order(Layer::Content).is_empty());
    assert!(out.glyphs().is_empty() && out.runs().is_empty() && out.rectangles().is_empty());
}

#[test]
fn the_hosts_images_keep_their_ids_and_the_answers_of_the_layout() {
    let text = "a ![b](a.png) c\n\n```mermaid\ngraph\n```";
    let mut pane = Pane::new(text, Mode::Preview, 220.0, 180.0);
    let wanted = pane.update(Scroll::Keep).wanted;
    let mut out = list(&pane);
    let old = out.externals().to_owned();
    assert_eq!(old.len(), 2);
    assert_eq!(old.iter().map(|e| e.id).collect::<Vec<_>>(), wanted);
    assert!(
        old.iter()
            .all(|e| !e.ready && e.rect.width == 50.0 && e.rect.height == 30.0)
    );
    assert_eq!((old[0].rect.x, old[0].rect.y), (17.5, 2.0));
    assert_eq!(old[1].rect.x, 85.0);
    let mut paper = vec![0; 220 * 180 * 4];
    paint(&pane, &out, Layer::Background, &mut paper);
    assert_eq!(pixel(&paper, 220, 25, 15), palette().placeholder);
    let size = Size::new(400.0, 80.0).unwrap();
    assert_eq!(pane.answer(&[ExternalState::Ready { size }]), 2);
    pane.show().paint(&mut out);
    assert_eq!(out.externals(), old);
    pane.update(Scroll::Keep);
    pane.show().paint(&mut out);
    for (e, was) in out.externals().iter().zip(&old) {
        assert_eq!(e.id, was.id);
        assert!(e.ready);
        assert_eq!((e.rect.x, e.rect.width, e.rect.height), (10.0, 200.0, 40.0));
    }
    assert_eq!(out.externals().len(), 2);
    assert!(
        out.rectangles()
            .iter()
            .all(|r| r.color != palette().placeholder)
    );
    assert_eq!(
        pane.answer(&[ExternalState::Blocked, ExternalState::Failed]),
        2
    );
    pane.update(Scroll::Keep);
    pane.show().paint(&mut out);
    assert!(out.externals().is_empty());
    for color in [palette().faint, palette().error] {
        assert!(out.runs().iter().any(|r| r.color == color));
    }
}

#[test]
fn invalid_arguments_never_change_pixels() {
    use raster::Error::{Resources, Scale, Surface};
    let mut pane = Pane::new("x", Mode::Preview, 80.0, 40.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let mut other = resources();
    for (width, height, scale, error) in [
        (0, 1, 1.0, Surface),
        (u32::MAX, u32::MAX, 1.0, Surface),
        (1, 1, 1.0, Surface),
        (2, 2, 1.0, Surface),
        (2, 1, 0.0, Scale),
        (2, 1, -1.0, Scale),
        (2, 1, f32::NAN, Scale),
        (2, 1, f32::INFINITY, Scale),
        (2, 1, f32::MAX, Scale),
        (2, 1, 1.0, Resources),
    ] {
        let mut pixels = [84; 8];
        let target = Target {
            pixels: &mut pixels,
            width,
            height,
            scale,
            layer: Layer::Background,
        };
        let mut res = pane.res.borrow_mut();
        let use_res = if error == Resources {
            &mut other
        } else {
            &mut *res
        };
        assert_eq!(raster::draw(&out, use_res, target), Err(error));
        assert_eq!(pixels, [84; 8]);
    }
}

#[test]
fn a_surface_can_be_larger_or_smaller_than_the_scaled_viewport() {
    let mut pane = Pane::new("x", Mode::Preview, 60.0, 12.0);
    pane.settings.palette.paper = [100, 70, 18, 128];
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let draw = |width, height| {
        let mut bytes = vec![0; 4 * (width * height) as usize];
        for layer in [Layer::Background, Layer::Content] {
            let target = Target {
                pixels: &mut bytes,
                width,
                height,
                layer,
                scale: 2.0,
            };
            raster::draw(&out, &mut pane.res.borrow_mut(), target).unwrap();
        }
        bytes
    };
    let big = draw(130, 40);
    assert_eq!(pixel(&big, 130, 119, 2), [50, 35, 9, 128]);
    assert_eq!(pixel(&big, 130, 120, 2), [0; 4]);
    assert_eq!(pixel(&big, 130, 24, 23), palette().text);
    assert_eq!(pixel(&big, 130, 24, 24), [0; 4]);
    let small = draw(25, 24);
    for y in 0..24 {
        for x in 0..25 {
            let a = pixel(&small, 25, x, y);
            let b = pixel(&big, 130, x, y);
            // A mask can add one rounding step at an antialiased edge.
            if (129..255).contains(&a[3]) {
                assert_eq!(a[3], b[3]);
                assert!(a.iter().zip(b).all(|(c, d)| c.abs_diff(*d) <= 1));
            } else {
                assert_eq!(a, b);
            }
        }
    }
}

#[test]
fn outlines_survive_a_change_of_ink_but_only_with_a_budget() {
    assert_eq!(crate::Limits::default().glyphs, 0);
    let mut reference = None;
    for limit in [1 << 20, 0, 1] {
        let mut pane = Pane::new("xxx $x$", Mode::Preview, 120.0, 40.0);
        let limits = crate::Limits {
            glyphs: limit,
            formulas: if limit == 0 { 1 << 20 } else { 0 },
        };
        *pane.res.borrow_mut() = crate::Resources::new(super::font::fonts(), limits).unwrap();
        pane.update(Scroll::Keep);
        let a = content(&pane, &list(&pane));
        let misses = || pane.res.borrow().glyphs.misses;
        let cold = misses();
        assert!(cold >= 2);
        let b = content(&pane, &list(&pane));
        assert_eq!(a, b);
        assert_eq!(misses(), if limit < 2 { 2 * cold } else { cold });
        assert_eq!(reference.get_or_insert(a), &b);
        pane.settings.palette.text = palette().link;
        pane.update(Scroll::Keep);
        let c = content(&pane, &list(&pane));
        assert_ne!(b, c);
        if limit > 1 {
            assert_eq!(pane.res.borrow().glyphs.misses, cold);
        }
    }
}

#[test]
fn the_strokes_colours_and_baselines_of_a_formula_survive_both_painters() {
    let source = r"$a+\frac{b}{c}+\sqrt{x}+\text{中}+\mathbb{1}$

$$\href{https://example.org}{\colorbox{#41ab72}{x}} + \href{a}{y}$$

$$\begin{array}{c}m\\ \hdashline n\end{array}$$";
    let mut pane = Pane::new(source, Mode::Preview, 400.0, 240.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let [a, b, c, han] = ['a', 'b', 'c', '中'].map(|c| origins(&out, c)[0]);
    assert!(b[1] < a[1] && a[1] < c[1]);
    assert_eq!(a[1], han[1]);
    let bar = out.rectangles().iter().find(|r| {
        r.color == palette().text
            && r.rect.x <= b[0]
            && r.rect.x + r.rect.width >= b[0]
            && b[1] < r.rect.y
            && r.rect.y < c[1]
    });
    assert!(bar.is_some(), "{:?}", out.rectangles());
    assert!(out.paths().iter().any(|p| p.stroke.is_none()));
    assert!(out.paths().iter().any(|p| p.dashed && p.stroke.is_some()));
    assert!(out.runs().iter().any(|r| r.color == palette().link));
    let fixed = [0x41, 0xab, 0x72, 255];
    assert!(out.rectangles().iter().any(|r| r.color == fixed));
    let link = pane.show().links().find(|l| l.target == "a").unwrap();
    let [x, y] = origins(&out, 'y')[0];
    assert!(link.rect.x <= x && x < link.rect.x + link.rect.width);
    assert!(link.rect.y <= y && y <= link.rect.y + link.rect.height);
    let ink = content(&pane, &out);
    assert!(ink.chunks_exact(4).any(|c| c == fixed));
    let blue = |c: &[u8]| c[2] > c[1] && c[2] > c[0];
    assert!(ink.chunks_exact(4).any(blue));
    pane.settings.palette.text = palette().accent;
    pane.update(Scroll::Keep);
    let after = content(&pane, &list(&pane));
    assert_ne!(after, ink);
    assert!(after.chunks_exact(4).any(|c| c == fixed));
}

#[test]
fn only_the_resolved_numbers_and_labels_are_drawn() {
    let source = r"$$\begin{equation}x\label{eq}\end{equation}$$

$\eqref{eq}$";
    let mut pane = Pane::new(source, Mode::Preview, 240.0, 180.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let ones = origins(&out, '1');
    assert_eq!(ones.len(), 2);
    assert!(ones[0][0] > 200.0 && ones[1][0] < 30.0);
    assert!(ones[0][1] < ones[1][1]);
    assert!(origins(&out, 'e').is_empty());
    assert!(!out.runs().iter().any(|r| r.color == palette().error));
    pane.edit(0..0, "$$\\begin{equation}z\\end{equation}$$\n\n");
    pane.update(Scroll::Keep);
    let next = list(&pane);
    assert_eq!(origins(&next, '1').len(), 1);
    assert_eq!(origins(&next, '2').len(), 2);
    assert_eq!(origins(&out, '1'), ones);
}

#[test]
fn missing_characters_and_bad_math_leave_visible_marks() {
    let mut pane = Pane::new("🪻", Mode::Preview, 180.0, 60.0);
    pane.update(Scroll::Keep);
    let out = list(&pane);
    assert!(!out.paths().is_empty());
    assert!(content(&pane, &out).iter().any(|v| *v != 0));
    let mut pane = Pane::new(
        r"$a+\unknown+b$

$\unknown$",
        Mode::Preview,
        280.0,
        120.0,
    );
    pane.update(Scroll::Keep);
    let out = list(&pane);
    assert!(out.runs().iter().any(|r| r.color == palette().text));
    assert!(out.runs().iter().any(|r| r.color == palette().error));
    assert!(out.rectangles().iter().any(|r| r.color == palette().error));
    let rendered = content(&pane, &out);
    assert!(rendered.chunks_exact(4).any(|c| c == palette().error));
}

#[test]
fn previews_keep_their_panel_and_the_last_good_ink() {
    let mut pane = Pane::new(
        r"aaaa $\rule{2em}{3em}$
line underneath",
        Mode::Live,
        220.0,
        120.0,
    );
    pane.selections = vec![caret(after(7))];
    pane.update(Scroll::Keep);
    let area = pane.show().float().unwrap().rect;
    let out = list(&pane);
    let ink = content(&pane, &out);
    let (x, y) = (area.x.ceil() as usize, area.y.ceil() as usize);
    assert_eq!(pixel(&ink, 220, x + 1, y + 5), palette().floating);
    assert_eq!(pixel(&ink, 220, x + 8, y + 8), palette().text);
    let mut pane = Pane::new(r"$$\rule{2em}{3em}$$", Mode::Live, 220.0, 120.0);
    pane.selections = vec![caret(after(3))];
    pane.update(Scroll::Keep);
    let area = pane.show().companion().unwrap().rect;
    let inside = |pane: &Pane| -> [u8; 4] {
        let pixels = content(pane, &list(pane));
        pixel(&pixels, 220, 110, area.y as usize + 12)
            .try_into()
            .unwrap()
    };
    assert_eq!(inside(&pane), palette().text);
    pane.edit(2..pane.doc.text().len() - 2, r"\foo");
    pane.update(Scroll::Keep);
    assert_eq!(
        pane.show().companion().unwrap().state,
        crate::PreviewState::Dimmed
    );
    assert_eq!(inside(&pane)[3], palette().dimmed);
    let mut bad = Pane::new(r"$$\foo$$", Mode::Live, 220.0, 120.0);
    bad.selections = vec![caret(after(3))];
    bad.update(Scroll::Keep);
    let out = list(&bad);
    assert_eq!(
        bad.show().companion().unwrap().state,
        crate::PreviewState::Failed
    );
    assert!(out.paths().iter().any(|p| p.color == palette().error));
}

#[test]
fn the_panels_and_decorations_of_a_page_are_drawn_in_their_layers() {
    let mut pane = Pane::new(
        "> [!TIP]\n> Try `code` with ~~strike~~\n\n- [x] yes\n- [ ] no\n- bullet\n\n---\n\n```rust\nx\n```\n\n|a|b|\n|-|-|\n|c|d|",
        Mode::Preview,
        240.0,
        600.0,
    );
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let p = palette();
    let mut background = vec![0; 240 * 600 * 4];
    paint(&pane, &out, Layer::Background, &mut background);
    let colors = |bytes: &[u8], color| bytes.chunks_exact(4).filter(|c| *c == color).count();
    assert!(colors(&background, p.panel) > 200);
    assert_eq!(colors(&background, p.accent), 0);
    let ink = content(&pane, &out);
    assert_eq!(colors(&ink, p.panel), 0);
    assert!(colors(&ink, p.alerts[1]) > 15);
    assert!(colors(&ink, p.code) > 4);
    assert!(
        out.paths()
            .iter()
            .filter(|path| path.color == p.accent)
            .count()
            >= 4
    );
    assert!(
        out.rectangles()
            .iter()
            .filter(|r| r.color == p.rule)
            .count()
            >= 7
    );
    assert!(out.rectangles().iter().any(|r| r.color == p.text));
}

#[test]
fn a_colour_glyph_keeps_its_own_ink_and_shares_a_face_with_plain_letters() {
    use super::font::Made;
    use crate::{Limits, Resources, Type};
    let mut pane = Pane::new("ab", Mode::Preview, 128.0, 64.0);
    let mut face = Made::new("Mixed", [('a', 500), ('b', 500)]);
    face.has_colours = true;
    let limits = Limits {
        glyphs: 32_768,
        ..Limits::default()
    };
    *pane.res.borrow_mut() = Resources::new(vec![face.font()], limits).unwrap();
    pane.settings.metrics.text = Type::new("Mixed", 40.0, 60.0, 400).unwrap();
    pane.update(Scroll::Keep);
    let out = list(&pane);
    assert_eq!(out.runs().len(), 1);
    let ink = content(&pane, &out);
    let red = pixel(&ink, 128, 16, 40);
    assert!((123..=130).contains(&red[3]), "{red:?}");
    assert!(
        red[0] >= red[3] - 2 && red[0] <= red[3] && red[2] == 0,
        "{red:?}"
    );
    assert_eq!(pixel(&ink, 128, 36, 40), palette().text);
    assert_eq!(content(&pane, &out), ink);
    assert_eq!(pane.res.borrow().glyphs.misses, 2);
    pane.settings.palette.text[3] = 128;
    pane.update(Scroll::Keep);
    let faded = content(&pane, &list(&pane));
    assert!((60..=65).contains(&pixel(&faded, 128, 16, 40)[3]));
    assert_eq!(pane.res.borrow().glyphs.misses, 2);
}

#[test]
fn synthetic_styles_act_on_the_outline() {
    let mut pane = Pane::new("中", Mode::Preview, 120.0, 70.0);
    pane.settings.metrics.text = crate::Type::new("Text", 40.0, 60.0, 400).unwrap();
    pane.update(Scroll::Keep);
    let plain = content(&pane, &list(&pane));
    for (text, bold, slant) in [("**中**", true, false), ("*中*", false, true)] {
        pane.edit(0..pane.doc.text().len(), text);
        pane.update(Scroll::Keep);
        let out = list(&pane);
        let run = &out.runs()[0];
        assert_eq!((run.embolden, run.slant), (bold, slant));
        let styled = content(&pane, &out);
        assert_ne!(styled, plain);
        let total = |ink: &[u8]| ink.chunks_exact(4).map(|c| u64::from(c[3])).sum::<u64>();
        if bold {
            assert!(total(&styled) > total(&plain));
        } else {
            // The top tilts right.
            assert_eq!(pixel(&plain, 120, 50, 39)[3], 0);
            assert!(pixel(&styled, 120, 50, 39)[3] > 0);
        }
    }
}

#[test]
fn adjacent_inline_code_uses_one_unbroken_panel_and_strikes_cover_the_ink() {
    let text = "a `inline` ~~$\\color{red}\\rule{2em}{2em}$~~";
    let mut pane = Pane::new(text, Mode::Preview, 220.0, 60.0);
    pane.settings.palette.panel = [0, 0, 0, 120];
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let panels: Vec<_> = out
        .rectangles()
        .iter()
        .filter(|r| r.color == pane.settings.palette.panel)
        .collect();
    assert_eq!(panels.len(), 1, "{panels:?}");
    assert_eq!(panels[0].rect.width, 36.0);
    let ink = content(&pane, &out);
    let strike = out
        .rectangles()
        .iter()
        .find(|r| r.color == palette().text)
        .unwrap()
        .rect;
    let seen = pixel(
        &ink,
        220,
        (strike.x + strike.width / 2.0) as usize,
        strike.y as usize,
    );
    assert!(seen[0] < 245 && seen[1] > 0, "{seen:?}");
}

#[test]
fn glyph_origins_and_commands_are_self_contained() {
    fn send<T: Send>() {}
    send::<DisplayList>();
    send::<crate::Resources>();
    let out = {
        let mut pane = Pane::new("x ![a](a.png) $\\sqrt{z}$", Mode::Preview, 220.0, 100.0);
        pane.update(Scroll::Keep);
        list(&pane)
    };
    assert_eq!(origins(&out, 'z').len(), 1);
    check_order(&out);
}

fn check_order(out: &DisplayList) {
    use crate::Draw;
    let mut rectangles = vec![false; out.rectangles().len()];
    let (mut runs, mut paths, mut externals) = (0, 0, 0);
    let (mut glyphs, mut segments) = (0, 0);
    let order = out
        .order(Layer::Background)
        .iter()
        .chain(out.order(Layer::Content));
    for &op in order {
        match op {
            Draw::Glyphs(i) => {
                assert_eq!(i, runs);
                runs += 1;
                let run = &out.runs()[i];
                assert!(out.font(run.face).is_some());
                assert!(run.size.is_finite() && run.size > 0.0);
                assert!(!run.glyphs.is_empty());
                assert_eq!(run.glyphs.start, glyphs);
                glyphs = run.glyphs.end;
            }
            Draw::Path(i) => {
                assert_eq!(i, paths);
                paths += 1;
                let path = &out.paths()[i];
                assert_eq!(path.segments.start, segments);
                segments = path.segments.end;
            }
            Draw::Rectangle(i) => {
                assert!(!rectangles[i]);
                rectangles[i] = true;
            }
            Draw::External(i) => {
                assert_eq!(i, externals);
                externals += 1;
            }
            Draw::Clip(i) => assert!(i < rectangles.len()),
        }
    }
    assert!(rectangles.iter().all(|&seen| seen));
    assert_eq!(glyphs, out.glyphs().len());
    assert_eq!(segments, out.segments().len());
    assert_eq!(runs, out.runs().len());
    assert_eq!(paths, out.paths().len());
    assert_eq!(externals, out.externals().len());
    assert!(
        out.glyphs()
            .iter()
            .all(|g| g.x.is_finite() && g.y.is_finite())
    );
}

#[test]
fn varied_pages_have_the_same_pixels_after_reuse() {
    use super::pane::{any_page, any_state, any_touches};
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let inputs = (
        any_page(21),
        any_state(),
        any_touches(),
        1..190u16,
        -80..180i32,
    );
    for _ in 0..40 {
        use proptest::strategy::{Strategy, ValueTree};
        let (text, state, touches, width, scroll) = inputs.new_tree(&mut runner).unwrap().current();
        let mut pane = Pane::new(&text, Mode::Live, width.into(), 92.0);
        pane.update(Scroll::Keep);
        let mut out = list(&pane);
        check_order(&out);
        pane.touch(&touches);
        pane.answer(&[state]);
        pane.update(by(scroll as f32));
        pane.show().paint(&mut out);
        check_order(&out);
        let cold = content(&pane, &out);
        pane.show().paint(&mut out);
        assert_eq!(content(&pane, &out), cold, "{text:?}");
    }
}

#[test]
fn inset_arrows_leave_two_clear_columns_at_40_px_per_em() {
    fn clear(first: &str, space: &str, second: &str) -> usize {
        let source = format!("$${first}{space}{second}$$");
        let mut pane = Pane::new(&source, Mode::Preview, 256.0, 128.0);
        pane.settings.metrics.text = crate::Type::new("Text", 40.0, 48.0, 400).unwrap();
        pane.update(Scroll::Keep);
        let out = list(&pane);
        assert_eq!(out.paths().len(), 2, "{source}");
        assert_eq!(out.glyphs().len(), 2, "{source}");
        let ink = content(&pane, &out);
        let occupied = |&x: &usize| (0..128).any(|y| pixel(&ink, 256, x, y)[3] != 0);
        let mut columns = (0..256).filter(occupied);
        let mut previous = columns.next().expect("ink");
        let mut widest = 0;
        for x in columns {
            widest = widest.max(x - previous - 1);
            previous = x;
        }
        widest
    }

    for (first, second) in [
        (r"\xrightarrow{a}", r"\xleftarrow{b}"),
        (r"\xhookrightarrow{x}", r"\xmapsto{y}"),
    ] {
        let gap = clear(first, "", second);
        assert!(gap >= 2, "{first}{second} left {gap} columns");
        assert!(clear(first, r"\mkern2mu", second) >= 2, "{first}{second}");
        assert!(clear(first, r"\kern0pt", second) <= 1, "{first}{second}");
    }
}

#[test]
fn a_filled_path_and_a_dashed_rule_reach_the_surface() {
    let mut pane = Pane::new(r"$\mathbb{1}$", Mode::Preview, 240.0, 200.0);
    pane.settings.metrics.text = crate::Type::new("Text", 28.0, 40.0, 400).unwrap();
    pane.update(Scroll::Keep);
    let out = list(&pane);
    assert!(out.runs().is_empty());
    assert_eq!(out.paths().len(), 1);
    assert_eq!(out.paths()[0].stroke, None);
    let ink = content(&pane, &out);
    assert!(ink.chunks_exact(4).filter(|c| c[3] > 120).count() > 20);
    pane.edit(
        0..pane.doc.text().len(),
        r"$$\begin{array}{c}m\\ \hdashline n\end{array}$$",
    );
    pane.update(Scroll::Keep);
    let out = list(&pane);
    let rule = out.paths().iter().find(|p| p.dashed).unwrap();
    let [crate::Segment::Move([x, y]), crate::Segment::Line([end, _])] =
        out.segments()[rule.segments.clone()]
    else {
        panic!("expected a horizontal rule");
    };
    let ink = content(&pane, &out);
    let row = y.floor() as usize;
    let alphas: Vec<_> = (x.ceil() as usize..end as usize)
        .map(|i| pixel(&ink, 240, i, row)[3])
        .collect();
    assert!(
        alphas.contains(&0) && alphas.iter().filter(|&&alpha| alpha > 30).count() >= 3,
        "{alphas:?}"
    );
}

#[test]
fn a_new_font_book_cannot_reuse_the_old_positions_or_the_old_glyphs() {
    let mut pane = Pane::new("xx", Mode::Preview, 120.0, 40.0);
    let before = pane.update(Scroll::Keep).stamp;
    let old = list(&pane);
    let face = super::font::Made::new("Text", [('x', 800)]);
    *pane.res.borrow_mut() =
        crate::Resources::new(vec![face.font()], crate::Limits::default()).unwrap();
    assert_ne!(before, pane.update(Scroll::Keep).stamp);
    let next = list(&pane);
    assert_eq!(origins(&old, 'x')[1][0], 15.0);
    assert_eq!(origins(&next, 'x')[1][0], 18.0);
    assert_eq!(pixel(&content(&pane, &next), 120, 25, 12), palette().text);
}
