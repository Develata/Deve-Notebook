//! Local folder controls use the host connection but never a request ID.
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
        if let Some(code) = state.code {
            writeln!(paper, "waiting: {}", code.name())?
        }
        Ok(())
    })?;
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
        if write::confirmed(message.clone(), found.until).await? == Some(true) {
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
