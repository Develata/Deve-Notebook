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
    pub fn production(&self) -> bool {
        self.matrix.is_some()
            && self.matrix
                == self
                    .root
                    .join(crate::matrix::PRODUCTION)
                    .canonicalize()
                    .ok()
    }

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

    fn read(&mut self, path: &str) -> Result<&str, String> {
        if self
            .matrix
            .as_ref()
            .is_some_and(|matrix| *matrix == self.root.join(path))
        {
            return Err("a matrix cannot serve as its own spec".into());
        }
        self.specs
            .entry(path.into())
            .or_insert_with(|| {
                read_tracked(
                    self.root,
                    path,
                    self.tracked.as_ref().map_err(Clone::clone)?,
                )
            })
            .as_deref()
            .map_err(Clone::clone)
    }

    pub fn row_ids(&mut self) -> Result<&str, String> {
        self.read("docs/acceptance/row-ids.txt")
    }

    pub fn rust(&mut self, path: &str) -> Result<&str, String> {
        check_path(path)?;
        if path.starts_with("docs/") || !path.ends_with(".rs") {
            return Err("expected a Rust source outside docs/".into());
        }
        self.read(path)
    }

    pub fn document(&mut self, path: &str) -> Result<&str, String> {
        check_path(path)?;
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
        self.read(path)
    }

    pub fn check_spec(
        &mut self,
        spec: &str,
        quote: Option<&str>,
    ) -> Result<(), (&'static str, String)> {
        let (path, anchor) = split_spec(spec);
        let contents = self.document(path).map_err(|error| ("spec_path", error))?;
        let section = match anchor {
            Some(heading) => section(contents, path, heading)?,
            None if quote.is_none() => {
                return Err(("spec_anchor", "spec needs a #Heading or a quote".into()));
            }
            None => contents,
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

fn check_path(path: &str) -> Result<(), String> {
    if !valid_repository_path(path) {
        return Err(format!("spec path {path:?} must be repository-relative"));
    }
    Ok(())
}

fn read_tracked(root: &Path, path: &str, tracked: &BTreeSet<String>) -> Result<String, String> {
    if !tracked.contains(path) {
        return Err(format!(
            "cannot read spec path {path:?}: expected an exact Git-tracked path"
        ));
    }
    let detail = |error| format!("cannot read spec path {path:?}: {error}");
    let resolved = root.join(path).canonicalize().map_err(detail)?;
    if resolved != root.join(path) || !resolved.is_file() {
        return Err(format!(
            "spec path {path:?} must name a regular repository file without symlinks"
        ));
    }
    fs::read_to_string(resolved).map_err(detail)
}

pub fn split_spec(spec: &str) -> (&str, Option<&str>) {
    match spec.split_once('#') {
        Some((path, heading)) => (path, Some(heading)),
        None => (spec, None),
    }
}

pub fn section<'a>(
    contents: &'a str,
    path: &str,
    heading: &str,
) -> Result<&'a str, (&'static str, String)> {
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
        })
}

// A section includes its subsections up to the next peer or higher heading.
fn heading_section<'a>(contents: &'a str, anchor: &str) -> Result<Option<&'a str>, ()> {
    let mut section = None;
    let mut end = None;
    let mut matched = false;
    for block in markdown(contents) {
        let Block::Heading {
            level,
            start,
            after,
            title,
            atx,
        } = block
        else {
            continue;
        };
        if let Some((depth, _)) = section
            && level <= depth
        {
            end.get_or_insert(start);
        }
        if !anchor.is_empty() && title == anchor {
            if matched {
                return Err(());
            }
            matched = true;
            if atx {
                section = Some((level, after));
            }
        }
    }
    Ok(section.map(|(_, start)| &contents[start..end.unwrap_or(contents.len())]))
}

enum Block<'a> {
    Heading {
        level: usize,
        start: usize,
        after: usize,
        title: &'a str,
        atx: bool,
    },
    Text(&'a str),
    Other,
}

fn markdown(contents: &str) -> impl Iterator<Item = Block<'_>> {
    let mut fence = None;
    let mut html_end: Option<&str> = None;
    let mut paragraph = None;
    let mut offset = 0;
    contents.split_inclusive('\n').map(move |raw| {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim_start_matches(' ');
        let previous = paragraph.take();
        if let Some(end_tag) = html_end {
            if line.to_ascii_lowercase().contains(end_tag) {
                html_end = None;
            }
            return Block::Other;
        }
        if line.len() - trimmed.len() > 3 || trimmed.is_empty() {
            return Block::Other;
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
            return Block::Other;
        }
        if width >= 3 && (marker == b'~' || marker == b'`' && !rest.contains('`')) {
            fence = Some((marker, width));
            return Block::Other;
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
            return Block::Other;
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
                let Some(start) = previous else {
                    return Block::Other;
                };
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
                return Block::Text(line);
            };
        Block::Heading {
            level,
            start,
            after: offset,
            atx: title.is_some(),
            title: title.unwrap_or_else(|| contents[start..line_start].trim()),
        }
    })
}

pub fn headings(contents: &str) -> impl Iterator<Item = &str> {
    markdown(contents).filter_map(|block| match block {
        Block::Heading {
            title, atx: true, ..
        } => Some(title),
        _ => None,
    })
}

pub struct Table<'a> {
    pub header: Vec<&'a str>,
    rows: Vec<&'a str>,
}

impl<'a> Table<'a> {
    pub fn column(self, index: usize) -> impl Iterator<Item = &'a str> {
        self.rows
            .into_iter()
            .filter_map(move |line| cells(line).nth(index))
    }
}

fn cells(line: &str) -> impl Iterator<Item = &str> {
    let line = line.strip_prefix('|').unwrap_or(line).trim_end();
    let line = line.strip_suffix('|').unwrap_or(line);
    let mut escaped = false;
    line.split(move |ch| {
        let boundary = ch == '|' && !escaped;
        escaped = ch == '\\' && !escaped;
        boundary
    })
    .map(str::trim)
}

pub fn tables(contents: &str) -> impl Iterator<Item = Table<'_>> {
    let mut lines = markdown(contents).peekable();
    std::iter::from_fn(move || {
        loop {
            let Block::Text(header) = lines.next()? else {
                continue;
            };
            let Some(Block::Text(separator)) = lines.peek() else {
                continue;
            };
            if !header.contains('|') || !separator.contains('|') {
                continue;
            }
            let separator: Vec<_> = cells(separator).collect();
            if !separator.iter().all(|cell| {
                let dashes = cell.trim_matches(':');
                !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
            }) {
                continue;
            }
            let header: Vec<_> = cells(header).collect();
            if header.len() != separator.len() {
                continue;
            }
            lines.next();
            let mut rows = Vec::new();
            while let Some(Block::Text(line)) =
                lines.next_if(|b| matches!(b, Block::Text(s) if s.contains('|')))
            {
                rows.push(line);
            }
            return Some(Table { header, rows });
        }
    })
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
