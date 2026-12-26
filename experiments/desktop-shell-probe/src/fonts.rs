//! Does Core Text name the files of the system's fonts, and does deve-render
//! draw Chinese, code and formulas with them, mapped and not copied?

use deve_render::{Type, raster, *};
use objc2::MainThreadMarker;
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFURL};
use objc2_core_text::*;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;

const SOURCE: &str = "# 随机图与大偏差 Large deviations

设 $G(n,p)$ 是随机图，**三角形**的个数记为 $T$。Typing `cargo test` 很快 😀。

$$\\lim_{n\\to\\infty} \\frac{1}{n^2}\\log P(T \\ge (1+\\delta)\\,E T) = -\\phi(\\delta)$$

- [x] 打开仓库
- [ ] 写作

| 名称 | 值 |
|---|---|
| 边 | $\\binom n2 p$ |
";

fn text(font: &CTFont, key: &CFString) -> Option<String> {
    let value = unsafe { font.attribute(key)? };
    value.downcast_ref::<CFString>().map(|s| s.to_string())
}

/// The file, the place of the face in it, and the name of its family.
fn face(font: &CTFont) -> Option<(PathBuf, u32, String)> {
    let url = unsafe { font.attribute(kCTFontURLAttribute)? };
    let url = url.downcast_ref::<CFURL>()?;
    let name = text(font, unsafe { kCTFontNameAttribute })?;
    let family = text(font, unsafe { kCTFontFamilyNameAttribute })?;
    let all = unsafe { CTFontManagerCreateFontDescriptorsFromURL(url)? };
    let all = unsafe { CFRetained::cast_unchecked::<CFArray<CTFontDescriptor>>(all) };
    let index = all.iter().position(|d| {
        let own = unsafe { d.attribute(kCTFontNameAttribute) };
        let own = own.and_then(|n| n.downcast_ref::<CFString>().map(|n| n.to_string()));
        own.as_ref() == Some(&name)
    });
    let path = url.to_file_path()?;
    println!("{name}, {family}: {path:?}, {index:?} of {}", all.len());
    // Core Text also counts the named instances of a variable font.
    let mut magic = [0; 4];
    File::open(&path).ok()?.read_exact(&mut magic).ok()?;
    let index = if magic == *b"ttcf" { index? } else { 0 };
    Some((path, u32::try_from(index).ok()?, family))
}

fn settings(body: &str, code: &str) -> Settings {
    let ty =
        |family: &str, size: f32, line: f32, weight| Type::new(family, size, line, weight).unwrap();
    let length = |x: f32| Length::new(x).unwrap();
    Settings {
        flow: Flow::Scroll,
        palette: Palette {
            paper: [250, 249, 245, 255],
            text: [33, 30, 25, 255],
            faint: [104, 99, 90, 255],
            link: [36, 84, 160, 255],
            code: [90, 40, 110, 255],
            panel: [240, 237, 229, 255],
            rule: [220, 214, 203, 255],
            error: [166, 58, 40, 255],
            accent: [52, 107, 68, 255],
            alerts: [[104, 99, 90, 255]; 5],
            placeholder: [229, 224, 214, 255],
            floating: [255, 255, 255, 255],
            dimmed: 120,
        },
        mode: Mode::Live,
        table: TableSource::Cell,
        metrics: Metrics {
            text: ty(body, 16.0, 26.0, 400),
            code: ty(code, 14.0, 22.0, 400),
            headings: [26.0, 20.0, 17.0, 16.0, 16.0, 16.0].map(|s| ty(body, s, s * 1.4, 700)),
            gap: length(12.0),
            indent: length(24.0),
            padding: length(8.0),
            space: length(2.0),
            placeholder: Size::new(320.0, 180.0).unwrap(),
            margin: length(40.0),
            column: length(720.0),
        },
        macros: "".into(),
        alerts: ["Note", "Tip", "Important", "Warning", "Caution"].map(Into::into),
    }
}

pub fn run(_mtm: MainThreadMarker) {
    let named = |n: &'static str| unsafe {
        CTFont::with_name(&CFString::from_static_str(n), 14.0, std::ptr::null())
    };
    let ui = unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::System, 14.0, None) };
    let (mut fonts, mut families) = (Vec::new(), Vec::new());
    for font in [
        ui.expect("the font of the system"),
        named("PingFangSC-Regular"),
        named("Menlo-Regular"),
        named("AppleColorEmoji"),
    ] {
        let (path, index, family) = face(&font).expect("a file and a face");
        let map = unsafe { memmap2::Mmap::map(&File::open(&path).unwrap()).unwrap() };
        let one = Font {
            data: Arc::new(map),
            index,
        };
        match Resources::new(vec![one.clone()], Limits::default()) {
            Ok(_) => fonts.push(one),
            Err(e) => println!("  refused: {e}"),
        }
        families.push(family);
    }

    let settings = settings(&families[0], &families[2]);
    let store = Limits {
        formulas: 1 << 22,
        glyphs: 1 << 22,
    };
    let mut res = Resources::new(fonts, store).unwrap();
    let doc = Document::new(SOURCE.into(), TextRevision(0)).unwrap();
    let mut view = View::new(&doc);
    let (w, h) = (800u32, 460u32);
    let input = Input {
        now: Millis(0),
        revision: doc.revision(),
        settings: &settings,
        viewport: Size::new(w as f32, h as f32).unwrap(),
        scroll: Scroll::Keep,
        selections: &[],
        pointer_down: false,
        reveal: &[],
    };
    let report = view.update(&doc, &mut res, &input).unwrap();
    let mut list = DisplayList::default();
    let layout = view.layout(&doc, &report.stamp).unwrap();
    layout.paint(&mut list);
    let mut pixels = vec![0u8; (w * h * 16) as usize];
    for layer in [Layer::Background, Layer::Content] {
        let target = raster::Target {
            pixels: &mut pixels,
            width: w * 2,
            height: h * 2,
            scale: 2.0,
            layer,
        };
        raster::draw(&list, &mut res, target).unwrap();
    }
    let path = std::env::args().nth(2).unwrap_or_else(|| "page.png".into());
    let mut out = png::Encoder::new(File::create(&path).unwrap(), w * 2, h * 2);
    out.set_color(png::ColorType::Rgba);
    let mut out = out.write_header().unwrap();
    out.write_image_data(&pixels).unwrap();
    println!("{} runs of glyphs, written to {path}", list.runs().len());
}
