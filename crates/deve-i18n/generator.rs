//! Quoted dotted keys keep a message's table of forms unambiguous.
//! Only checked identifiers and Rust-escaped string literals enter the output.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
use toml::{Table, Value};

pub const EN: &str = "locales/en.toml";
pub const ZH: &str = "locales/zh-CN.toml";

fn identifier(s: &str) -> bool {
    // Keep the Rust interface in ASCII snake case, including in translated files.
    s.starts_with(|c: char| c == '_' || c.is_ascii_lowercase())
        && s.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
        && !matches!(
            s,
            "_" | "as"
                | "break"
                | "const"
                | "continue"
                | "crate"
                | "else"
                | "enum"
                | "extern"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "loop"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "unsafe"
                | "use"
                | "where"
                | "while"
                | "async"
                | "await"
                | "dyn"
                | "abstract"
                | "become"
                | "box"
                | "do"
                | "final"
                | "gen"
                | "macro"
                | "override"
                | "priv"
                | "try"
                | "typeof"
                | "unsized"
                | "virtual"
                | "yield"
        )
}

fn parameters(text: &str) -> Result<BTreeSet<&str>, String> {
    if text.trim().is_empty() {
        return Err("empty message".into());
    }
    let mut names = BTreeSet::new();
    let mut open = None;
    for (i, brace) in text.match_indices(['{', '}']) {
        match (brace, open) {
            ("{", None) => open = Some(i + 1),
            ("}", Some(start)) => {
                let name = &text[start..i];
                if !identifier(name) {
                    return Err(format!("invalid parameter {{{name}}}"));
                }
                if !names.insert(name) {
                    return Err(format!("repeated parameter {{{name}}}"));
                }
                open = None;
            }
            _ => return Err("unmatched brace".into()),
        }
    }
    if open.is_some() {
        return Err("unmatched brace".into());
    }
    Ok(names)
}

#[derive(PartialEq)]
enum Kind {
    Plain,
    Plural,
    Platform,
}

struct Message<'a> {
    kind: Kind,
    params: BTreeSet<&'a str>,
    forms: Vec<&'a str>,
}

fn message<'a>(value: &'a Value, file: &str) -> Result<Message<'a>, String> {
    let (kind, forms) = match value {
        Value::String(s) => (Kind::Plain, vec![s.as_str()]),
        Value::Table(table) => {
            let platforms = ["macos", "windows", "linux"];
            let (kind, required): (_, &[&str]) =
                if platforms.iter().any(|key| table.contains_key(*key)) {
                    (Kind::Platform, &platforms)
                } else if file == EN {
                    (Kind::Plural, &["one", "other"])
                } else {
                    (Kind::Plural, &["other"])
                };
            for form in table.keys() {
                if !required.contains(&form.as_str()) {
                    return Err(format!("unexpected form {form}"));
                }
            }
            let mut forms = Vec::new();
            for &form in required {
                let entry = table
                    .get(form)
                    .ok_or_else(|| format!("missing form {form}"))?;
                forms.push(
                    entry
                        .as_str()
                        .ok_or_else(|| format!("{form} must be a string"))?,
                );
            }
            (kind, forms)
        }
        _ => return Err("expected a string or forms".into()),
    };
    let params = parameters(forms[0])?;
    for text in &forms[1..] {
        if parameters(text)? != params {
            return Err("parameters differ between forms".into());
        }
    }
    if kind == Kind::Plural && !params.contains("count") {
        return Err("plural needs {count}".into());
    }
    Ok(Message {
        kind,
        params,
        forms,
    })
}

type Catalogue<'a> = BTreeMap<String, (&'a str, Message<'a>)>;

fn catalogue<'a>(file: &str, table: &'a Table) -> Result<Catalogue<'a>, String> {
    let mut messages = BTreeMap::new();
    for (key, value) in table {
        let path = key.replace('-', "_");
        if !path.split('.').all(identifier) {
            return Err(format!("{file}: {key}: invalid Rust name"));
        }
        let msg = message(value, file).map_err(|e| format!("{file}: {key}: {e}"))?;
        if let Some((other, _)) = messages.insert(path, (key.as_str(), msg)) {
            return Err(format!("{file}: {key}: same Rust name as {other}"));
        }
    }
    Ok(messages)
}

impl Message<'_> {
    fn render(&self) -> String {
        let text = |s: &str| {
            if self.params.is_empty() {
                return format!("{s:?}");
            }
            // The compiler expands the template. User text is never parsed.
            let mut call = format!("format!({s:?}");
            for name in &self.params {
                write!(call, ", {name} = arg_{name}").unwrap();
            }
            call.push(')');
            call
        };
        match self.kind {
            Kind::Plain => text(self.forms[0]),
            Kind::Plural if self.forms.len() == 1 => text(self.forms[0]),
            Kind::Plural => format!(
                "if singular {{ {} }} else {{ {} }}",
                text(self.forms[0]),
                text(self.forms[1])
            ),
            Kind::Platform => format!(
                "match ctx.platform {{ crate::Platform::Macos => {}, crate::Platform::Windows => {}, crate::Platform::Linux => {} }}",
                text(self.forms[0]),
                text(self.forms[1]),
                text(self.forms[2])
            ),
        }
    }
}

fn function(out: &mut String, name: &str, key: &str, en: &Message<'_>, zh: &Message<'_>) {
    writeln!(out, "/// Catalogue key \x60{key}\x60.").unwrap();
    write!(out, "pub fn {name}(ctx: crate::Context").unwrap();
    for param in &en.params {
        let ty = if *param == "count" { "u64" } else { "&str" };
        write!(out, ", arg_{param}: {ty}").unwrap();
    }
    let ty = if en.params.is_empty() {
        "&'static str"
    } else {
        "String"
    };
    writeln!(out, ") -> {ty} {{").unwrap();
    if en.kind == Kind::Plural {
        out.push_str("let singular = arg_count == 1;\n");
    }
    if en.params.contains("count") {
        out.push_str("let arg_count = ctx.number(arg_count);\n");
    }
    writeln!(
        out,
        "match ctx.locale {{ crate::Locale::En => {}, crate::Locale::ZhCn => {} }}\n}}",
        en.render(),
        zh.render()
    )
    .unwrap();
}

fn parse(file: &str, input: &str) -> Result<Table, String> {
    toml::from_str(input).map_err(|e| format!("{file}: {e}"))
}

pub fn generate(source: &str, translation: &str) -> Result<String, String> {
    let source = parse(EN, source)?;
    let translation = parse(ZH, translation)?;
    let english = catalogue(EN, &source)?;
    let chinese = catalogue(ZH, &translation)?;
    for key in translation.keys() {
        if !source.contains_key(key) {
            return Err(format!("{EN}: {key}: missing key"));
        }
    }

    let mut out = String::new();
    let mut examples = String::new();
    let mut modules = Vec::new();
    // The sorted paths keep each module contiguous.
    for (path, (key, en)) in &english {
        let Some((other, zh)) = chinese.get(path).filter(|(k, _)| k == key) else {
            return Err(format!("{ZH}: {key}: missing key"));
        };
        if en.kind != zh.kind {
            return Err(format!("{ZH}: {other}: different message kind"));
        }
        if en.params != zh.params {
            return Err(format!(
                "{ZH}: {other}: parameters differ, expected {:?}",
                en.params
            ));
        }
        let mut parts: Vec<_> = path.split('.').collect();
        let name = parts.pop().unwrap();
        let common = modules
            .iter()
            .zip(&parts)
            .take_while(|(a, b)| a == b)
            .count();
        for _ in modules.drain(common..) {
            out.push_str("}\n");
        }
        for &part in &parts[common..] {
            writeln!(out, "/// Messages for \x60{part}\x60.\npub mod {part} {{").unwrap();
            modules.push(part);
        }
        function(&mut out, name, key, en, zh);
        let borrow = if en.params.is_empty() { "" } else { "&" };
        write!(
            examples,
            "show({key:?}, {borrow}msg::{}(ctx",
            path.replace('.', "::")
        )
        .unwrap();
        for param in &en.params {
            examples.push_str(if *param == "count" {
                ", count"
            } else {
                ", sample"
            });
        }
        examples.push_str("));\n");
    }
    for _ in modules {
        out.push_str("}\n");
    }
    Ok(format!(
        "/// Checked messages grouped by surface.\npub mod msg {{\n{out}}}\n\
         #[cfg(test)] fn examples(ctx: Context, sample: &str, count: u64, mut show: impl FnMut(&str, &str)) {{\n{examples}}}\n"
    ))
}
