//! The two trace file formats of `josephg/editing-traces`, parsed into one
//! shape. Fetch commands are in the crate README; traces are never vendored.

use anyhow::{Result, bail};
use serde::de::{self, IgnoredAny, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use std::fmt;

/// Which of the two formats a file uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TraceFormat {
    /// `{"kind":"concurrent", "txns":[{"parents":[..],"agent":..,"patches":[..]}]}`.
    Concurrent,
    /// `{"startContent", "endContent", "txns":[{"patches":[..]}]}`: a chain.
    Sequential,
}

impl TraceFormat {
    /// The name recorded in artifacts.
    pub fn name(self) -> &'static str {
        match self {
            Self::Concurrent => "concurrent",
            Self::Sequential => "sequential",
        }
    }
}

/// One `[pos, del, ins]` patch. Positions and lengths count Unicode scalar
/// values. Elements after the third (a timestamp in some files) are ignored.
#[derive(Debug, PartialEq, Eq)]
pub struct Patch {
    /// Position, in scalar values.
    pub pos: usize,
    /// Number of scalar values deleted at `pos`.
    pub del: usize,
    /// Text inserted at `pos` after the deletion.
    pub ins: String,
}

impl<'de> Deserialize<'de> for Patch {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Patch;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array [pos, del, ins, ...]")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Patch, A::Error> {
                let pos = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let del = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let ins = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                // Tolerate extra trailing elements instead of rejecting them.
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Patch { pos, del, ins })
            }
        }
        d.deserialize_seq(V)
    }
}

/// One transaction: a run of patches applied in order by one agent.
#[derive(Debug, Deserialize)]
pub struct Txn {
    /// Indices of the parent transactions (concurrent format only).
    #[serde(default)]
    pub parents: Option<Vec<usize>>,
    /// The authoring agent (concurrent format only).
    #[serde(default)]
    pub agent: Option<u64>,
    /// The patches, each applied to the document the previous one left.
    pub patches: Vec<Patch>,
}

/// A parsed trace file. Unknown fields (`time`, `numChildren`, `_dtSpan`,
/// `kind`, `numAgents`) are ignored.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceFile {
    /// Document content before the first transaction (sequential format).
    #[serde(default)]
    pub start_content: String,
    /// The expected document after replaying everything.
    pub end_content: String,
    /// The transactions, in a causal order.
    pub txns: Vec<Txn>,
}

impl TraceFile {
    /// Parses a trace file from its JSON text.
    pub fn parse(json: &str) -> Result<Self> {
        Ok(serde_json::from_str(json)?)
    }

    /// The format of this file: concurrent when transactions carry
    /// `parents`, sequential otherwise. A mix is an error.
    pub fn format(&self) -> Result<TraceFormat> {
        let with = self.txns.iter().filter(|t| t.parents.is_some()).count();
        if with == 0 {
            Ok(TraceFormat::Sequential)
        } else if with == self.txns.len() {
            Ok(TraceFormat::Concurrent)
        } else {
            bail!(
                "mixed formats: {with} of {} transactions have `parents`",
                self.txns.len()
            )
        }
    }
}
