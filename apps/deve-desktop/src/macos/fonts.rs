use deve_shell::{Font, Shell};
use objc2_core_foundation::CFRange;
use objc2_core_foundation::{CFArray, CFRetained, CFString, CFURL};
use objc2_core_text::*;
use std::{collections::HashSet, ptr::NonNull};
use std::{fs::File, os::unix::fs::MetadataExt, sync::Arc};

fn load(font: &CTFont) -> Option<Font> {
    // SAFETY: Core Text constants are immutable. Check the returned CF type.
    let url = unsafe { font.attribute(kCTFontURLAttribute)? };
    let url = url.downcast_ref::<CFURL>()?;
    let path = url.to_file_path()?.canonicalize().ok()?;
    // PingFang may live in a versioned system asset, off the sealed volume.
    let asset = path
        .strip_prefix("/System/Library/AssetsV2")
        .ok()
        .and_then(|p| p.iter().next()?.to_str())
        .is_some_and(|name| name.starts_with("com_apple_MobileAsset_Font"));
    if !path.starts_with("/System/Library/Fonts") && !asset {
        return None;
    }
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file()
        || (asset && meta.uid() == deve_local::key_file::uid())
        || (!asset && meta.uid() != 0)
        || meta.mode() & 0o022 != 0
    {
        return None;
    }
    // SAFETY: sealed system files and versioned, system-managed font assets
    // are replaced, not edited in place. No user-writable font is mapped.
    let data = unsafe { memmap2::Mmap::map(&file).ok()? };
    let index = if data.starts_with(b"ttcf") {
        // SAFETY: this API returns an array of CTFontDescriptor objects.
        let (name, all) = unsafe {
            let name = font.attribute(kCTFontNameAttribute)?;
            let all = CTFontManagerCreateFontDescriptorsFromURL(url)?;
            (
                name,
                CFRetained::cast_unchecked::<CFArray<CTFontDescriptor>>(all),
            )
        };
        let name = name.downcast_ref::<CFString>()?;
        let i = all.iter().position(|d| {
            // SAFETY: name is a Core Text descriptor key, checked below.
            let value = unsafe { d.attribute(kCTFontNameAttribute) };
            value.as_ref().and_then(|v| v.downcast_ref::<CFString>()) == Some(name)
        })?;
        u32::try_from(i).ok()?
    } else {
        0
    };
    Some(Font {
        data: Arc::new(data),
        index,
    })
}

pub(super) struct Faces {
    faces: Vec<(CFRetained<CTFont>, Font)>,
    tried: HashSet<char>,
}

impl Faces {
    pub fn system() -> Self {
        // SAFETY: null transform means identity. Static names stay valid.
        let named = |name| unsafe {
            CTFont::with_name(&CFString::from_static_str(name), 16., std::ptr::null())
        };
        // SAFETY: valid UI font type, using the default language.
        let ui = unsafe { CTFont::new_ui_font_for_language(CTFontUIFontType::System, 16., None) };
        let faces = ui
            .into_iter()
            .chain(["PingFangSC-Regular", "Menlo-Regular", "AppleColorEmoji"].map(named))
            .filter_map(|font| load(&font).map(|file| (font, file)))
            .collect();
        Self {
            faces,
            tried: HashSet::new(),
        }
    }
    pub fn files(&self) -> Vec<Font> {
        self.faces.iter().map(|(_, f)| f.clone()).collect()
    }
    pub fn resolve(&mut self, shell: &mut Shell) {
        let before = self.faces.len();
        if before == 0 {
            return;
        }
        for c in shell.lines().flat_map(str::chars) {
            if c.is_ascii() || c == '\u{fffc}' || !self.tried.insert(c) {
                continue;
            }
            let mut units = [0; 2];
            let len = c.encode_utf16(&mut units).len() as isize;
            let covers = |(face, _): &(CFRetained<CTFont>, Font)| {
                let mut glyphs = [0u16; 2];
                // SAFETY: both buffers have room for the one or two UTF-16 units.
                unsafe {
                    face.glyphs_for_characters(
                        NonNull::new(units.as_ptr().cast_mut()).unwrap(),
                        NonNull::new(glyphs.as_mut_ptr()).unwrap(),
                        len,
                    )
                }
            };
            if self.faces.iter().any(covers) {
                continue;
            }
            let text = CFString::from_str(&c.to_string());
            // SAFETY: the range covers precisely this CFString in UTF-16.
            let face = unsafe { self.faces[0].0.for_string(&text, CFRange::new(0, len)) };
            if let Some(file) = load(&face) {
                let candidate = (face, file);
                if covers(&candidate) {
                    self.faces.push(candidate);
                }
            }
        }
        if before != self.faces.len() && shell.set_fonts(self.files()).is_err() {
            self.faces.truncate(before);
        }
    }
}
