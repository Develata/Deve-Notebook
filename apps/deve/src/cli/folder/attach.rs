//! A negative answer never installs the trial directory. A positive
//! answer names the preview the person saw. Only --yes bypasses it.
use super::*;
use crate::{
    cli::entry::Notices,
    session::{Link, within},
};
use deve_model::wire::{FolderAttach, FolderAttachment};
use std::path::PathBuf;

fn counts(p: &FolderAttachment) -> String {
    format!(
        "{} incoming, {} outgoing, {} equal, {} blocked, {} missing{}",
        p.incoming,
        p.outgoing,
        p.equal,
        p.blocked,
        p.missing,
        if p.identity { "" } else { " (no identity)" }
    )
}

pub(in crate::cli) async fn attach(
    found: &Found,
    link: &mut Link,
    out: &mut Output<'_>,
    path: PathBuf,
    yes: bool,
) -> Answer {
    let offer = within(found.until, bind(found, link, out, path, yes)).await??;
    out.concluded(crate::cli::Outcome::Done);
    // Wait for the initial export before a possible immediate detach.
    // Once attached, even a deadline here is only a scan notice.
    let scan = async {
        let client = link.client().await?;
        match client
            .call(&Call::FolderScan(FolderScan { full: false }))
            .await
            .map_err(CallError::from)?
        {
            Response::Result(Reply::FolderScan(_)) => Ok(()),
            other => Err(crate::session::Stopped::from(unexpected(other))),
        }
    };
    if let Err(stopped) = within(found.until, scan).await.and_then(|r| r) {
        out.first_scan_failed(found.why(stopped).code);
    }
    Ok(Some(Box::new(offer)))
}

async fn bind(
    found: &Found,
    link: &mut Link,
    out: &mut Output<'_>,
    path: PathBuf,
    yes: bool,
) -> Result<FolderAttachment, End> {
    out.notices(Notices::counted(write::open(found)?));
    let location = std::path::absolute(&path).map_err(Failure::host_io)?;
    let name = line(&location.to_string_lossy());
    let mut request = FolderAttach {
        path: Bytes(location.into_os_string().into_vec()),
        yes,
        expected: None,
    };
    #[cfg(feature = "owner")]
    let mut asked = false;
    // One grant at most, one preview and one confirmed attempt. A
    // changing directory needs a new command, never an automatic yes.
    for _ in 0..3 {
        found.in_time()?;
        let client = link.client().await?;
        out.reached(found.place.repo, found.place.instance.clone());
        #[cfg(feature = "owner")]
        let host = client.host_key();
        let reply = client
            .call(&Call::FolderAttach(request.clone()))
            .await
            .map_err(CallError::from)?;
        let offer = match reply {
            Response::Result(Reply::FolderAttach(p)) => p,
            #[cfg(feature = "owner")]
            Response::Error(Error::FolderAuthorMissing(need)) if !asked && !out.is_json() => {
                if let Some(key) = need.device
                    && Some(key) == host
                    && crate::cli::owner::grant_editor(found, link, out, key, need.author).await?
                {
                    asked = true;
                    continue;
                }
                return Err(CallError::Refused(Error::FolderAuthorMissing(need).into()).into());
            }
            other => return Err(unexpected(other).into()),
        };
        let summary = counts(&offer);
        let Some(id) = offer.id else {
            let question = format!("Attach {name}? {summary}.");
            if request.yes {
                return Err(Failure::needs_confirmation(&format!(
                    "The folder or notebook changed. Review again. {question}"
                ))
                .into());
            }
            if out.is_json()
                || write::confirmed(vec![question.clone()], found.until).await? != Some(true)
            {
                return Err(Failure::needs_confirmation(&question).into());
            }
            request.yes = true;
            request.expected = Some(offer.stamp);
            continue;
        };
        out.people(|paper| {
            writeln!(
                paper,
                "Attached {} at {name}. {summary}.\nFor Syncthing add /.deve to .stignore.",
                hex(&id)
            )
        })?;
        return Ok(offer);
    }
    Err(inconsistent())
}
