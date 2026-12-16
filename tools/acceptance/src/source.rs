use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const LEGACY_PATH: &str = "docs/registry/acceptance-matrix.tsv";

pub struct Sources<'a> {
    root: &'a Path,
    specs: BTreeMap<String, Result<String, String>>,
}

impl<'a> Sources<'a> {
    pub fn new(root: &'a Path) -> Self {
        Self {
            root,
            specs: BTreeMap::new(),
        }
    }

    pub fn check_spec(
        &mut self,
        spec: &str,
        quote: Option<&str>,
    ) -> Result<(), (&'static str, String)> {
        let (path, anchor) = match spec.split_once('#') {
            Some((path, heading)) => (path, Some(heading)),
            None => (spec, None),
        };
        let contents = self
            .specs
            .entry(path.into())
            .or_insert_with(|| read_spec(self.root, path));
        let contents = contents
            .as_ref()
            .map_err(|error| ("spec_path", error.clone()))?;
        let section = match anchor {
            Some(heading) => {
                if let Some(n) = heading.strip_prefix('L')
                    && !n.is_empty()
                    && n.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err((
                        "spec_line_anchor",
                        format!("line anchor #{heading} is not allowed in {path}"),
                    ));
                }
                heading_section(contents, heading).ok_or_else(|| {
                    (
                        "spec_anchor",
                        format!("heading #{heading} does not exist in {path}"),
                    )
                })?
            }
            None if quote.is_none() => {
                return Err(("spec_anchor", "spec needs a #Heading or a quote".into()));
            }
            None => contents.as_str(),
        };
        if let Some(quote) = quote {
            let Some(start) = contents.find(quote) else {
                return Err(("quote_missing", format!("quote not found in {path}")));
            };
            // Advance one character so overlapping occurrences count too.
            if contents[contents.ceil_char_boundary(start + 1)..].contains(quote) {
                return Err((
                    "quote_ambiguous",
                    format!("quote occurs more than once in {path}"),
                ));
            }
            if !section.contains(quote) {
                return Err((
                    "quote_outside_section",
                    format!("quote is outside the section {spec}"),
                ));
            }
        }
        Ok(())
    }
}

fn read_spec(root: &Path, path: &str) -> Result<String, String> {
    if path.contains(['\\', ':']) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return Err(format!("spec path {path:?} must be repository-relative"));
    }
    let detail = |error| format!("cannot read spec path {path:?}: {error}");
    let resolved = root.join(path).canonicalize().map_err(detail)?;
    if !resolved.starts_with(root) {
        return Err(format!(
            "spec path {path:?} resolves outside the repository"
        ));
    }
    fs::read_to_string(resolved).map_err(detail)
}

// A section includes its subsections up to the next peer or higher heading.
fn heading_section<'a>(contents: &'a str, anchor: &str) -> Option<&'a str> {
    let mut section = None;
    let mut fence = None;
    let mut offset = 0;
    for raw in contents.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start_matches(' ');
        if line.len() - trimmed.len() > 3 {
            continue;
        }
        let line = trimmed;
        let marker = line.as_bytes().first().copied();
        if let Some(marker @ (b'~' | b'\x60')) = marker {
            let width = line.bytes().take_while(|&b| b == marker).count();
            match fence {
                None if width >= 3 => fence = Some((marker, width)),
                Some((start, min))
                    if start == marker && width >= min && line[width..].trim().is_empty() =>
                {
                    fence = None;
                }
                _ => {}
            }
        }
        if fence.is_some() {
            continue;
        }
        let level = line.bytes().take_while(|&b| b == b'#').count();
        let title = &line[level..];
        if (1..=6).contains(&level) && (title.is_empty() || title.starts_with([' ', '\t'])) {
            if let Some((depth, start)) = section {
                if level <= depth {
                    return Some(&contents[start..line_start]);
                }
                continue;
            }
            let title = title.trim_end();
            let before_hashes = title.trim_end_matches('#');
            let heading = if before_hashes.ends_with([' ', '\t']) {
                before_hashes.trim()
            } else {
                title.trim_start()
            };
            if !heading.is_empty() && heading == anchor {
                section = Some((level, offset));
            }
        }
    }
    section.map(|(_, start)| &contents[start..])
}

pub fn legacy_ids(repo: &Path) -> Result<Option<BTreeSet<String>>, String> {
    let path: PathBuf = repo.join(LEGACY_PATH);
    let contents = match fs::read_to_string(&path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("cannot read {LEGACY_PATH}: {error}")),
    };
    let mut lines = contents.lines();
    let header = lines.next().unwrap_or_default();
    let column = |name| {
        header
            .split('\t')
            .position(|field| field == name)
            .ok_or_else(|| format!("{LEGACY_PATH} lacks the {name} column"))
    };
    let requirement = column("requirement_id")?;
    let case = column("case_id")?;
    let mut ids = BTreeSet::new();
    for (i, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        for column in [requirement, case] {
            let id = fields
                .get(column)
                .ok_or_else(|| format!("{LEGACY_PATH}:{} lacks an ID column", i + 2))?;
            if !matches!(*id, "" | "none") {
                ids.insert((*id).to_owned());
            }
        }
    }
    Ok(Some(ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_ignore_code_and_body_text() {
        let text = "### Real heading ###\nNot a heading\n~~~md\n## Fenced heading\n~~~\n    ## Indented code\n";
        assert!(heading_section(text, "Real heading").is_some());
        for anchor in ["Not a heading", "Fenced heading", "Indented code"] {
            assert!(heading_section(text, anchor).is_none());
        }
    }

    #[test]
    fn section_survives_insertions_and_ends_at_a_peer_or_ancestor() {
        let body = "### Child\r\n~~~\r\n# Example\r\n~~~\r\nClause.\r\n";
        for prefix in ["", "Earlier text.\r\n\r\n"] {
            for next in ["## Peer", "# Parent", ""] {
                let text = format!("{prefix}## Gate ###\r\n{body}{next}");
                assert_eq!(heading_section(&text, "Gate"), Some(body));
            }
        }
    }

    #[test]
    fn missing_legacy_registry_is_allowed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        assert!(legacy_ids(&root).unwrap().is_none());
    }
}
