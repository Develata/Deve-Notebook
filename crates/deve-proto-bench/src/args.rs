//! Command-line arguments shared by every subcommand: `--flag value` pairs
//! and the bare `--flag`s a subcommand declares as switches.

use anyhow::{Context, Result, bail};
use std::collections::HashMap;

/// Parsed `--flag value` pairs and bare `--flag`s.
pub struct Args {
    values: HashMap<String, String>,
    switches: Vec<String>,
}

impl Args {
    /// Parses `args`. A flag named in `switches` takes no value; every other
    /// flag takes the next argument as its value.
    pub fn parse(args: &[String], switches: &[&str]) -> Result<Self> {
        let mut values = HashMap::new();
        let mut found = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let Some(flag) = a.strip_prefix("--") else {
                bail!("unexpected argument `{a}`");
            };
            if switches.contains(&flag) {
                found.push(flag.to_string());
            } else {
                let v = it
                    .next()
                    .with_context(|| format!("`--{flag}` needs a value"))?;
                values.insert(flag.to_string(), v.clone());
            }
        }
        Ok(Self {
            values,
            switches: found,
        })
    }

    /// The value of `--k`, if given.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.values.get(k).map(String::as_str)
    }

    /// The value of `--k` parsed as `T`, or `default` if not given.
    pub fn num<T: std::str::FromStr>(&self, k: &str, default: T) -> Result<T> {
        self.get(k).map_or(Ok(default), |v| {
            v.parse()
                .map_err(|_| anyhow::anyhow!("bad value for `--{k}`: {v}"))
        })
    }

    /// Whether the switch `--k` was given.
    pub fn switch(&self, k: &str) -> bool {
        self.switches.iter().any(|s| s == k)
    }
}
