//! Does Core Animation show an IOSurface in the byte order of tiny-skia, with
//! rows padded to 64 bytes? Drawn by CARenderer into a texture, not on screen.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{Encode, Encoding, MainThreadMarker, class, msg_send, sel};
use objc2_core_foundation::*;
use objc2_core_graphics::CGColor;
use objc2_io_surface::*;
use objc2_quartz_core::{CALayer, CATransaction};
use std::ffi::c_void;

const WIDTH: usize = 100;
const HEIGHT: usize = 40;
const PADDED: usize = WIDTH.next_multiple_of(16);
const CANVAS: usize = 128;

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    fn MTLCreateSystemDefaultDevice() -> *mut AnyObject;
}

#[repr(C)]
struct Region([usize; 6]);

const THREE: Encoding = Encoding::Struct("?", &[usize::ENCODING; 3]);
unsafe impl Encode for Region {
    const ENCODING: Encoding = Encoding::Struct("?", &[THREE, THREE]);
}

fn rect(width: usize) -> CGRect {
    let size = CGSize::new(width as f64, HEIGHT as f64);
    CGRect::new(CGPoint::new(0.0, 0.0), size)
}

/// The first rows in memory are red, the others green, the padding is blue. One
/// column is red at half opacity, premultiplied.
fn surface(format: &[u8; 4]) -> Option<CFRetained<IOSurfaceRef>> {
    let n = |n: usize| CFNumber::new_i64(n as i64);
    let code = CFNumber::new_i64(i64::from(u32::from_be_bytes(*format)));
    let properties = unsafe {
        CFDictionary::<CFString, CFNumber>::from_slices(
            &[
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfaceBytesPerRow,
                kIOSurfacePixelFormat,
            ],
            &[&n(PADDED), &n(HEIGHT), &n(4), &n(PADDED * 4), &code],
        )
    };
    let surface = unsafe { IOSurfaceRef::new(properties.as_opaque())? };
    assert_eq!(surface.bytes_per_row(), PADDED * 4, "rows without a gap");
    unsafe {
        surface.lock(IOSurfaceLockOptions::empty(), std::ptr::null_mut());
        let base = surface.base_address().as_ptr().cast::<u8>();
        let bytes = std::slice::from_raw_parts_mut(base, PADDED * 4 * HEIGHT);
        for (i, pixel) in bytes.chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(match (i % PADDED < WIDTH, i / PADDED < HEIGHT / 2) {
                (false, _) => &[0, 0, 255, 255],
                _ if i % PADDED == 50 => &[128, 0, 0, 128],
                (true, true) => &[255, 0, 0, 255],
                (true, false) => &[0, 255, 0, 255],
            });
        }
        surface.unlock(IOSurfaceLockOptions::empty(), std::ptr::null_mut());
    }
    Some(surface)
}

unsafe fn shown(surface: &IOSurfaceRef) -> Vec<u8> {
    unsafe {
        let device = MTLCreateSystemDefaultDevice();
        assert!(!device.is_null(), "no Metal device");
        // 70 is RGBA8Unorm. 5 is ShaderRead and RenderTarget, 0 shared storage.
        let d: Retained<AnyObject> = msg_send![
            class!(MTLTextureDescriptor),
            texture2DDescriptorWithPixelFormat: 70usize,
            width: CANVAS,
            height: HEIGHT,
            mipmapped: false
        ];
        let _: () = msg_send![&*d, setUsage: 5usize];
        let _: () = msg_send![&*d, setStorageMode: 0usize];
        let texture: Retained<AnyObject> = msg_send![&*device, newTextureWithDescriptor: &*d];

        let (root, layer) = (CALayer::new(), CALayer::new());
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        root.setFrame(rect(CANVAS));
        root.setGeometryFlipped(true);
        layer.setFrame(rect(WIDTH));
        let part = CGSize::new(WIDTH as f64 / PADDED as f64, 1.0);
        layer.setContentsRect(CGRect::new(CGPoint::new(0.0, 0.0), part));
        let contents = &*std::ptr::from_ref(surface).cast::<AnyObject>();
        layer.setContents(Some(contents));
        let (white, black) = (
            CGColor::new_srgb(1., 1., 1., 1.),
            CGColor::new_srgb(0., 0., 0., 1.),
        );
        root.setBackgroundColor(Some(&white));
        root.addSublayer(&layer);
        // Right of the surface, at the top of the root.
        let mark = CALayer::new();
        mark.setFrame(CGRect::new(CGPoint::new(110., 0.), CGSize::new(10., 10.)));
        mark.setBackgroundColor(Some(&black));
        root.addSublayer(&mark);

        let renderer: Retained<AnyObject> = msg_send![
            class!(CARenderer),
            rendererWithMTLTexture: &*texture,
            options: None::<&AnyObject>
        ];
        // It draws what is committed after it got the layer.
        let _: () = msg_send![&*renderer, setLayer: &*root];
        let _: () = msg_send![&*renderer, setBounds: rect(CANVAS)];
        CATransaction::commit();
        CATransaction::flush();
        // The time stamp is null, so its type does not matter.
        let begin: unsafe extern "C-unwind" fn(&AnyObject, Sel, f64, *mut c_void) =
            std::mem::transmute(objc2::ffi::objc_msgSend as *const c_void);
        begin(
            &renderer,
            sel!(beginFrameAtTime:timeStamp:),
            0.0,
            std::ptr::null_mut(),
        );
        let _: () = msg_send![&*renderer, addUpdateRect: rect(CANVAS)];
        let _: () = msg_send![&*renderer, render];
        let _: () = msg_send![&*renderer, endFrame];

        // The renderer has a queue of its own. Wait at most a second for it.
        let mut bytes = vec![0u8; CANVAS * 4 * HEIGHT];
        for _ in 0..100 {
            let _: () = msg_send![
                &*texture,
                getBytes: bytes.as_mut_ptr().cast::<c_void>(),
                bytesPerRow: CANVAS * 4,
                fromRegion: Region([0, 0, 0, CANVAS, HEIGHT, 1]),
                mipmapLevel: 0usize
            ];
            if bytes.iter().any(|&b| b != 0) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        bytes
    }
}

pub fn run(_mtm: MainThreadMarker) {
    for format in [b"RGBA", b"BGRA"] {
        let name = std::str::from_utf8(format).unwrap();
        let Some(surface) = surface(format) else {
            println!("{name}: no such surface");
            continue;
        };
        let bytes = unsafe { shown(&surface) };
        let at = |x: usize, y: usize| &bytes[(y * CANVAS + x) * 4..][..4];
        // Whether rows of the texture run up is told by the mark.
        let top = if at(115, 5) == [0, 0, 0, 255] { 5 } else { 35 };
        println!(
            "{name}: top is row {top}. first rows {:?}, last column {:?}, beyond {:?}, half opaque {:?}, last rows {:?}",
            at(5, top),
            at(WIDTH - 1, top),
            at(WIDTH + 2, top),
            at(50, top),
            at(5, 40 - top)
        );
    }
}
