//! Validate the whole message before inspecting *any* field.

use super::{Decode, Failure, Options, Result};
use crate::wire::ParamRule::{self, *};
use serde::{Deserialize, Deserializer, de::Visitor};
use serde_json::value::RawValue;
use std::{
    borrow::Cow,
    fmt,
    hash::{BuildHasher, RandomState},
};

pub(crate) type Raw<'a> = &'a RawValue;

pub(crate) fn parse(text: &str) -> Option<Raw<'_>> {
    // serde_json imposes no depth limit on raw values, including skipped fields.
    let (mut depth, mut string, mut escape) = (0u8, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escape => escape = false,
            b'\\' if string => escape = true,
            b'"' => string = !string,
            b'[' | b'{' if !string => {
                depth += 1;
                if depth > 127 {
                    return None;
                }
            }
            b']' | b'}' if !string => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    serde_json::from_str(text).ok()
}

pub(crate) fn kind(raw: Raw<'_>) -> Failure {
    if raw.get() == "null" {
        Null.into()
    } else {
        Type.into()
    }
}

// deserialize_bytes preserves lone surrogate code units in WTF-8, even in keys.
struct Bytes<'a>(Cow<'a, [u8]>);
impl<'a> Deserialize<'a> for Bytes<'a> {
    fn deserialize<D: Deserializer<'a>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Read;
        impl<'a> Visitor<'a> for Read {
            type Value = Bytes<'a>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("JSON string")
            }
            fn visit_borrowed_bytes<E>(self, v: &'a [u8]) -> std::result::Result<Bytes<'a>, E> {
                Ok(Bytes(Cow::Borrowed(v)))
            }
            fn visit_bytes<E>(self, v: &[u8]) -> std::result::Result<Bytes<'a>, E> {
                Ok(Bytes(Cow::Owned(v.to_vec())))
            }
        }
        d.deserialize_bytes(Read)
    }
}

pub(crate) fn string(raw: Raw<'_>) -> Result<&str> {
    let json = raw.get();
    if !json.starts_with('"') {
        return Err(kind(raw));
    }
    Ok(&json[1..json.len() - 1])
}

// Step 3 checked syntax. Emit scalar text in pieces, without buffering
// even a message-sized escape sequence. Only surrogate pairing can fail.
pub(crate) fn unescape(mut rest: &str, mut emit: impl FnMut(&str)) -> Result<()> {
    while let Some((plain, escape)) = rest.split_once('\\') {
        emit(plain);
        rest = &escape[1..];
        let ch = match escape.as_bytes()[0] {
            b'b' => '\x08',
            b't' => '\t',
            b'n' => '\n',
            b'f' => '\x0c',
            b'r' => '\r',
            b'u' => {
                let first = unit(&mut rest);
                if (0xd800..=0xdbff).contains(&first) {
                    rest = rest.strip_prefix("\\u").ok_or(ParamRule::Surrogate)?;
                    let second = unit(&mut rest);
                    if !(0xdc00..=0xdfff).contains(&second) {
                        return Err(ParamRule::Surrogate.into());
                    }
                    char::from_u32(0x10000 + ((first - 0xd800) << 10) + second - 0xdc00).unwrap()
                } else {
                    char::from_u32(first).ok_or(ParamRule::Surrogate)?
                }
            }
            ascii => char::from(ascii),
        };
        emit(ch.encode_utf8(&mut [0; 4]));
    }
    emit(rest);
    Ok(())
}
fn unit(rest: &mut &str) -> u32 {
    let (digits, tail) = rest.split_at(4);
    *rest = tail;
    u32::from_str_radix(digits, 16).expect("validated Unicode escape")
}

pub(crate) fn bytes(raw: Raw<'_>) -> Result<Cow<'_, [u8]>> {
    if !raw.get().starts_with('"') {
        return Err(kind(raw));
    }
    serde_json::from_str::<Bytes>(raw.get())
        .map(|s| s.0)
        .map_err(|_| Type.into())
}

pub(crate) fn text(raw: Raw<'_>) -> Result<Cow<'_, str>> {
    match bytes(raw)? {
        Cow::Borrowed(b) => std::str::from_utf8(b)
            .map(Cow::Borrowed)
            .map_err(|_| Surrogate.into()),
        Cow::Owned(b) => String::from_utf8(b)
            .map(Cow::Owned)
            .map_err(|_| Surrogate.into()),
    }
}

// Step 3 already validated the delimiters and syntax. Borrow one value at
// a time, including object keys, without materializing skipped strings.
#[derive(Clone, Copy)]
pub(crate) struct Values<'a>(&'a str);

impl<'a> Values<'a> {
    fn inside(raw: Raw<'a>) -> Self {
        let s = raw.get();
        Self(&s[1..s.len() - 1])
    }
    pub(crate) fn array(raw: Raw<'a>) -> Result<Self> {
        if !raw.get().starts_with('[') {
            return Err(kind(raw));
        }
        Ok(Self::inside(raw))
    }
}

impl<'a> Iterator for Values<'a> {
    type Item = Raw<'a>;
    fn next(&mut self) -> Option<Self::Item> {
        let mut stream = serde_json::Deserializer::from_str(self.0).into_iter::<Raw>();
        let raw = stream.next()?.expect("validated JSON");
        let rest = self.0[stream.byte_offset()..].trim_start();
        // Skip the comma or colon between adjacent values.
        self.0 = rest.get(1..).unwrap_or_default();
        Some(raw)
    }
}

#[derive(Clone, Copy)]
struct Members<'a>(Values<'a>);
impl<'a> Iterator for Members<'a> {
    type Item = (Raw<'a>, Raw<'a>);
    fn next(&mut self) -> Option<Self::Item> {
        Some((self.0.next()?, self.0.next().expect("validated member")))
    }
}

fn key(raw: Raw<'_>) -> Cow<'_, [u8]> {
    bytes(raw).unwrap_or_else(|_| unreachable!("validated member name"))
}

// A legal object fits in the cache (doc.edit has 12 fields).
// On overflow search the borrowed tail for each requested field. Even a
// long tail of unknown names costs no slots and cannot hide a later duplicate.
const SLOTS: usize = 16;
pub(crate) struct Object<'a> {
    slots: [Option<(Raw<'a>, Raw<'a>)>; SLOTS],
    tail: Members<'a>,
    remaining: usize,
}

impl<'a> Object<'a> {
    pub(crate) fn new(raw: Raw<'a>) -> Result<Self> {
        if !raw.get().starts_with('{') {
            return Err(kind(raw));
        }
        let mut tail = Members(Values::inside(raw));
        let mut slots = [None; SLOTS];
        let mut remaining = 0;
        for (slot, member) in slots.iter_mut().zip(&mut tail) {
            *slot = Some(member);
            remaining += 1;
        }
        remaining += tail.count();
        Ok(Self {
            slots,
            tail,
            remaining,
        })
    }
    fn members(&self) -> impl Iterator<Item = (Raw<'a>, Raw<'a>)> {
        self.slots.iter().flatten().copied().chain(self.tail)
    }
    // Step 4 alone needs all names. Use offsets into one length-prefixed
    // buffer and a half-full table. Even an empty key costs 5 bytes on wire.
    pub(super) fn duplicates(&self) -> bool {
        if self.remaining <= 4 {
            return self.members().enumerate().any(|(i, (k, _))| {
                self.members()
                    .take(i)
                    .any(|(other, _)| key(k) == key(other))
            });
        }
        let hash = RandomState::new();
        // Keep the index inline for small objects. Even a single long
        // escaped name can use almost 8 MiB with the name buffer live.
        let mut small = [u32::MAX; 2 * SLOTS];
        let mut large;
        let table = if self.remaining <= SLOTS {
            &mut small[..2 * self.remaining]
        } else {
            large = vec![u32::MAX; 2 * self.remaining];
            &mut large[..]
        };
        let capacity = self.members().map(|(k, _)| k.get().len() + 2).sum();
        let mut names = Vec::<u8>::with_capacity(capacity);
        for (k, _) in self.members() {
            let name = key(k);
            let mut slot = hash.hash_one(&name) as usize % table.len();
            while table[slot] != u32::MAX {
                let saved = &names[table[slot] as usize..];
                let len = u32::from_ne_bytes(saved[..4].try_into().unwrap()) as usize;
                if &saved[4..4 + len] == name.as_ref() {
                    return true;
                }
                slot = (slot + 1) % table.len();
            }
            table[slot] = names.len() as u32;
            names.extend_from_slice(&(name.len() as u32).to_ne_bytes());
            names.extend_from_slice(&name);
        }
        false
    }
    fn values(&self, name: &str) -> impl Iterator<Item = Raw<'a>> {
        self.members().filter_map(move |(k, v)| {
            // Each ASCII character uses at most six bytes after escaping.
            (k.get().len() <= 6 * name.len() + 2 && key(k).as_ref() == name.as_bytes()).then_some(v)
        })
    }
    pub(super) fn has(&self, name: &str) -> bool {
        self.values(name).next().is_some()
    }
    pub(crate) fn finish(self) -> Result<()> {
        if self.remaining != 0 {
            Err(Unknown.into())
        } else {
            Ok(())
        }
    }
    // The order of checks and The params: take slots in schema order,
    // never source order. Only finish judges unknown members.
    fn take(&mut self, name: &str) -> Result<Option<Raw<'a>>> {
        let found = {
            let mut values = self.values(name);
            let first = values.next();
            if values.next().is_some() {
                return Err(Duplicate.into());
            }
            first
        };
        if found.is_some() {
            self.remaining -= 1;
        }
        Ok(found)
    }
    pub(crate) fn with<T>(
        &mut self,
        name: &'static str,
        f: impl FnOnce(Raw<'a>) -> Result<T>,
    ) -> Result<T> {
        self.take(name)
            .and_then(|v| v.ok_or_else(|| Failure::from(Missing)))
            .and_then(f)
            .map_err(|e| e.field(name))
    }
    pub(crate) fn field<T: Decode<'a>>(
        &mut self,
        name: &'static str,
        options: Options,
    ) -> Result<T> {
        self.take(name)
            .and_then(|v| match v {
                Some(raw) => T::decode(raw, options),
                None => T::missing(),
            })
            .map_err(|e| e.field(name))
    }
    pub(crate) fn optional(&mut self, name: &'static str) -> Result<Option<Raw<'a>>> {
        self.take(name).map_err(|e| e.field(name))
    }
}

pub(crate) fn choice(raw: Raw<'_>) -> Result<(Cow<'_, str>, Option<Raw<'_>>)> {
    if raw.get().starts_with('"') {
        return Ok((text(raw)?, None));
    }
    let object = Object::new(raw)?;
    if object.remaining != 1 {
        return Err(Type.into());
    }
    let (name, value) = object.slots[0].unwrap();
    let name = match key(name) {
        Cow::Borrowed(k) => Cow::Borrowed(std::str::from_utf8(k).map_err(|_| ParamRule::Variant)?),
        Cow::Owned(k) => Cow::Owned(String::from_utf8(k).map_err(|_| ParamRule::Variant)?),
    };
    Ok((name, Some(value)))
}
