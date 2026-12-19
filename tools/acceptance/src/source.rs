use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

const LEGACY_PATH: &str = "docs/registry/acceptance-matrix.tsv";

pub struct Sources<'a> {
    root: &'a Path,
    matrix: Option<PathBuf>,
    tracked: Result<BTreeSet<String>, String>,
    specs: BTreeMap<String, Result<String, String>>,
}

impl<'a> Sources<'a> {
    pub fn new(root: &'a Path, matrix: &Path) -> Self {
        Self {
            root,
            matrix: matrix.canonicalize().ok(),
            tracked: crate::git(root, &["ls-files", "-z"])
                .map(|files| files.split_terminator('\0').map(str::to_owned).collect())
                .map_err(|e| e.to_string()),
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
        if self
            .matrix
            .as_ref()
            .is_some_and(|matrix| *matrix == self.root.join(path))
        {
            return Err(("spec_path", "a matrix cannot serve as its own spec".into()));
        }
        let contents = self.specs.entry(path.into()).or_insert_with(|| {
            read_spec(
                self.root,
                path,
                self.tracked.as_ref().map_err(Clone::clone)?,
            )
        });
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
                heading_section(contents, heading)
                    .map_err(|_| {
                        (
                            "spec_ambiguous",
                            format!("heading #{heading} occurs more than once in {path}"),
                        )
                    })?
                    .ok_or_else(|| {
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

pub fn valid_repository_path(path: &str) -> bool {
    !path.contains(['\\', ':'])
        && !path
            .split('/')
            .any(|part| matches!(part, "" | "." | "..") || part.eq_ignore_ascii_case(".git"))
}

fn read_spec(root: &Path, path: &str, tracked: &BTreeSet<String>) -> Result<String, String> {
    if !valid_repository_path(path) {
        return Err(format!("spec path {path:?} must be repository-relative"));
    }
    if !path.starts_with("docs/")
        || [
            "acceptance",
            "plan",
            "features",
            "acceptance-cases",
            "registry",
        ]
        .iter()
        .any(|dir| path.starts_with(&format!("docs/{dir}/")))
    {
        return Err(format!(
            "cannot read spec path {path:?}: expected governing document under docs/"
        ));
    }
    if !tracked.contains(path) {
        return Err(format!(
            "cannot read spec path {path:?}: expected an exact Git-tracked path"
        ));
    }
    let detail = |error| format!("cannot read spec path {path:?}: {error}");
    let resolved = root.join(path).canonicalize().map_err(detail)?;
    if resolved != root.join(path) {
        return Err(format!(
            "spec path {path:?} must name a regular repository file without symlinks"
        ));
    }
    fs::read_to_string(resolved).map_err(detail)
}

// A section includes its subsections up to the next peer or higher heading.
fn heading_section<'a>(contents: &'a str, anchor: &str) -> Result<Option<&'a str>, ()> {
    let mut section = None;
    let mut end = None;
    let mut fence = None;
    let mut html_end: Option<&str> = None;
    let mut matches = 0;
    let mut paragraph = None;
    let mut offset = 0;
    for raw in contents.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start_matches(' ');
        let previous = paragraph.take();
        if let Some(end_tag) = html_end {
            if line.to_ascii_lowercase().contains(end_tag) {
                html_end = None;
            }
            continue;
        }
        if line.len() - trimmed.len() > 3 || trimmed.is_empty() {
            continue;
        }
        let line = trimmed;
        let marker = line.as_bytes()[0];
        let width = if marker.is_ascii() {
            line.bytes().take_while(|&b| b == marker).count()
        } else {
            0
        };
        let rest = &line[width..];
        if let Some((start, min)) = fence {
            if marker == start && width >= min && rest.trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if width >= 3 && (marker == b'~' || marker == b'`' && !rest.contains('`')) {
            fence = Some((marker, width));
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if let Some((_, close)) = [
            ("<!--", "-->"),
            ("<details", "</details>"),
            ("<pre", "</pre>"),
        ]
        .into_iter()
        .find(|(open, _)| {
            lower.strip_prefix(open).is_some_and(|rest| {
                *open == "<!--" || rest.is_empty() || rest.starts_with(['>', ' ', '\t'])
            })
        }) {
            if !lower.contains(close) {
                html_end = Some(close);
            }
            continue;
        }
        let (level, start, title) =
            if marker == b'#' && width <= 6 && (rest.is_empty() || rest.starts_with([' ', '\t'])) {
                let title = rest.trim_end();
                let before_hashes = title.trim_end_matches('#');
                let heading = if before_hashes.ends_with([' ', '\t']) {
                    before_hashes.trim()
                } else {
                    title.trim_start()
                };
                (width, line_start, Some(heading))
            } else if matches!(marker, b'=' | b'-') && rest.trim().is_empty() {
                let Some(start) = previous else { continue };
                let text = contents[start..line_start].trim();
                if text == anchor {
                    matches += 1;
                }
                (if marker == b'=' { 1 } else { 2 }, start, None)
            } else {
                let list = line.strip_prefix(['-', '*', '+']).or_else(|| {
                    let after = line.trim_start_matches(|c: char| c.is_ascii_digit());
                    (after.len() < line.len())
                        .then(|| after.strip_prefix(['.', ')']))
                        .flatten()
                });
                if !list.is_some_and(|tail| tail.starts_with([' ', '\t'])) {
                    paragraph = Some(previous.unwrap_or(line_start));
                }
                continue;
            };
        if let Some((depth, _)) = section
            && level <= depth
        {
            end.get_or_insert(start);
        }
        if !anchor.is_empty() && title == Some(anchor) {
            matches += 1;
            section = Some((level, offset));
        }
        if matches > 1 {
            return Err(());
        }
    }
    Ok(section.map(|(_, start)| &contents[start..end.unwrap_or(contents.len())]))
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
        assert!(heading_section(text, "Real heading").unwrap().is_some());
        for anchor in ["Not a heading", "Fenced heading", "Indented code"] {
            assert!(heading_section(text, anchor).unwrap().is_none());
        }
    }

    #[test]
    fn section_survives_insertions_and_ends_at_a_peer_or_ancestor() {
        let body = "### Child\r\n~~~\r\n# Example\r\n~~~\r\nClause.\r\n";
        for prefix in ["", "Earlier text.\r\n\r\n"] {
            for next in ["## Peer", "# Parent", ""] {
                let text = format!("{prefix}## Gate ###\r\n{body}{next}");
                assert_eq!(heading_section(&text, "Gate").unwrap(), Some(body));
            }
        }
    }

    #[test]
    fn headings_ignore_html_and_respect_setext_context() {
        for block in [
            "<!--\n## Hidden\n-->",
            "<details open>\n## Hidden\n</details>",
        ] {
            assert_eq!(heading_section(block, "Hidden"), Ok(None));
        }
        for text in ["## Twin\n\nTwin\n---", "Twin\n---\n## Twin"] {
            assert!(heading_section(text, "Twin").is_err());
        }
        let text = "## Real\n- item\n---\nStill here.";
        assert!(
            heading_section(text, "Real")
                .unwrap()
                .unwrap()
                .contains("Still here.")
        );
    }

    #[test]
    fn missing_legacy_registry_is_allowed() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
        assert!(legacy_ids(&root).unwrap().is_none());
    }
}
