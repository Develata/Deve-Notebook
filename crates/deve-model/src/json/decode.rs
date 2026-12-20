//! Scalar and collection rules. Only failures acquire a path.
use super::{Options, Raw, parse};
use crate::wire::{
    Bytes, Bytes32, Error, InvalidParamsDetail,
    ParamRule::{self, *},
    PartData, Signature,
};
use crate::{ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, SignerKey};
use data_encoding::{BASE64, HEXLOWER};
use std::{borrow::Cow, collections::BTreeSet, fmt::Write};

pub(crate) type Result<T> = std::result::Result<T, Failure>;
pub(crate) enum Segment {
    Name(&'static str),
    Index(usize),
}
pub(crate) enum Failure {
    Rule(ParamRule, Vec<Segment>),
    Refusal(Box<Error<'static>>),
}
impl From<ParamRule> for Failure {
    fn from(rule: ParamRule) -> Self {
        Self::Rule(rule, vec![])
    }
}
impl From<Error<'static>> for Failure {
    fn from(e: Error<'static>) -> Self {
        Self::Refusal(Box::new(e))
    }
}
impl Failure {
    pub(crate) fn field(mut self, name: &'static str) -> Self {
        if let Self::Rule(_, path) = &mut self {
            path.push(Segment::Name(name));
        }
        self
    }
    pub(crate) fn index(mut self, i: usize) -> Self {
        if let Self::Rule(_, path) = &mut self {
            path.push(Segment::Index(i));
        }
        self
    }
    pub(crate) fn render(self, root: &'static str) -> Error<'static> {
        match self {
            Self::Refusal(e) => *e,
            Self::Rule(rule, path) => {
                let mut field = String::new();
                for segment in path.into_iter().rev() {
                    match segment {
                        Segment::Name(name) => {
                            if !field.is_empty() {
                                field.push('.');
                            }
                            field.push_str(name);
                        }
                        Segment::Index(i) => write!(field, "[{i}]").unwrap(),
                    }
                }
                Error::InvalidParams(InvalidParamsDetail {
                    field: if field.is_empty() {
                        root.into()
                    } else {
                        field.into()
                    },
                    rule,
                })
            }
        }
    }
}

pub(crate) trait Decode<'a>: Sized {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self>;
    fn missing() -> Result<Self> {
        Err(Missing.into())
    }
}

impl<'a, T: Decode<'a>> Decode<'a> for Option<T> {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
        T::decode(raw, options).map(Some)
    }
    fn missing() -> Result<Self> {
        Ok(None)
    }
}
impl<'a, T: Decode<'a>> Decode<'a> for Box<T> {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
        T::decode(raw, options).map(Box::new)
    }
}
impl<'a> Decode<'a> for Cow<'a, str> {
    fn decode(raw: Raw<'a>, _: Options) -> Result<Self> {
        parse::text(raw)
    }
}
pub(crate) fn bounded_text(raw: Raw<'_>, low: usize, high: usize) -> Result<Cow<'_, str>> {
    let value = parse::text(raw)?;
    if !(low..=high).contains(&value.len()) {
        return Err(Length.into());
    }
    Ok(value)
}
impl Decode<'_> for bool {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        match raw.get() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(parse::kind(raw)),
        }
    }
}
macro_rules! integer {
    ($($ty:ty),*) => { $(
        impl Decode<'_> for $ty {
            fn decode(raw: Raw<'_>, _:Options) -> Result<Self> {
                let s = raw.get();
                if !matches!(s.as_bytes()[0], b'0'..=b'9'|b'-') { return Err(parse::kind(raw)); }
                s.parse().map_err(|_|Integer.into())
            }
        }
    )* }
}
integer!(u8, u16, u32, i32);
impl Decode<'_> for u64 {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        let s = parse::text(raw)?;
        if (s.starts_with('0') && s.len() > 1) || !s.as_bytes().iter().all(u8::is_ascii_digit) {
            return Err(Integer.into());
        }
        s.parse().map_err(|_| Integer.into())
    }
}

impl<const N: usize> Decode<'_> for [u8; N] {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        let s = parse::text(raw)?;
        if s.len() != N * 2 {
            return Err(Hex.into());
        }
        let mut id = [0; N];
        HEXLOWER
            .decode_mut(s.as_bytes(), &mut id)
            .map_err(|_| Hex)?;
        Ok(id)
    }
}
macro_rules! ids {
    ($($id:ident),*) => { $(
        impl Decode<'_> for $id {
            fn decode(raw: Raw<'_>, options: Options) -> Result<Self> {Decode::decode(raw, options).map(Self) }
        }
    )* }
}
ids!(OpId, ActorId, BranchId, IntentId, NodeId, SignerKey, RepoId);

impl<'a> Decode<'a> for PartData<'a> {
    fn decode(raw: Raw<'a>, _: Options) -> Result<Self> {
        parse::bytes(raw).map(Self)
    }
}

// data-encoding accepts concatenated padded blocks. Only the last block may pad.
fn base64_len(s: &[u8], last: bool) -> std::result::Result<usize, ParamRule> {
    let unpadded = if last {
        s.len().saturating_sub(2)
    } else {
        s.len()
    };
    if s[..unpadded].contains(&b'=') {
        return Err(Base64);
    }
    BASE64.decode_len(s.len()).map_err(|_| Base64)
}

impl PartData<'_> {
    /// Decode canonical base64 without allocating. Discard any earlier
    /// chunks if the method returns an error, including on a bad final pad.
    pub fn decode_chunks(&self, mut emit: impl FnMut(&[u8])) -> std::result::Result<(), ParamRule> {
        let mut buf = [0; 3072];
        let mut rest = self.as_bytes();
        while !rest.is_empty() {
            let (block, tail) = rest.split_at(rest.len().min(4096));
            let len = base64_len(block, tail.is_empty())?;
            let n = BASE64
                .decode_mut(block, &mut buf[..len])
                .map_err(|_| Base64)?;
            emit(&buf[..n]);
            rest = tail;
        }
        Ok(())
    }
}

pub(crate) fn append_base64(s: &[u8], out: &mut Vec<u8>) -> Result<()> {
    let len = base64_len(s, true)?;
    let start = out.len();
    out.resize(start + len, 0);
    let written = BASE64
        .decode_mut(s, &mut out[start..])
        .map_err(|_| Base64)?;
    out.truncate(start + written);
    Ok(())
}
impl Decode<'_> for Bytes {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        let mut bytes = vec![];
        append_base64(parse::text(raw)?.as_bytes(), &mut bytes)?;
        bytes.shrink_to_fit();
        Ok(Self(bytes))
    }
}
// A fixed field never needs a message-sized output allocation. decode_mut
// expects room for the full final group, even if padding shortens it.
fn fixed<const N: usize>(raw: Raw<'_>) -> Result<[u8; N]> {
    let s = parse::text(raw)?;
    if s.len() != BASE64.encode_len(N) {
        return Err(Base64.into());
    }
    let mut bytes = Vec::with_capacity(N + 2);
    append_base64(s.as_bytes(), &mut bytes)?;
    bytes.try_into().map_err(|_| Base64.into())
}

impl Decode<'_> for Bytes32 {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        fixed(raw).map(Self)
    }
}
impl Decode<'_> for Signature {
    fn decode(raw: Raw<'_>, _: Options) -> Result<Self> {
        fixed(raw).map(Self)
    }
}

// Count without storing elements. Bounded arrays check the count alone
// first. Unbounded lists can validate while counting, so a short spelling
// of the wrong type cannot dictate the size of the result allocation.
pub(crate) struct Elements<'a> {
    values: parse::Values<'a>,
    len: usize,
}

pub(crate) fn elements(raw: Raw<'_>, lo: usize, hi: usize) -> Result<Elements<'_>> {
    let items = scan(raw, |_, _| Ok(()))?;
    if !(lo..=hi).contains(&items.len) {
        return Err(Length.into());
    }
    Ok(items)
}

pub(crate) fn scan<'a>(
    raw: Raw<'a>,
    mut check: impl FnMut(usize, Raw<'a>) -> Result<()>,
) -> Result<Elements<'a>> {
    let values = parse::Values::array(raw)?;
    let mut len = 0;
    for item in values {
        check(len, item).map_err(|e| e.index(len))?;
        len += 1;
    }
    Ok(Elements { values, len })
}

impl<'a> Elements<'a> {
    pub(crate) fn map<T>(self, mut read: impl FnMut(Raw<'a>) -> Result<T>) -> Result<Vec<T>> {
        let mut out = Vec::with_capacity(self.len);
        for (i, item) in self.values.enumerate() {
            out.push(read(item).map_err(|e| e.index(i))?);
        }
        Ok(out)
    }
}

pub(crate) fn list<'a, T: Decode<'a>>(
    raw: Raw<'a>,
    options: Options,
    lo: usize,
    hi: usize,
) -> Result<Vec<T>> {
    elements(raw, lo, hi)?.map(|v| T::decode(v, options))
}
impl<'a, T: Decode<'a>> Decode<'a> for Vec<T> {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
        scan(raw, |_, v| T::decode(v, options).map(drop))?.map(|v| T::decode(v, options))
    }
}

pub(crate) fn set<'a, T: Decode<'a> + Ord>(
    raw: Raw<'a>,
    options: Options,
    lo: usize,
    hi: usize,
) -> Result<Vec<T>> {
    ordered(list(raw, options, lo, hi)?)
}
fn ordered<T: Ord>(values: Vec<T>) -> Result<Vec<T>> {
    if let Some(i) = values.windows(2).position(|w| w[0] >= w[1]) {
        return Err(Failure::from(Order).index(i + 1));
    }
    Ok(values)
}
impl<'a, T: Decode<'a> + Ord> Decode<'a> for BTreeSet<T> {
    fn decode(raw: Raw<'a>, options: Options) -> Result<Self> {
        ordered(Vec::<T>::decode(raw, options)?).map(Self::from_iter)
    }
}
impl Decode<'_> for Frontier {
    fn decode(raw: Raw<'_>, options: Options) -> Result<Self> {
        Ok(Self::from_set(BTreeSet::decode(raw, options)?))
    }
}
