//! Diagnostic only (cargo feature `snapshot`, never in measured builds): on SIGUSR2, paint the
//! live document with Blitz's own painter into a Vello-CPU image and write it as PNG to
//! `$SPIKE_SNAPSHOT` (default `snapshot.png` in the cwd). Lets the prototype be inspected
//! without Screen Recording permission.

use std::cell::Cell;
use std::ffi::c_void;

use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::BaseDocument;

thread_local! {
    static REQUESTED: Cell<bool> = const { Cell::new(false) };
}

extern "C" fn on_signal(_context: *mut c_void) {
    REQUESTED.with(|flag| flag.set(true));
    super::shell::wake();
}

pub fn install() {
    if let Err(error) = super::signals::on_main_queue(libc::SIGUSR2, on_signal) {
        eprintln!("spike snapshot: {error}");
    }
}

/// True once per SIGUSR2; the caller then requests a redraw and calls [`write`].
pub fn take_request() -> bool {
    REQUESTED.with(|flag| flag.replace(false))
}

pub fn write(doc: &BaseDocument) {
    let viewport = doc.viewport();
    let (width, height) = viewport.window_size;
    let scale = viewport.scale_f64();
    let mut renderer = VelloCpuImageRenderer::new(width, height);
    let mut pixels = Vec::new();
    renderer.render_to_vec(
        |painter| blitz_paint::paint_scene(painter, doc, scale, width, height),
        &mut pixels,
    );
    let path = std::env::var("SPIKE_SNAPSHOT").unwrap_or_else(|_| "snapshot.png".into());
    let result = std::fs::File::create(&path)
        .map_err(|e| e.to_string())
        .and_then(|file| {
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
            writer.write_image_data(&pixels).map_err(|e| e.to_string())
        });
    match result {
        Ok(()) => eprintln!("spike snapshot: {path} ({width}x{height})"),
        Err(error) => eprintln!("spike snapshot: {path}: {error}"),
    }
}
