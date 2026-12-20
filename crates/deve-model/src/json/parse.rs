//! Validate the whole message before inspecting *any* field.

use super::{Decode, Failure, Options, Result};
use crate::wire::ParamRule::{self, *};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{borrow::Cow, collections::HashSet, fmt};

pub(crate) type Raw<'a> = &'a RawValue;

pub(super) fn parse(text: &str) -> Option<Raw<'_>> {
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

type Member<'a> = (Cow<'a, [u8]>, Raw<'a>);

// Keep small objects (notably every splice) on the stack.
#[derive(Default)]
pub(crate) struct Object<'a> {
    first: [Option<Member<'a>>; 3],
    rest: Vec<Member<'a>>,
}

impl<'a> Visitor<'a> for Object<'a> {
    type Value = Self;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("object")
    }
    fn visit_map<A: MapAccess<'a>>(mut self, mut map: A) -> std::result::Result<Self, A::Error> {
        let mut first = self.first.iter_mut();
        while let Some((Bytes(key), value)) = map.next_entry()? {
            if let Some(slot) = first.next() {
                *slot = Some((key, value));
            } else {
                self.rest.push((key, value));
            }
        }
        Ok(self)
    }
}

impl<'a> Object<'a> {
    pub(crate) fn new(raw: Raw<'a>) -> Result<Self> {
        if !raw.get().starts_with('{') {
            return Err(kind(raw));
        }
        serde_json::Deserializer::from_str(raw.get())
            .deserialize_map(Self::default())
            .map_err(|_| Type.into())
    }
    fn members(&self) -> impl Iterator<Item = &Member<'a>> {
        self.first.iter().flatten().chain(&self.rest)
    }
    pub(super) fn duplicates(&self) -> bool {
        let mut names = HashSet::new();
        self.members().any(|(k, _)| !names.insert(k.as_ref()))
    }
    pub(super) fn has(&self, name: &str) -> bool {
        self.members().any(|(k, _)| k.as_ref() == name.as_bytes())
    }
    pub(crate) fn finish(self) -> Result<()> {
        if self.members().next().is_some() {
            Err(Unknown.into())
        } else {
            Ok(())
        }
    }
    // The order of checks and The params: take slots in schema order,
    // never source order. Only finish judges unknown members.
    fn take(&mut self, name: &str) -> Result<Option<Raw<'a>>> {
        let mut found = None;
        for slot in &mut self.first {
            if slot
                .as_ref()
                .is_some_and(|(k, _)| k.as_ref() == name.as_bytes())
            {
                if found.is_some() {
                    return Err(Duplicate.into());
                }
                found = slot.take().map(|(_, v)| v);
            }
        }
        if let Some(i) = self
            .rest
            .iter()
            .position(|(k, _)| k.as_ref() == name.as_bytes())
        {
            if found.is_some()
                || self.rest[i + 1..]
                    .iter()
                    .any(|(k, _)| k.as_ref() == name.as_bytes())
            {
                return Err(Duplicate.into());
            }
            found = Some(self.rest.swap_remove(i).1);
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
    let [Some((name, value)), None, None] = object.first else {
        return Err(Type.into());
    };
    let name = match name {
        Cow::Borrowed(k) => Cow::Borrowed(std::str::from_utf8(k).map_err(|_| ParamRule::Variant)?),
        Cow::Owned(k) => Cow::Owned(String::from_utf8(k).map_err(|_| ParamRule::Variant)?),
    };
    Ok((name, Some(value)))
}
