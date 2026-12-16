//! A lexical lint for literal file references, not a Rust evaluator.
use crate::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub fn external(root: &Path, package: &Path, file: &Path) -> Result<BTreeSet<String>> {
    let text = fs::read_to_string(root.join(file))?;
    let tokens = tokens(&text);
    let mut constants = BTreeMap::new();
    let mut manifest_vars = BTreeSet::new();
    let mut found = BTreeSet::new();
    let package = root.join(package);
    let mut record = |base: &Path, value: &str| -> Result<()> {
        let path = base.join(value);
        if !value.contains("..") && !Path::new(value).is_absolute() && !path.exists() {
            return Ok(());
        }
        let path = path
            .canonicalize()
            .map_err(|e| format!("{}: {}: {e}", file.display(), path.display()))?;
        if !path.starts_with(&package) {
            let relative = path
                .strip_prefix(root)
                .map_err(|_| format!("{} leaves repository", path.display()))?;
            found.insert(relative.to_string_lossy().replace('\\', "/"));
        }
        Ok(())
    };
    for i in 0..tokens.len() {
        let rest = &tokens[i..];
        if let ["let", name, "=", expr @ ..] = rest {
            let expr = &expr[..expr.iter().position(|t| *t == ";").unwrap_or(expr.len())];
            if expr
                .windows(5)
                .any(|s| s == ["env", "!", "(", "\"CARGO_MANIFEST_DIR", ")"])
                && !expr.contains(&"join")
            {
                manifest_vars.insert(*name);
            }
        }
        match rest {
            ["let", name, "=", value, ..] if value.starts_with('"') => {
                constants.insert(*name, *value);
            }
            [
                "include_str" | "include_bytes",
                "!",
                "(" | "[" | "{",
                value,
                ..,
            ] if value.starts_with('"') => {
                record(root.join(file).parent().unwrap(), &value[1..])?;
            }
            _ => {
                let mut tail = match rest {
                    ["env", "!", "(", "\"CARGO_MANIFEST_DIR", ")", tail @ ..] => tail,
                    [name, tail @ ..]
                        if manifest_vars.contains(name) && tail.starts_with(&[".", "join"]) =>
                    {
                        tail
                    }
                    _ => continue,
                };
                let mut path = package.clone();
                if let [",", suffix, ..] = tail
                    && suffix.starts_with('"')
                {
                    record(&package, suffix[1..].trim_start_matches('/'))?;
                    continue;
                }
                while tail.starts_with(&[")"]) {
                    tail = &tail[1..];
                }
                while let [".", "join", "(", arg, ")", next @ ..] = tail {
                    let value = constants.get(arg).copied().unwrap_or(arg);
                    let Some(component) = value.strip_prefix('"') else {
                        break;
                    };
                    path.push(component);
                    tail = next;
                }
                if path != package {
                    record(&package, path.to_str().ok_or("non-UTF8 input")?)?;
                }
            }
        }
    }
    Ok(found)
}

// Keep a leading quote on literals to distinguish them from identifiers.
fn tokens(mut s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !s.is_empty() {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        if s.starts_with("//") {
            s = s.split_once('\n').map_or("", |(_, r)| r);
            continue;
        }
        if s.starts_with("/*") {
            s = s.split_once("*/").map_or("", |(_, r)| r);
            continue;
        }
        if let Some(raw) = s.strip_prefix('r') {
            let body = raw.trim_start_matches('#');
            let hashes = &raw[..raw.len() - body.len()];
            if let Some(literal) = body.strip_prefix('"')
                && let Some((value, rest)) = literal.split_once(&format!("\"{hashes}"))
            {
                out.push(&body[..value.len() + 1]);
                s = rest;
                continue;
            }
        }
        if let Some(literal) = s.strip_prefix('"') {
            let mut escaped = false;
            let Some(end) = literal.find(|c| {
                let done = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                done
            }) else {
                break;
            };
            out.push(&s[..end + 1]);
            s = &literal[end + 1..];
            continue;
        }
        let n = s
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(s.len())
            .max(s.ceil_char_boundary(1));
        out.push(&s[..n]);
        s = &s[n..];
    }
    out
}

// Direct reads outside the build-tool namespaces. Computed names are
// beyond this lexical scan, just as for file paths.
pub fn environment(text: &str) -> BTreeSet<String> {
    tokens(text)
        .windows(4)
        .filter_map(|window| {
            let literal = match window {
                ["var" | "var_os", "(", name, _] | ["env" | "option_env", "!", "(", name] => name,
                _ => return None,
            };
            literal.strip_prefix('"').map(str::to_owned)
        })
        .collect()
}
