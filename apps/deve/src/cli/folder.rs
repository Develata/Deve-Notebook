//! Local folder controls use the host connection but never a request ID.
mod attach;
pub(super) use attach::attach;

use super::{
    Found,
    entry::hex,
    output::{Answer, Output, line},
    write,
};
use crate::session::{CallError, Client, spelled, unexpected};
use deve_model::wire::{Call, Empty, Error, FolderForget, Reply};
use deve_protocol::client::Response;
use std::io::Write;

pub(super) async fn status(client: &mut Client, out: &mut Output<'_>) -> Answer {
    let state = match client
        .call(&Call::FolderStatus(Empty {}))
        .await
        .map_err(CallError::from)?
    {
        Response::Result(Reply::FolderStatus(state)) => state,
        other => return Err(unexpected(other).into()),
    };
    out.people(|paper| {
        writeln!(
            paper,
            "folder: {}\npath: {}\nauthor: {}\nstrategy: {}\nidentity: {}\nopen probe: {}",
            hex(&state.id),
            line(&String::from_utf8_lossy(&state.path.0)),
            spelled(&state.author),
            if state.exchange {
                "exchange"
            } else {
                "two renames"
            },
            state.identity,
            state.can_ask
        )?;
        writeln!(
            paper,
            "watcher: {}\nscanning: {}",
            state.watcher, state.scanning
        )?;
        writeln!(
            paper,
            "{} open candidates: deve folder candidates",
            state.candidates
        )?;
        if let Some(time) = state.last_scan {
            writeln!(paper, "last scan: {time}")?;
        }
        if let Some(time) = state.since {
            writeln!(paper, "since: {time}")?;
        }
        if let Some(path) = &state.largest {
            writeln!(
                paper,
                "largest file: {} ({} bytes)",
                hex(&path.0),
                state.largest_size
            )?;
        }
        if let Some(pid) = state.holder {
            writeln!(paper, "open by PID {pid}")?;
        }
        if let (Some(changed), Some(known), Some(missing)) =
            (state.changed, state.recognised, state.missing)
        {
            writeln!(
                paper,
                "{changed} changed, {known} with known text, {missing} missing"
            )?;
        }
        if let Some(code) = state.code {
            if state.deveignore_line.is_some() {
                write!(paper, "new files waiting: {}", code.name())?;
            } else {
                write!(paper, "waiting: {}", code.name())?;
            }
            if let Some(os) = state.system {
                write!(paper, " (OS {os})")?;
            }
            if let Some(number) = state.deveignore_line {
                write!(paper, " (.deveignore line {number})")?;
            }
            writeln!(paper)?
        }
        Ok(())
    })?;
    if state.problems != 0 {
        listing(client, out, List::Problems).await?;
    }
    Ok(Some(Box::new(state)))
}

pub(super) async fn forget(
    client: &mut Client,
    out: &mut Output<'_>,
    id: [u8; 16],
    yes: bool,
    found: &Found,
) -> Answer {
    let mut request = Call::FolderForget(FolderForget { id, yes });
    let mut response = client.call(&request).await.map_err(CallError::from)?;
    if !yes
        && !out.is_json()
        && let Response::Error(Error::NeedsConfirmation(names)) = &response
    {
        let mut message = format!("Forget the detached records for {}?", hex(&id));
        for name in &names.old {
            message.push_str(&format!(" Old file {}.", hex(&name.0)))
        }
        for node in &names.publishes {
            message.push_str(&format!(" Open publish {}.", hex(&node.0)))
        }
        if names.incomplete {
            message.push_str(" The list may be incomplete.")
        }
        if write::confirmed(vec![message.clone()], found.until).await? == Some(true) {
            request = Call::FolderForget(FolderForget { id, yes: true });
            response = client.call(&request).await.map_err(CallError::from)?;
        } else {
            let mut refusal = unexpected(response);
            if let CallError::Refused(why) = &mut refusal {
                why.text = format!("{message} {}", why.text);
            }
            return Err(refusal.into());
        }
    }
    match response {
        Response::Result(Reply::FolderForget(done)) => {
            out.people(|paper| writeln!(paper, "forgot folder {}", hex(&id)))?;
            Ok(Some(Box::new(done)))
        }
        other => Err(unexpected(other).into()),
    }
}

use super::{args::FolderAction as Action, error::Failure, output::End};
use crate::checkout::Target;
use deve_model::wire::{
    Bytes, ErrorCode, FolderCandidate as Proposal, FolderCopy, FolderExport, FolderMarkId,
    FolderMarks, FolderOffset, FolderPath, FolderProblem, FolderScan, FolderShowCandidate,
    FolderShowMark, FolderTarget,
};
use std::os::unix::ffi::OsStringExt;

const MAX_PAGES: usize = 1_048_576;

fn inconsistent() -> End {
    Failure::host_io("the folder result changed or failed to advance").into()
}

fn key(copy: &FolderCopy) -> String {
    let owner = copy.doc.as_ref().map_or_else(|| "old".into(), spelled_id);
    format!("{owner}:{}", hex(&copy.key.0))
}
fn spelled_id(id: &deve_model::NodeId) -> String {
    spelled(id)
}
fn note(id: &FolderMarkId) -> String {
    format!("{}:{}:{}", spelled(&id.doc), id.number, hex(&id.stamp))
}
fn reason(bytes: &Bytes) -> String {
    line(&String::from_utf8_lossy(&bytes.0))
}

fn problem(p: &FolderProblem) -> String {
    let what = p
        .doc
        .as_ref()
        .map(spelled_id)
        .or_else(|| p.path.as_ref().map(reason))
        .unwrap_or_else(|| "folder".into());
    let mut state = p
        .code
        .map_or_else(|| "pending".into(), |code| code.name().to_string());
    if let Some(n) = p.system {
        state.push_str(&format!(" (OS {n})"));
    }
    if p.missing {
        state.push_str(" missing");
    }
    if let Some(t) = p.since {
        state.push_str(&format!(" since {t}"));
    }
    format!("{what}  {state}")
}

enum List {
    Problems,
    Kept,
    Candidates,
    Marks(bool),
}

async fn listing(client: &mut Client, out: &mut Output<'_>, what: List) -> Answer {
    let mut offset = 0;
    for _ in 0..MAX_PAGES {
        let page = FolderOffset { offset };
        let call = match what {
            List::Problems => Call::FolderProblems(page),
            List::Kept => Call::FolderKept(page),
            List::Candidates => Call::FolderCandidates(page),
            List::Marks(saved_over) => Call::FolderMarks(FolderMarks { offset, saved_over }),
        };
        let (next, count) = match client.call(&call).await.map_err(CallError::from)? {
            Response::Result(Reply::FolderProblems(page)) => {
                out.page(&page, |paper| {
                    page.problems
                        .iter()
                        .try_for_each(|p| writeln!(paper, "{}", problem(p)))
                })?;
                (page.next, page.problems.len())
            }
            Response::Result(Reply::FolderKept(page)) => {
                out.page(&page, |paper| {
                    page.copies
                        .iter()
                        .try_for_each(|v| writeln!(paper, "{}  {} bytes", key(&v.id), v.bytes))
                })?;
                (page.next, page.copies.len())
            }
            Response::Result(Reply::FolderCandidates(page)) => {
                out.page(&page, |paper| {
                    page.candidates.iter().try_for_each(|v: &Proposal| {
                        let at = v.time.map_or_else(|| "unknown".into(), |t| t.to_string());
                        writeln!(
                            paper,
                            "{}  {}  {}  {at}",
                            hex(&v.branch.0),
                            spelled(&v.doc),
                            reason(&v.reason)
                        )
                    })
                })?;
                (page.next, page.candidates.len())
            }
            Response::Result(Reply::FolderMarks(page)) => {
                out.page(&page, |paper| {
                    page.marks.iter().try_for_each(|v| {
                        writeln!(
                            paper,
                            "{}  {}  {}..{}",
                            note(&v.id),
                            reason(&v.reason),
                            v.start,
                            v.end
                        )
                    })
                })?;
                (page.next, page.marks.len())
            }
            other => return Err(unexpected(other).into()),
        };
        let Some(n) = next else {
            return Ok(None);
        };
        if n <= offset || offset.checked_add(count as u64) != Some(n) {
            return Err(inconsistent());
        }
        offset = n;
    }
    Err(inconsistent())
}

async fn content(
    client: &mut Client,
    out: &mut Output<'_>,
    what: Action,
    target: Option<Target>,
    command: &Found,
) -> Answer {
    use sha2::{Digest, Sha256};
    let mut draft = target.as_ref().map(Target::begin).transpose()?;
    let mut hash = Sha256::new();
    let mut stamp = match &what {
        Action::Export(copy, _) => Some(*copy.key.0.first_chunk::<32>().ok_or_else(inconsistent)?),
        _ => None,
    };
    let mut offset = 0;
    for _ in 0..MAX_PAGES {
        let call = match &what {
            Action::Export(copy, _) => Call::FolderExport(FolderExport {
                copy: copy.clone(),
                offset,
            }),
            Action::Candidate(branch) => Call::FolderCandidateShow(FolderShowCandidate {
                branch: *branch,
                offset,
            }),
            Action::Mark(id) => Call::FolderMarkShow(FolderShowMark {
                id: id.clone(),
                offset,
            }),
            _ => unreachable!("content command"),
        };
        let block = match client.call(&call).await.map_err(CallError::from)? {
            Response::Result(
                Reply::FolderExport(block)
                | Reply::FolderCandidateShow(block)
                | Reply::FolderMarkShow(block),
            ) => block,
            other => return Err(unexpected(other).into()),
        };
        if stamp
            .replace(block.stamp)
            .is_some_and(|prev| prev != block.stamp)
        {
            return Err(inconsistent());
        }
        if let Some(file) = draft.as_mut() {
            file.write_bytes(&block.data.0)?;
            hash.update(&block.data.0);
        } else {
            let text = std::str::from_utf8(&block.data.0).map_err(|_| inconsistent())?;
            out.page(&block, |paper| paper.content(text))?;
        }
        let Some(n) = block.next else {
            if let Some(file) = draft {
                // An old descriptor can still write between blocks,
                // even twice inside one filesystem clock tick.
                if <[u8; 32]>::from(hash.finalize()) != block.stamp {
                    return Err(inconsistent());
                }
                file.publish(|| command.in_time().map_err(End::from))?;
                let total = offset + block.data.0.len() as u64;
                out.people(|p| writeln!(p, "Exported {total} bytes"))?;
                return Ok(Some(Box::new(total)));
            }
            out.people(|p| writeln!(p))?;
            return Ok(None);
        };
        if n <= offset || offset.checked_add(block.data.0.len() as u64) != Some(n) {
            return Err(inconsistent());
        }
        offset = n;
    }
    Err(inconsistent())
}

async fn consent(out: &mut Output<'_>, found: &Found, yes: bool) -> Result<(), End> {
    let requests = write::folder_requests(found)?;
    if requests.is_empty() {
        return Ok(());
    }
    let names = requests
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let prompt = format!("Open requests {names}. Continue without settling them?");
    if !yes
        && (out.is_json()
            || write::confirmed(vec![prompt.clone()], found.until).await? != Some(true))
    {
        return Err(Failure::needs_confirmation(&prompt).into());
    }
    out.page(&requests, |p| writeln!(p, "Still open  {names}"))?;
    Ok(())
}

pub(super) async fn control(
    client: &mut Client,
    out: &mut Output<'_>,
    what: Action,
    target: Option<Target>,
    found: &Found,
) -> Answer {
    let call = match what {
        Action::Kept => return listing(client, out, List::Kept).await,
        Action::Marks(saved) => return listing(client, out, List::Marks(saved)).await,
        Action::Candidates => return listing(client, out, List::Candidates).await,
        Action::Candidate(_) | Action::Mark(_) | Action::Export(..) => {
            return content(client, out, what, target, found).await;
        }
        Action::Clear(id) => Call::FolderMarkClear(id),
        Action::Detach => Call::FolderDetach(Empty {}),
        Action::Scan(full) => Call::FolderScan(FolderScan { full }),
        Action::Discard(copy) => Call::FolderDiscard(copy),
        Action::Move(path) => {
            let path = std::path::absolute(&path).map_err(Failure::host_io)?;
            Call::FolderMove(FolderPath {
                path: Bytes(path.into_os_string().into_vec()),
            })
        }
        Action::Resume(doc, yes) | Action::Restore(doc, yes) => {
            if doc.is_none() {
                consent(out, found, yes).await?;
            }
            if matches!(what, Action::Resume(..)) {
                Call::FolderResume(FolderTarget { doc })
            } else {
                Call::FolderRestore(FolderTarget { doc })
            }
        }
    };
    found.in_time()?;
    let kept = matches!(&call, Call::FolderDiscard(copy) if copy.doc.is_some());
    match client.call(&call).await.map_err(CallError::from)? {
        Response::Error(error @ Error::PathBlocked(_)) if kept => {
            let mut refusal = crate::session::Refusal::from(error);
            refusal.text =
                "This copy is still referenced by a folder record or an old file.".into();
            Err(CallError::Refused(refusal).into())
        }
        Response::Result(Reply::FolderScan(done)) => {
            out.people(|p| {
                writeln!(
                    p,
                    "folder.scan completed, {} saves put in candidates: deve folder candidates",
                    done.candidates
                )
            })?;
            Ok(Some(Box::new(done)))
        }
        Response::Result(Reply::FolderDetach(detached)) => {
            out.people(|p| {
                writeln!(
                    p,
                    "Detached folder {}. Files and records retained.",
                    hex(&detached.id)
                )
            })?;
            Ok(Some(Box::new(detached)))
        }
        Response::Result(
            Reply::FolderResume(done)
            | Reply::FolderRestore(done)
            | Reply::FolderMove(done)
            | Reply::FolderDiscard(done)
            | Reply::FolderMarkClear(done),
        ) => {
            out.people(|p| writeln!(p, "{} completed", call.method().name()))?;
            Ok(Some(Box::new(done)))
        }
        other => Err(unexpected(other).into()),
    }
}

/// Keep the Phase 2 response unchanged. The second query is independent.
pub(super) async fn summary(client: &mut Client, out: &mut Output<'_>) -> Result<(), End> {
    let message = match client.call(&Call::FolderStatus(Empty {})).await {
        Ok(Response::Result(Reply::FolderStatus(s))) => {
            let state = match s.code {
                Some(code @ (ErrorCode::FolderHalted | ErrorCode::FolderRestored)) => {
                    format!("halted ({})", code.name())
                }
                Some(c) => match (s.deveignore_line, s.system) {
                    (Some(line), _) => format!("{} (.deveignore line {line})", c.name()),
                    (_, Some(os)) => format!("{} (OS {os})", c.name()),
                    _ => format!("{} waiting or failed ({})", s.problems, c.name()),
                },
                None if s.scanning => "scanning".into(),
                None if s.problems == 0 => "clean".into(),
                None => format!("{} waiting or failed", s.problems),
            };
            if out.is_json() {
                out.page(&s, |_| Ok(()))?;
            }
            state
        }
        Ok(Response::Error(Error::NoFolder(_))) => "none".into(),
        Ok(Response::Error(error)) => error.code().name().into(),
        _ => "unavailable".into(),
    };
    out.people(|p| writeln!(p, "folder: {message}"))
}
