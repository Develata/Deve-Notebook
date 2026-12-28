//! Reverse coverage from a declared source to any row, regardless of state.
use super::{Fields, Report, SURFACES};
use crate::{
    scan,
    source::{self, Sources},
};
use std::collections::BTreeSet;
use toml::Value;

pub fn family(key: &str) -> &str {
    key.split([':', '{']).next().unwrap()
}

#[derive(Debug, PartialEq)]
enum Kind<'a> {
    Headings(&'a str),
    Table(&'a str),
    Literals,
}

// D89 fixes the extractor and allowed surfaces as well as the document.
// Match the same sorted alternatives used by the coverage check.
const WIRE: &str = "docs/work/2-p6-wire.md";
const IPC: &[Option<&str>] = &[Some("ipc")];
const CLI: &[Option<&str>] = &[Some("cli")];
const EITHER: &[Option<&str>] = &[Some("cli"), Some("ipc")];
const REQUIRED: &[(&str, Kind<'_>, &[Option<&str>])] = &[
    (WIRE, Kind::Headings("Method"), IPC),
    (WIRE, Kind::Headings("Push"), IPC),
    ("docs/work/2-p6-wire.md#Errors", Kind::Table("Code"), EITHER),
    (
        "docs/work/2-p6-wire.md#Type `EndpointReason`",
        Kind::Table("Start code"),
        EITHER,
    ),
    (
        "crates/deve-model/src/code.rs#codes!",
        Kind::Literals,
        &[None],
    ),
    ("docs/work/2.md#Gate map", Kind::Table("Gate"), &[None]),
    ("docs/work/2-p6.md#Scope", Kind::Table("#"), &[None]),
    (
        "docs/work/2-p7.md#Codes of the CLI only",
        Kind::Table("Code"),
        CLI,
    ),
    (
        "docs/work/2-s2.md#§8 The code list (A4; r2)",
        Kind::Table("Key-file code"),
        CLI,
    ),
];

// None in the coverage index means a row on any surface. Sort alternatives
// so repeated obligations count once even when the order differs.
fn surfaces<'a>(fields: &mut Fields<'a, '_>) -> Option<Vec<Option<&'a str>>> {
    let mut names = match fields.value("surface", false) {
        None => return Some(vec![None]),
        Some(Value::Array(items)) => {
            let names = fields.strings("surface", true);
            if names.is_empty() || names.len() != items.len() {
                return None;
            }
            names
        }
        Some(_) => vec![fields.string("surface", true)?],
    };
    for name in &names {
        if !SURFACES.contains(name) {
            fields.add("invalid_choice", format!("unknown surface {name:?}"));
            return None;
        }
    }
    names.sort_unstable();
    Some(names.into_iter().map(Some).collect())
}

pub fn check(
    entries: Option<&Value>,
    covered: &BTreeSet<(&str, Option<&str>)>,
    sources: &mut Sources<'_>,
    report: &mut Report,
) {
    let mut required = if sources.production() {
        REQUIRED.iter().collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let entries: &[Value] = match entries {
        Some(Value::Array(entries)) => entries,
        None => &[],
        Some(_) => {
            report.add(
                "invalid_type",
                "obligations",
                "obligations must be an array",
            );
            &[]
        }
    };
    let mut missing = BTreeSet::new();
    for (i, entry) in entries.iter().enumerate() {
        let location = format!("obligations[{}]", i + 1);
        let Some(table) = entry.as_table() else {
            report.add("invalid_type", &location, "obligation must be a table");
            continue;
        };
        let mut fields = Fields::new(table, &location, report);
        let spec = fields.string("spec", true);
        let kind = match fields.choice("kind", &["headings", "table", "literals"]) {
            Some("headings") => {
                fields.reject_unknown(&["spec", "kind", "surface", "prefix"]);
                fields.string("prefix", true).map(Kind::Headings)
            }
            Some("table") => {
                fields.reject_unknown(&["spec", "kind", "surface", "column"]);
                fields.string("column", true).map(Kind::Table)
            }
            Some("literals") => {
                fields.reject_unknown(&["spec", "kind", "surface"]);
                Some(Kind::Literals)
            }
            _ => {
                fields.reject_unknown(&["spec", "kind", "surface", "prefix", "column"]);
                None
            }
        };
        let Some(surfaces) = surfaces(&mut fields) else {
            continue;
        };
        let (Some(spec), Some(kind)) = (spec, kind) else {
            continue;
        };
        required.retain(|(path, extractor, allowed)| {
            *path != spec || *extractor != kind || *allowed != surfaces
        });
        let keys = match extract(sources, spec, kind) {
            Ok(keys) => keys,
            Err(error) => {
                fields.add("obligation_source", format!("{spec}: {error}"));
                continue;
            }
        };
        for key in keys {
            let family = family(key);
            if !surfaces.iter().any(|&s| covered.contains(&(family, s)))
                && missing.insert((family.to_owned(), surfaces.clone()))
            {
                let names = surfaces
                    .iter()
                    .map(|s| s.unwrap_or("any"))
                    .collect::<Vec<_>>();
                fields.add(
                    "uncovered_obligation",
                    format!(
                        "{key} from {spec} has no covering row on {} surface",
                        names.join(" or ")
                    ),
                );
            }
        }
    }
    for (spec, kind, surfaces) in required {
        let names = surfaces
            .iter()
            .map(|s| s.unwrap_or("any"))
            .collect::<Vec<_>>();
        report.add(
            "missing_obligation_source",
            "obligations",
            format!("missing {spec} {kind:?} on {} surface", names.join(" or ")),
        );
    }
}

fn extract<'a>(
    sources: &'a mut Sources<'_>,
    spec: &str,
    kind: Kind<'_>,
) -> Result<Vec<&'a str>, String> {
    let (path, anchor) = source::split_spec(spec);
    let mut keys = match kind {
        Kind::Literals => {
            let block = anchor
                .filter(|s| !s.is_empty())
                .ok_or("expected a block anchor")?;
            literals(sources.rust(path)?, block)?
        }
        Kind::Headings(prefix) => {
            let text = sources.document(path)?;
            let text = match anchor {
                Some(heading) => source::section(text, path, heading).map_err(|(_, e)| e)?,
                None => text,
            };
            let start = format!("{prefix} `");
            source::headings(text)
                .filter_map(|title| {
                    title
                        .strip_prefix(&start)?
                        .strip_suffix('`')
                        .filter(|name| !name.contains('`'))
                })
                .collect()
        }
        Kind::Table(column) => {
            let heading = anchor.ok_or("expected a section anchor")?;
            let text =
                source::section(sources.document(path)?, path, heading).map_err(|(_, e)| e)?;
            let cells = source::tables(text)
                .find_map(|table| {
                    let index = table.header.iter().position(|cell| *cell == column)?;
                    Some(table.column(index))
                })
                .ok_or_else(|| format!("missing column {column:?}"))?;
            let mut keys = Vec::new();
            for cell in cells {
                let before = keys.len();
                let mut rest = cell;
                while let Some((_, span)) = rest.split_once('`')
                    && let Some((key, tail)) = span.split_once('`')
                {
                    keys.push(key);
                    rest = tail;
                }
                if keys.len() == before {
                    keys.push(cell);
                }
            }
            keys
        }
    };
    keys.retain(|key| !family(key).trim().is_empty());
    if keys.is_empty() {
        return Err("source yielded no keys".into());
    }
    Ok(keys)
}

fn literals<'a>(text: &'a str, block: &str) -> Result<Vec<&'a str>, String> {
    let marker = format!("{block} {{");
    let mut keys = Vec::new();
    let mut open = false;
    let mut closed = false;
    scan::tokenize(text, |tail, token| {
        if closed {
            return;
        }
        let offset = text.len() - tail.len();
        let at_start = offset == 0 || text.as_bytes()[offset - 1] == b'\n';
        if !open {
            open = at_start && tail.starts_with(&marker);
        } else if at_start && token == "}" && tail.lines().next() == Some("}") {
            closed = true;
        } else if let Some(key) = token.strip_prefix('"') {
            keys.push(key);
        }
    });
    if !closed {
        return Err(format!("missing or unterminated block {block}"));
    }
    Ok(keys)
}
