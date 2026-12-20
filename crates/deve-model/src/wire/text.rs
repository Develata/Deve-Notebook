//! Packed `list<Text>` fields.
use super::*;
use crate::json::parse;

/// Ordered strings sharing one UTF-8 buffer. Equal offsets preserve empty items.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TextList {
    data: String,
    ends: Vec<u32>,
}

impl TextList {
    /// Number of strings, including empty ones.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether the list contains no strings.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Borrow the strings in wire order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &str> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let item = &self.data[start..end as usize];
            start = end as usize;
            item
        })
    }

    pub(super) fn read(raw: Raw<'_>, max_width: Option<usize>) -> Result<Self> {
        let mut bytes = 0;
        let mut width = 2; // Brackets.
        let items = decode::scan(raw, |index, item| {
            width += 2 + usize::from(index != 0);
            parse::unescape(parse::string(item)?, |part| {
                bytes += part.len();
                if max_width.is_some() {
                    width += part.encoded_len() - 2;
                }
            })
        })?;
        // Even the last element's type or surrogate error precedes Length.
        if max_width.is_some_and(|limit| width > limit) || bytes > u32::MAX as usize {
            return Err(ParamRule::Length.into());
        }
        let mut data = String::with_capacity(bytes);
        let ends = items.map(|item| {
            parse::unescape(parse::string(item)?, |part| data.push_str(part))?;
            Ok(data.len() as u32)
        })?;
        Ok(Self { data, ends })
    }
}

impl<T: AsRef<str>> FromIterator<T> for TextList {
    /// Panics if the combined UTF-8 length exceeds `u32::MAX` bytes.
    fn from_iter<I: IntoIterator<Item = T>>(items: I) -> Self {
        let mut data = String::new();
        let ends = items
            .into_iter()
            .map(|item| {
                data.push_str(item.as_ref());
                u32::try_from(data.len()).expect("text list exceeds u32 offsets")
            })
            .collect();
        Self { data, ends }
    }
}

impl Decode<'_> for TextList {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        Self::read(raw, None)
    }
}

impl Encode for TextList {
    fn write_json(&self, out: &mut dyn Write) -> io::Result<()> {
        encode::array(out, self.iter())
    }
}
