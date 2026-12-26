//! Fonts made for the tests, with sizes that a test can state.

use std::sync::Arc;

use crate::fonts::{Font, FontData};

/// What a font has. One em is 1,000 units.
#[derive(Clone, Debug)]
pub(crate) struct Made {
    pub family: &'static str,
    pub weight: u16,
    pub slanted: bool,
    pub em: u16,
    /// Above and below the baseline.
    pub height: (i16, i16),
    /// Characters and their widths, in any order.
    pub signs: Vec<(char, u16)>,
    /// Two signs that are drawn as one, and its width.
    pub ligature: Option<(char, char, u16)>,
    pub has_colours: bool,
}

impl Made {
    pub fn new(family: &'static str, signs: impl IntoIterator<Item = (char, u16)>) -> Self {
        Self {
            family,
            weight: 400,
            slanted: false,
            em: 1000,
            height: (800, -200),
            signs: signs.into_iter().collect(),
            ligature: None,
            has_colours: false,
        }
    }

    pub fn font(&self) -> Font {
        let data: FontData = Arc::new(self.bytes());
        Font { data, index: 0 }
    }

    /// A TrueType file. Every sign is a filled rectangle as wide as it is and as
    /// high as its number among the signs, so no two look the same.
    pub fn bytes(&self) -> Vec<u8> {
        let mut signs = self.signs.clone();
        signs.sort_unstable();
        signs.dedup_by_key(|s| s.0);
        // Glyph 0 is the one for a missing character, the last one the ligature.
        let mut widths = vec![500];
        widths.extend(signs.iter().map(|s| s.1));
        widths.extend(self.ligature.map(|l| l.2));
        let count = widths.len() as u16;
        let glyph_of = |c: char| 1 + signs.iter().position(|s| s.0 == c).unwrap() as u16;

        let mut head = Out::default();
        head.u32(0x0001_0000).u32(0).u32(0).u32(0x5F0F_3CF5);
        head.u16(0).u16(self.em).u32(0).u32(0).u32(0).u32(0);
        head.i16(0).i16(self.height.1).i16(2000).i16(self.height.0);
        head.u16(0).u16(8).i16(2).i16(1).i16(0);
        let mut hhea = Out::default();
        hhea.u32(0x0001_0000).i16(self.height.0).i16(self.height.1);
        hhea.i16(0).u16(2000).i16(0).i16(0).i16(0).i16(1).i16(0);
        hhea.i16(0).u32(0).u32(0).i16(0).u16(count);
        let mut maxp = Out::default();
        maxp.u32(0x0001_0000).u16(count).u16(4).u16(1);
        for _ in 0..11 {
            maxp.u16(0);
        }
        let mut os2 = Out::default();
        os2.u16(0).i16(500).u16(self.weight).u16(5).u16(0);
        for _ in 0..26 {
            os2.u16(0);
        }
        let plain = !self.slanted && self.weight == 400;
        os2.u16(u16::from(self.slanted) | u16::from(plain) << 6);
        os2.u16(0).u16(0).i16(self.height.0).i16(self.height.1);
        os2.i16(0)
            .u16(self.height.0 as u16)
            .u16(self.height.1.unsigned_abs());
        let mut post = Out::default();
        post.u32(0x0003_0000).u32(0).i16(-100).i16(50);
        for _ in 0..5 {
            post.u32(0);
        }
        let (mut hmtx, mut glyf, mut loca) = (Out::default(), Out::default(), Out::default());
        for (i, width) in widths.iter().enumerate() {
            hmtx.u16(*width).i16(0);
            loca.u32(glyf.0.len() as u32);
            let (right, top) = (*width as i16, 100 + 10 * (i as i16 % 60));
            glyf.i16(1).i16(0).i16(0).i16(right).i16(top);
            glyf.u16(3).u16(0).u32(0x0101_0101);
            glyf.i16(0).i16(0).i16(right).i16(0);
            glyf.i16(0).i16(top).i16(0).i16(-top);
            glyf.u16(0);
        }
        loca.u32(glyf.0.len() as u32);
        let mut cmap = Out::default();
        cmap.u16(0).u16(1).u16(3).u16(10).u32(12);
        cmap.u16(12).u16(0).u32(16 + 12 * signs.len() as u32);
        cmap.u32(0).u32(signs.len() as u32);
        for (c, _) in &signs {
            cmap.u32(*c as u32)
                .u32(*c as u32)
                .u32(u32::from(glyph_of(*c)));
        }
        let family: Vec<u16> = self.family.encode_utf16().collect();
        let len = 2 * family.len() as u16;
        let mut name = Out::default();
        name.u16(0).u16(2).u16(6 + 2 * 12);
        for id in [1, 6] {
            name.u16(3).u16(1).u16(0x409).u16(id).u16(len).u16(0);
        }
        for unit in family {
            name.u16(unit);
        }
        let mut tables = vec![
            (*b"OS/2", os2),
            (*b"cmap", cmap),
            (*b"glyf", glyf),
            (*b"head", head),
            (*b"hhea", hhea),
            (*b"hmtx", hmtx),
            (*b"loca", loca),
            (*b"maxp", maxp),
            (*b"name", name),
            (*b"post", post),
        ];
        if let Some((a, b, _)) = self.ligature {
            let mut gsub = Out::default();
            gsub.u16(1).u16(0).u16(10).u16(30).u16(44);
            // One script, one feature, one lookup.
            gsub.u16(1).tag(b"DFLT").u16(8).u16(4).u16(0);
            gsub.u16(0).u16(0xFFFF).u16(1).u16(0);
            gsub.u16(1).tag(b"liga").u16(8).u16(0).u16(1).u16(0);
            gsub.u16(1).u16(4);
            gsub.u16(4).u16(0).u16(1).u16(8);
            gsub.u16(1).u16(8).u16(1).u16(14);
            gsub.u16(1).u16(1).u16(glyph_of(a));
            gsub.u16(1).u16(4);
            gsub.u16(count - 1).u16(2).u16(glyph_of(b));
            tables.insert(0, (*b"GSUB", gsub));
        }
        if self.has_colours {
            let mut colr = Out::default();
            // One layer in the first glyph. All the rest are plain outlines.
            colr.u16(0).u16(1).u32(14).u32(20).u16(1);
            colr.u16(1).u16(0).u16(1).u16(1).u16(0);
            let mut cpal = Out::default();
            // One palette with one translucent red in BGRA order.
            cpal.u16(0)
                .u16(1)
                .u16(1)
                .u16(1)
                .u32(14)
                .u16(0)
                .u32(0x0020_ff80);
            tables.insert(0, (*b"COLR", colr));
            tables.insert(0, (*b"CPAL", cpal));
        }
        tables.sort_by_key(|t| t.0);
        let mut file = Out::default();
        file.u32(0x0001_0000).u16(tables.len() as u16);
        file.u16(0).u16(0).u16(0);
        let mut at = 12 + 16 * tables.len();
        for (tag, table) in &tables {
            file.tag(tag)
                .u32(0)
                .u32(at as u32)
                .u32(table.0.len() as u32);
            at += table.0.len().next_multiple_of(4);
        }
        for (_, table) in tables {
            file.0.extend(table.0);
            while file.0.len() % 4 != 0 {
                file.0.push(0);
            }
        }
        file.0
    }
}

/// Numbers with the high byte first.
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn tag(&mut self, tag: &[u8; 4]) -> &mut Self {
        self.0.extend(tag);
        self
    }

    fn u16(&mut self, n: u16) -> &mut Self {
        self.0.extend(n.to_be_bytes());
        self
    }

    fn i16(&mut self, n: i16) -> &mut Self {
        self.0.extend(n.to_be_bytes());
        self
    }

    fn u32(&mut self, n: u32) -> &mut Self {
        self.0.extend(n.to_be_bytes());
        self
    }
}

/// Every sign of ASCII but the controls: a blank is 250 wide, a letter or a
/// digit 500, and anything else 300.
pub(crate) fn ascii() -> impl Iterator<Item = (char, u16)> {
    (' '..='~').map(|c| {
        let width = match c {
            ' ' => 250,
            _ if c.is_ascii_alphanumeric() => 500,
            _ => 300,
        };
        (c, width)
    })
}

/// The fonts of most tests. `Text` has ASCII with four faces, a mark without a
/// width, and the ligature `fi` of 800. `Code` has ASCII, each 600 wide.
/// `Hebrew` has its letters, 600 wide, and `Han` has 〇一二…中文 and marks of
/// Chinese, 1,000 wide.
pub(crate) fn fonts() -> Vec<Font> {
    let text = |weight, slanted| {
        let mark = [('\u{301}', 0), ('\u{e9}', 500), ('\u{a0}', 250)];
        Made {
            weight,
            slanted,
            ligature: Some(('f', 'i', 800)),
            ..Made::new("Text", ascii().chain(mark))
        }
    };
    let code = Made {
        height: (900, -300),
        ..Made::new("Code", (' '..='~').map(|c| (c, 600)))
    };
    let hebrew = Made::new("Hebrew", ('\u{5d0}'..='\u{5ea}').map(|c| (c, 600)));
    let han = "中文字一二三四五，。（）".chars().map(|c| (c, 1000));
    [
        text(400, false),
        text(700, false),
        text(400, true),
        code,
        hebrew,
        Made::new("Han", han),
    ]
    .iter()
    .map(Made::font)
    .collect()
}
