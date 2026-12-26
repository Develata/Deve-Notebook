//! Reconstruct a visit through its exact heads, independently of the
//! current placement of the document. Never retain a 256-text archive.
use super::*;
use crate::folder::base::{self, Known, Text};
use deve_ledger::store::{Reader, TextView, codec::Run};
use deve_model::Target;

fn read(
    reader: &Reader,
    doc: DocId,
    heads: &Frontier,
    branch: BranchId,
) -> store::Result<TextView> {
    reader.at_cut(|cut| {
        cut.text_view(doc, heads, branch)?
            .map(|(text, _)| text)
            .ok_or(store::StoreError::FolderCorrupt(
                "unreadable folder version",
            ))
    })
}

pub(in crate::folder) fn text(
    reader: &Reader,
    doc: DocId,
    heads: &Frontier,
    branch: BranchId,
) -> store::Result<String> {
    Ok(read(reader, doc, heads, branch)?.text())
}

fn named(view: &TextView) -> std::result::Result<Text, base::Error> {
    Text::new(
        view.text(),
        view.visible_runs()
            .map(|(op, offset, len)| Run { op, offset, len }),
    )
}

fn check(version: &Version, current: Text) -> std::result::Result<Text, base::Error> {
    if version.text != Fingerprint::of(current.value.as_bytes()) {
        return Err(base::Error::Invalid);
    }
    Ok(current)
}

struct Versions<'a> {
    reader: &'a Reader,
    doc: DocId,
    current: TextView,
    visits: &'a History,
    previous: Option<(usize, ranges::Visible)>,
}

fn at(h: &History, n: usize) -> Option<&Visit> {
    if h.visits.len() == n {
        return h.witness.as_ref();
    }
    h.visits.iter().rev().nth(n)
}

impl Versions<'_> {
    fn version(&self, n: usize) -> std::result::Result<&Version, base::Error> {
        at(self.visits, n)
            .map(|v| &v.version)
            .ok_or(base::Error::Invalid)
    }
}

impl base::History for Versions<'_> {
    fn pieces(&mut self, newer: usize) -> std::result::Result<Vec<base::Piece>, base::Error> {
        let latest = match self.previous.take() {
            None if newer == 0 => ranges::Visible::at(&self.current, &self.version(0)?.heads)?,
            Some((i, shown)) if i == newer => shown,
            _ => return Err(base::Error::Invalid),
        };
        let old = ranges::Visible::at(&self.current, &self.version(newer + 1)?.heads)?;
        let result = latest.pieces(&old, &self.current)?;
        self.previous = Some((newer + 1, old));
        Ok(result)
    }
    fn older(&mut self, n: usize) -> std::result::Result<Text, base::Error> {
        let version = self.version(n)?;
        check(
            version,
            named(&read(
                self.reader,
                self.doc,
                &version.heads,
                BranchId::MAIN,
            )?)?,
        )
    }
    fn since(&mut self, n: usize) -> std::result::Result<Vec<DiffRun>, base::Error> {
        let chosen = self.version(n)?;
        ranges::delta(&self.current, &chosen.heads)
    }
}

fn seen_elsewhere(
    reader: &Reader,
    id: Token,
    file: &Source,
    fingerprint: Fingerprint,
) -> store::Result<Option<Known>> {
    let doc = file.before.node;
    let mut found = None;
    // An old file has an earlier N. A later publish can be familiar
    // even when another edit has already advanced MAIN.
    if file.old.is_some() && file.before.record.is_some() {
        let mut newer = false;
        let n = file.history().visits.last().unwrap();
        for v in &file.document().history.visits {
            if newer && v.version.text == fingerprint {
                return Ok(Some(Known::Elsewhere(v.version.heads.clone())));
            }
            newer |= v.version == n.version;
        }
    }
    reader.folder(|view| {
        view.visit::<Old>(&id, |(_, name), row| {
            // The old row inherits this file's prior visits. Only
            // a different visit is evidence from another file.
            if row.doc == doc
                && file.old.as_ref().is_none_or(|old| old.name != name)
                && let Some(last) = row.history.visits.last()
                && last.save
                && last.version.text == fingerprint
                && !file
                    .history()
                    .visits
                    .iter()
                    .any(|here| here.version == last.version)
            {
                found = Some(Known::Elsewhere(last.version.heads.clone()));
            }
            Ok(found.is_none())
        })?;
        if found.is_none() {
            view.visit::<Candidate>(&[], |_, item| {
                if item.doc == doc && item.version.text == fingerprint {
                    found = Some(Known::Candidate);
                }
                Ok(found.is_none())
            })?;
        }
        Ok(found)
    })
}

fn marks(history: &History, selected: Vec<base::Mark>) -> Result<Vec<Mark>> {
    // Visits can have many heads. Never expand a discarded range
    // into its own copy of the frontier.
    let skip = selected.len().saturating_sub(write::MARK_LIMIT);
    selected
        .into_iter()
        .skip(skip)
        .map(|m| {
            let version = at(history, m.at).ok_or(CORRUPT)?;
            Ok(Mark {
                kind: m.kind,
                intent: None,
                heads: version.version.heads.clone(),
                range: u64::from(m.start)..u64::from(m.end),
            })
        })
        .collect()
}

pub(super) fn decide(
    reader: &Reader,
    id: Token,
    file: &Source,
    draft: &str,
    fingerprint: Fingerprint,
) -> Result<Decision> {
    use base::History as _;
    let doc = file.before.node;
    let visits = file.history();
    let n = &visits.visits.last().ok_or(CORRUPT)?.version;
    let main = reader.at_cut(|cut| cut.heads(Target::Doc(doc), BranchId::MAIN))?;
    let current = read(reader, doc, &main, BranchId::MAIN)?;
    let now = named(&current)?;
    let previous;
    let last = if n.heads == main {
        if n.text != Fingerprint::of(now.value.as_bytes()) {
            return Err(CORRUPT);
        }
        &now
    } else {
        previous = check(n, named(&read(reader, doc, &n.heads, BranchId::MAIN)?)?)?;
        &previous
    };
    let mut versions = Versions {
        reader,
        doc,
        current,
        visits,
        previous: None,
    };
    let exact = visits.visits.iter().any(|v| v.version.text == fingerprint);
    let sources: Vec<_> = visits
        .visits
        .iter()
        .rev()
        .map(|v| {
            if v.save {
                base::Source::Save
            } else {
                base::Source::Publish
            }
        })
        .collect();

    // Between Swap and Close a save can restore the previous
    // bytes. After recovery those bytes still win as an observation
    // even if the staged version has joined the visit list.
    let prior = file.old.is_none()
        && file.answer() != Answer::Files
        && file.document().observed == fingerprint;
    let choice = if now.value == draft {
        base::Decision::Known(Known::Main)
    } else if last.value == draft || prior {
        base::Decision::Known(Known::Last)
    } else if let Some(known) = seen_elsewhere(reader, id, file, fingerprint)? {
        base::Decision::Known(known)
    } else if file.answer() == Answer::Notebook && exact {
        // The text is already in the ledger. Never turn a return to
        // an older file into an edit after the notebook was chosen.
        base::Decision::Known(Known::Candidate)
    } else if file.answer() == Answer::Notebook {
        base::Decision::Ask(Reason::Restored, diff(&last.value, draft)?)
    } else {
        base::Save {
            last,
            main: &now,
            draft,
            held: &sources,
            cut: visits.witness.is_some(),
            known: None,
            exact_older: exact,
        }
        .decide(&mut versions)?
    };
    let mut choice = match choice {
        base::Decision::Known(known) => {
            let version = match known {
                Known::Main => Some(Version {
                    heads: main.clone(),
                    text: fingerprint,
                }),
                Known::Elsewhere(heads) => Some(Version {
                    heads,
                    text: fingerprint,
                }),
                Known::Candidate | Known::Last => None,
            };
            Choice::Known(version)
        }
        base::Decision::Ask(reason, script) => Choice::Ask { reason, script },
        base::Decision::Edit {
            at: n,
            script,
            marks: selected,
        } => {
            let parents = versions.version(n)?.heads.clone();
            let delta = if parents == main {
                Vec::new()
            } else {
                versions.since(n)?
            };
            Choice::Edit {
                parents,
                script,
                delta,
                marks: marks(visits, selected)?,
            }
        }
    };
    if !matches!(choice, Choice::Known(_))
        && draft.len() < last.value.len()
        && draft.len().is_multiple_of(4096)
    {
        // A cut is always compared with N, including when the nearest
        // version was older. A question always starts on N.
        let script = diff(&last.value, draft)?;
        // A repeated suffix can slide all the way to the start.
        // If any equivalent alignment ends at EOF, a partial write
        // is possible. Keep the leftmost script for the actual ops.
        if script
            .iter()
            .last()
            .is_some_and(|(h, right)| (right + h.del) as usize == last.value.chars().count())
        {
            choice = Choice::Ask {
                reason: Reason::CutShort,
                script,
            };
        }
    }
    Ok(Decision { main, choice })
}

fn diff(n: &str, e: &str) -> Result<Script> {
    crate::diff::lines::lines(n, e, &mut Default::default(), true)
        .map_err(base::Error::from)
        .map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expand_only_the_latest_marks_into_version_heads() {
        let version = Version {
            heads: [deve_model::OpId::from_u64(7)].into(),
            text: Fingerprint::of(b""),
        };
        let visits = state::history(version, false);
        let input = (0..4097)
            .map(|start| base::Mark {
                kind: base::Kind::Kept,
                at: 0,
                start,
                end: start + 1,
            })
            .collect();
        let expanded = marks(&visits, input).unwrap();
        assert_eq!(expanded.len(), 1000);
        assert_eq!(expanded[0].range, 3097..3098);
        assert_eq!(expanded[999].range, 4096..4097);
    }
}
