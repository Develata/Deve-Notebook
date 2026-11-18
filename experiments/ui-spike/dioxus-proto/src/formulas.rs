//! RaTeX → self-contained SVG (glyphs as outlines from the embedded KaTeX fonts) → `data:` URI
//! for an `<img>`. The same path works on Blitz (usvg), WebView and DOM.

use base64::Engine as _;
use ratex_layout::{LayoutOptions, layout, to_display_list};
use ratex_parser::parser::parse;
use ratex_svg::{SvgOptions, render_to_svg};

const FORMULAS: &str = include_str!("../../corpus/formulas.txt");

/// One `data:image/svg+xml;base64,…` URI per formula, or why it failed.
pub fn render_all() -> Vec<Result<String, String>> {
    #[cfg(not(target_arch = "wasm32"))]
    let started = std::time::Instant::now();
    let options = SvgOptions {
        font_size: 22.0,
        padding: 4.0,
        stroke_width: 1.0,
        embed_glyphs: true,
        font_dir: String::new(),
    };
    let rendered: Vec<_> = FORMULAS
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|tex| {
            let ast = parse(tex).map_err(|error| format!("parse: {error}"))?;
            let list = to_display_list(&layout(&ast, &LayoutOptions::default()));
            let svg = render_to_svg(&list, &options);
            Ok(format!(
                "data:image/svg+xml;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(svg)
            ))
        })
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!(
        "spike: {} formulas rendered to SVG in {:.2} ms ({} ok)",
        rendered.len(),
        started.elapsed().as_secs_f64() * 1e3,
        rendered.iter().filter(|r| r.is_ok()).count()
    );
    rendered
}
