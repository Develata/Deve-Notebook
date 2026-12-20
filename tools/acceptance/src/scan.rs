//! Lexical scan of Rust file references and environment reads.
use crate::{Result, source::valid_repository_path};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path},
};

#[derive(Default)]
pub struct References {
    pub data: BTreeSet<String>,
    pub code: BTreeSet<String>,
    /// Package-local directories named by a reference. The files read below
    /// them are unknown, so none of them may be exempt.
    pub dirs: BTreeSet<String>,
}

// Inspect the original path before canonicalization loses the link identity.
// Even a component followed by ".." can redirect the rest of the lookup.
pub fn check_path(root: &Path, relative: &Path) -> Result<()> {
    let mut current = root.to_owned();
    for part in relative.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir if current != root => {
                current.pop();
                continue;
            }
            Component::Normal(name) => current.push(name),
            _ => return Err(format!("{} leaves repository", relative.display()).into()),
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_symlink() => {
                return Err(format!(
                    "symlink {} in scanned path: {}",
                    current.strip_prefix(root)?.display(),
                    relative.display()
                )
                .into());
            }
            Ok(_) => {}
            // The caller handles optional missing package-local files.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("{}: {e}", relative.display()).into()),
        }
    }
    Ok(())
}

fn repository_path(relative: &Path) -> Result<String> {
    let mut name = String::new();
    for part in relative {
        if !name.is_empty() {
            name.push('/');
        }
        name.push_str(
            part.to_str()
                .ok_or_else(|| format!("non-UTF-8 input: {relative:?}"))?,
        );
    }
    if !valid_repository_path(&name) {
        return Err(format!("invalid repository input: {name}").into());
    }
    Ok(name)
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

fn check_literal(value: &str) -> Result<()> {
    if value.contains('\\') {
        return Err(format!("backslash in path literal: {value}").into());
    }
    Ok(())
}

pub fn references(root: &Path, package: &Path, file: &Path) -> Result<References> {
    check_path(root, file)?;
    let text = fs::read_to_string(root.join(file))?;
    let tokens = tokens(&text);
    let mut constants = BTreeMap::new();
    let mut manifest_vars = BTreeSet::new();
    let mut found = References::default();
    let package = root.join(package);
    let outside = !root.join(file).starts_with(&package);
    let mut path_attribute = false;
    enum Reference {
        Code,
        Data,
    }
    let mut record = |base: &Path, value: &str, kind: Reference| -> Result<()> {
        check_literal(value)?;
        let path = base.join(value);
        let original = path
            .strip_prefix(root)
            .map_err(|_| "reference leaves repository")?;
        check_path(root, original)?;
        if !value.contains("..") && !Path::new(value).is_absolute() && !path.try_exists()? {
            return Ok(());
        }
        let path = path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", original.display()))?;
        let relative = path
            .strip_prefix(root)
            .map_err(|_| format!("{} leaves repository", original.display()))?;
        let name = repository_path(relative)?;
        if path.is_file() {
            let paths = match kind {
                Reference::Code => &mut found.code,
                Reference::Data => &mut found.data,
            };
            paths.insert(name);
        } else if !path.starts_with(&package) {
            return Err(format!("invalid repository input: {name}").into());
        } else {
            found.dirs.insert(name);
        }
        Ok(())
    };
    for i in 0..tokens.len() {
        let rest = &tokens[i..];
        if let ["let", "mut", statement @ ..] | ["let" | "const" | "static", statement @ ..] = rest
        {
            let end = statement.iter().position(|t| *t == ";");
            let statement = &statement[..end.unwrap_or(statement.len())];
            if let [name, ..] = statement
                && let Some(equals) = statement.iter().position(|t| *t == "=")
                && let expr = &statement[equals + 1..]
                && expr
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
                path_attribute = rest[0] == "#";
                record(
                    root.join(file).parent().unwrap(),
                    &value[1..],
                    Reference::Code,
                )?;
            }
            // Git lists the modules of the package itself. Follow those of a
            // source outside it, wherever rustc could look for them.
            ["mod", name, ";", ..] => {
                if outside && !path_attribute {
                    let source = root.join(file);
                    let mut missing = true;
                    for dir in [source.parent().unwrap(), &source.with_extension("")] {
                        for module in [format!("{name}.rs"), format!("{name}/mod.rs")] {
                            if dir.join(&module).try_exists()? {
                                record(dir, &module, Reference::Code)?;
                                missing = false;
                            }
                        }
                    }
                    if missing {
                        return Err(format!("no source found for mod {name};").into());
                    }
                }
                path_attribute = false;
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
                    Reference::Data,
                )?;
            }
            _ => {
                let mut tail = match rest {
                    ["env", "!", "(", "\"CARGO_MANIFEST_DIR", ")", ",", piece, ..]
                        if piece.starts_with('"') =>
                    {
                        let name = package.file_name().ok_or("missing package directory")?;
                        let value =
                            concatenation(name.to_str().ok_or("non-UTF8 input")?, &rest[5..]);
                        let parent = package.parent().ok_or("missing package directory")?;
                        record(parent, &value, Reference::Data)?;
                        continue;
                    }
                    ["env", "!", "(", "\"CARGO_MANIFEST_DIR", ")", tail @ ..] => tail,
                    [name, tail @ ..] if manifest_vars.contains(name) => tail,
                    _ => continue,
                };
                // Preserve relative joins so optional, absent package-local
                // files follow the same rule as literal includes.
                let mut path = std::path::PathBuf::new();
                while tail.starts_with(&[")"]) {
                    tail = &tail[1..];
                }
                while let [".", "join", "(", arg, ")", next @ ..]
                | [".", "join", "(", arg, ",", ")", next @ ..] = tail
                {
                    let value = constants.get(arg).copied().unwrap_or(arg);
                    let Some(component) = value.strip_prefix('"') else {
                        break;
                    };
                    check_literal(component)?;
                    path.push(component);
                    tail = next;
                }
                if !path.as_os_str().is_empty() {
                    record(
                        &package,
                        path.to_str().ok_or("non-UTF8 input")?,
                        Reference::Data,
                    )?;
                }
            }
        }
    }
    Ok(found)
}

// concat! joins text, not path components. After a piece that is not a
// literal only the directory is known.
fn concatenation(package: &str, mut pieces: &[&str]) -> String {
    let mut value = package.to_owned();
    while let [",", piece, next @ ..] = pieces
        && let Some(text) = piece.strip_prefix('"')
    {
        value.push_str(text);
        pieces = next;
    }
    if !matches!(pieces, [")" | "]" | "}", ..] | [",", ")" | "]" | "}", ..]) {
        value.truncate(value.rfind('/').unwrap_or(value.len()));
    }
    value
}

// Rust block comments nest.
fn after_block_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let (mut depth, mut end) = (1, 2);
    while depth > 0 && end < bytes.len() {
        match &bytes[end..] {
            [b'/', b'*', ..] => {
                depth += 1;
                end += 2;
            }
            [b'*', b'/', ..] => {
                depth -= 1;
                end += 2;
            }
            _ => end += 1,
        }
    }
    &s[end..]
}

// Keep a leading quote on literals to distinguish them from identifiers.
fn tokens(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    tokenize(s, |_, token| out.push(token));
    out
}

// Supply the source suffix too, so a caller can match line boundaries
// without treating text inside comments or multiline strings as Rust.
pub fn tokenize<'a>(mut s: &'a str, mut emit: impl FnMut(&'a str, &'a str)) {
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
            s = after_block_comment(s);
            continue;
        }
        if let Some(raw) = ["r", "br", "cr"].iter().find_map(|p| s.strip_prefix(p)) {
            let body = raw.trim_start_matches('#');
            let hashes = &raw[..raw.len() - body.len()];
            if let Some(literal) = body.strip_prefix('"')
                && let Some((value, rest)) = literal.split_once(&format!("\"{hashes}"))
            {
                emit(s, &body[..value.len() + 1]);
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
            emit(s, &s[..end + 1]);
            s = &literal[end + 1..];
            continue;
        }
        let n = s
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(s.len())
            .max(s.ceil_char_boundary(1));
        emit(s, &s[..n]);
        s = &s[n..];
    }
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

    #[cfg(unix)]
    #[test]
    fn non_utf8_paths_cannot_alias_a_replacement_character() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let path = Path::new(OsStr::from_bytes(b"vendor/\xff.txt"));
        assert!(repository_path(path).is_err());
        assert_eq!(
            repository_path(Path::new("vendor/�.txt")).unwrap(),
            "vendor/�.txt"
        );
    }

    #[test]
    fn concatenation_joins_text_and_keeps_only_a_known_directory() {
        for (source, value) in [
            (r#", "/a/", "b.txt")"#, "pkg/a/b.txt"),
            (r#", "-data", "/b.txt",)"#, "pkg-data/b.txt"),
            (r#", "/a/b", stringify!(c))"#, "pkg/a"),
            (r#", "-", stringify!(c))"#, "pkg-"),
        ] {
            assert_eq!(concatenation("pkg", &tokens(source)), value, "{source}");
        }
    }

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
