//! Lexical scan of Rust file references and environment reads.
use crate::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

#[derive(Default)]
pub struct References {
    pub data: BTreeSet<String>,
    pub code: BTreeSet<String>,
}

fn binding<'a>(tokens: &[&'a str]) -> Option<(&'a str, &'a str)> {
    match tokens {
        ["let", name, "=", value, ..]
        | [
            "const" | "static" | "let",
            name,
            ":",
            "&",
            "str",
            "=",
            value,
            ..,
        ] if value.starts_with('"') => Some((name, value)),
        _ => None,
    }
}

pub fn external(root: &Path, package: &Path, file: &Path) -> Result<References> {
    let text = fs::read_to_string(root.join(file))?;
    let tokens = tokens(&text);
    let mut constants = BTreeMap::new();
    let mut manifest_vars = BTreeSet::new();
    let mut found = References::default();
    let package = root.join(package);
    let record = |base: &Path, value: &str, paths: &mut BTreeSet<String>| -> Result<()> {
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
            if relative.starts_with(".git") || !path.is_file() {
                return Err(format!("invalid repository input: {}", path.display()).into());
            }
            paths.insert(relative.to_string_lossy().replace('\\', "/"));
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
        if let Some((name, value)) = binding(rest) {
            constants.insert(name, value);
        }
        match rest {
            ["#", "[", "path", "=", value, "]", ..]
            | ["include", "!", "(" | "[" | "{", value, ..]
                if value.starts_with('"') =>
            {
                record(
                    root.join(file).parent().unwrap(),
                    &value[1..],
                    &mut found.code,
                )?;
            }
            [
                "include_str" | "include_bytes",
                "!",
                "(" | "[" | "{",
                value,
                ..,
            ] if value.starts_with('"') => {
                record(
                    root.join(file).parent().unwrap(),
                    &value[1..],
                    &mut found.data,
                )?;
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
                // Preserve relative joins so optional, absent package-local
                // files follow the same rule as literal includes.
                let mut path = std::path::PathBuf::new();
                if let [",", suffix, ..] = tail
                    && suffix.starts_with('"')
                {
                    record(
                        &package,
                        suffix[1..].trim_start_matches('/'),
                        &mut found.data,
                    )?;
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
                if !path.as_os_str().is_empty() {
                    record(
                        &package,
                        path.to_str().ok_or("non-UTF8 input")?,
                        &mut found.data,
                    )?;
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
        // A double quote in a character literal must not swallow the
        // next string opener (including in byte characters).
        if let Some(rest) = s.strip_prefix("'\"'").or_else(|| s.strip_prefix("'\\\"'")) {
            s = rest;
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

// Resolve simple names even when declared after use. Also retain any
// present literal key, covering aliases, shadowing and cross-file reads.
pub fn environment(text: &str, present: &BTreeSet<String>) -> BTreeSet<String> {
    let tokens = tokens(text);
    let bindings: BTreeMap<_, _> = (0..tokens.len())
        .filter_map(|i| binding(&tokens[i..]))
        .collect();
    let mut names = BTreeSet::new();
    for (i, token) in tokens.iter().enumerate() {
        if let Some(name) = token.strip_prefix('"')
            && present.contains(name)
        {
            names.insert(name.to_owned());
        }
        let arg = match &tokens[i..] {
            ["var" | "var_os", "(", arg, ..] | ["env" | "option_env", "!", "(", arg, ..] => arg,
            _ => continue,
        };
        if let Some(name) = bindings.get(arg).unwrap_or(arg).strip_prefix('"') {
            names.insert(name.to_owned());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_bindings_without_the_present_literal_fallback() {
        let source = r#"
            let quote = '"';
            let local: &str = "LOCAL";
            var_os(local);
            var(GLOBAL);
            static GLOBAL: &str = "STATIC";
            const KEY: &str = "CONST";
            var_os(KEY);
            let unused = "UNUSED";
        "#;
        assert_eq!(
            environment(source, &BTreeSet::new()),
            BTreeSet::from(["LOCAL", "STATIC", "CONST"].map(String::from))
        );
    }
}
