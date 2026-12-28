use deve_shell::{PanelId, Shell};
use objc2::{rc::Retained, runtime::AnyObject};
use objc2_core_foundation::*;
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceSRGB};
use objc2_io_surface::*;
use objc2_quartz_core::{CALayer, CATransaction};
use std::ptr;

type Buffer = CFRetained<IOSurfaceRef>;

fn allocate(width: usize, height: usize) -> Option<Buffer> {
    let n = |x: usize| CFNumber::new_i64(x as i64);
    // SAFETY: these system keys and the format's CFNumber values live for
    // the dictionary construction. IOSurface retains its own properties.
    let surface = unsafe {
        let props = CFDictionary::<CFString, CFNumber>::from_slices(
            &[
                kIOSurfaceWidth,
                kIOSurfaceHeight,
                kIOSurfaceBytesPerElement,
                kIOSurfaceBytesPerRow,
                kIOSurfacePixelFormat,
            ],
            &[
                &n(width),
                &n(height),
                &n(4),
                &n(width * 4),
                &n(u32::from_be_bytes(*b"RGBA") as usize),
            ],
        );
        let surface = IOSurfaceRef::new(props.as_opaque())?;
        let color = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?.property_list()?;
        surface.set_value(kIOSurfaceColorSpace, &color);
        surface
    };
    Some(surface)
}

#[test]
fn allocated_surface_carries_srgb() {
    let surface = allocate(64, 64).unwrap();
    // SAFETY: both are immutable system keys.
    unsafe {
        let expected = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))
            .unwrap()
            .property_list()
            .unwrap();
        assert_eq!(surface.value(kIOSurfaceColorSpace).unwrap(), expected);
    }
}

struct Lock<'a>(&'a IOSurfaceRef);
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        // SAFETY: exactly one matching successful lock and no slice left.
        unsafe {
            self.0
                .unlock(IOSurfaceLockOptions::empty(), ptr::null_mut());
        }
    }
}

fn paint(
    id: PanelId,
    surface: &IOSurfaceRef,
    shell: &mut Shell,
    width: usize,
    height: usize,
) -> bool {
    let stride = width * 4;
    let Some(len) = stride.checked_mul(height) else {
        return false;
    };
    if surface.bytes_per_row() != stride
        || len > surface.alloc_size()
        || len > isize::MAX as usize
        || surface.is_in_use()
    {
        return false;
    }
    // SAFETY: live private IOSurface, writable lock, no seed requested.
    if unsafe { surface.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()) } != 0 {
        return false;
    }
    let _lock = Lock(surface);
    // SAFETY: the allocation and stride were checked before slicing. Only
    // the main thread owns this back buffer and the server has released it.
    let bytes =
        unsafe { std::slice::from_raw_parts_mut(surface.base_address().as_ptr().cast(), len) };
    shell.draw(id, bytes, width as u32).is_ok()
}

pub(super) struct Surfaces {
    layer: Retained<CALayer>,
    pub front: Option<Buffer>,
    pub back: Option<Buffer>,
    pub retry: Option<u64>,
    failures: u32,
}

fn transaction(change: impl FnOnce()) {
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    change();
    CATransaction::commit();
}

impl Surfaces {
    pub fn new() -> Self {
        Self {
            layer: CALayer::new(),
            front: None,
            back: None,
            retry: None,
            failures: 0,
        }
    }
    pub fn hide(&mut self) {
        // SAFETY: nil releases contents without installing another object.
        transaction(|| unsafe { self.layer.setContents(None) });
        self.front = None;
        self.back = None;
        self.retry = None;
        self.failures = 0;
    }
    pub fn show(
        &mut self,
        root: &CALayer,
        shell: &mut Shell,
        id: PanelId,
        scale: f64,
        now: u64,
        interval: u64,
    ) {
        let panel = shell.panels()[id as usize];
        if !panel.dirty || self.retry.is_some_and(|t| t > now) {
            return;
        }
        let Some(rect) = panel.frame else {
            self.hide();
            shell.presented(panel);
            return;
        };
        let origin = CGPoint::new(rect.x.into(), rect.y.into());
        let size = CGSize::new(rect.width.into(), rect.height.into());
        let extent = |n: f64| ((n / 64.).ceil() * 64. * scale).ceil() as usize;
        let width = extent(size.width).next_multiple_of(16);
        let height = extent(size.height);
        let visible = (size.height * scale).round() as usize;
        if self
            .back
            .as_ref()
            .is_some_and(|s| s.width() != width || s.height() != height)
        {
            self.back = None;
        }
        if self.back.is_none() {
            self.back = allocate(width, height);
        }
        // A busy buffer needs one refresh. Repeated allocation or
        // drawing failures may last much longer than a display cycle.
        if self.back.as_ref().is_some_and(|s| s.is_in_use()) {
            self.retry = Some(now.saturating_add(interval));
            return;
        }
        let Some(buffer) = self
            .back
            .as_ref()
            .filter(|s| paint(id, s, shell, width, visible))
        else {
            let delay = (interval << self.failures).min(1000);
            self.failures = (self.failures + 1).min(10);
            self.retry = Some(now.saturating_add(delay));
            return;
        };
        self.failures = 0;
        transaction(|| {
            if self.layer.superlayer().is_none() {
                self.layer.setZPosition(if id == PanelId::Field {
                    11.
                } else if id == PanelId::Recovery {
                    9.5
                } else if id == PanelId::Picker {
                    10.
                } else {
                    id as usize as f64
                });
                root.addSublayer(&self.layer);
            }
            self.layer.setFrame(CGRect::new(origin, size));
            self.layer.setContentsScale(scale);
            let part = CGSize::new(
                (size.width * scale).round() / width as f64,
                visible as f64 / height as f64,
            );
            self.layer
                .setContentsRect(CGRect::new(CGPoint::new(0., 0.), part));
            // SAFETY: IOSurface is a supported, toll-free bridged CALayer
            // content type. The front slot and layer both retain it.
            unsafe {
                let obj = &*ptr::from_ref(&**buffer).cast::<AnyObject>();
                self.layer.setContents(Some(obj));
            }
        });
        std::mem::swap(&mut self.front, &mut self.back);
        if shell.idle() {
            self.back = None;
        }
        self.retry = None;
        shell.presented(panel);
    }

    #[cfg(feature = "testkit")]
    pub fn sample(&self) -> Option<Vec<u8>> {
        let s = self.front.as_ref()?;
        // SAFETY: the main thread owns this surface. No mutable slice exists
        // during inspection and the window server only reads the front.
        if unsafe { s.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()) } != 0 {
            return None;
        }
        let _lock = Lock(s);
        // SAFETY: allocation returned by this locked non-planar IOSurface.
        let bytes = unsafe {
            std::slice::from_raw_parts(s.base_address().as_ptr().cast::<u8>(), s.alloc_size())
        };
        Some(bytes.to_owned())
    }
}
