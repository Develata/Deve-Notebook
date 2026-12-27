//! `root restore`, `root card` and `root drill`. They contact no host.

use super::{FROM_PASSPHRASE, Place, RootFile, card, check_terminal, claim, read, terminal, typed};
use crate::{
    cli::{
        Found,
        args::Backup,
        error::Failure,
        find,
        output::{Answer, Object, Output},
    },
    init::{Locations, Presented, trusted_descriptor},
    paper_card::PaperCard,
    root_file,
    root_payload::RootPayload,
};
use deve_ledger::Descriptor;
use deve_local::state;
use std::{cell::Cell, fs::File, io::Write, path::PathBuf, time::Instant};

/// The places of a command whose repository is known: by its configuration, or by `--repo`.
fn found(place: Place) -> Result<(Found, Option<Instant>), Failure> {
    let found = find(
        place.common,
        place.default_root,
        place.exe,
        place.uid,
        place.began,
    )?;
    let until = found.until.map(|until| until.into_std());
    Ok((found, until))
}

/// The root of a repository that is known, from its file.
pub fn unlocked(
    found: &Found,
    key: &RootFile,
    until: Option<Instant>,
) -> Result<RootPayload, Failure> {
    let (_, descriptor) = descriptor(found)?;
    let why = Cell::new(None);
    let mut ask = |new| {
        key.ask(new, until)
            .map_err(|error| why.set(Some(error)))
            .ok()
    };
    let (repo, options) = (found.place.repo, key.options(until));
    let opened = root_file::open_known(&key.path, repo, descriptor, &mut ask, options);
    opened.map_err(|error| why.take().unwrap_or_else(|| error.into()))
}

/// The descriptor in the configuration of the store, if it is there.
fn descriptor(found: &Found) -> Result<(PathBuf, Option<Descriptor>), Failure> {
    let path = state::configuration(&found.root, found.place.real());
    // Every directory on the way is this user's alone.
    let there = state::below(&found.root, &path)?.is_some();
    let descriptor = there.then(|| trusted_descriptor(&path));
    match descriptor.transpose() {
        Ok(descriptor) => Ok((path, descriptor.flatten())),
        Err(error) => {
            let places = Locations {
                device: &found.place.device_dir,
                config: &path,
                root: &path,
                store: found.place.real(),
            };
            Err(Failure::init(error, &places, None))
        }
    }
}

/// Make a root file from a backup, for the repository that the user names.
pub fn restore(output: &mut Output<'_>, place: Place, key: RootFile, from: Backup) -> Answer {
    let from = match from {
        Backup::File { path, passphrase } => Some((path, claim(FROM_PASSPHRASE, passphrase)?)),
        Backup::Card => None,
    };
    if key.passphrase.is_none() || !matches!(&from, Some((_, Some(_)))) {
        check_terminal("a passphrase or the recovery card has to be typed")?;
    }
    let (found, until) = found(place)?;
    let repo = found.place.repo;
    let data = [found.place.real(), &found.root];
    root_file::check_outside(&key.path, &data)?;
    let options = key.options(until);
    match from {
        Some((path, passphrase)) => {
            let old = match &passphrase {
                Some(from) => read(FROM_PASSPHRASE, from, until)?,
                None => typed(&path, false, until)?,
            };
            let new = key.ask(true, until)?;
            root_file::restore(&path, &key.path, repo, old, new, options)?;
        }
        None => {
            let input = card::typed(&mut terminal(card::WHAT)?, until)?;
            let card = PaperCard {
                version: input.version,
                words: input.words,
                nonce: input.nonce,
                repo: input.repo,
            };
            // A wrong card is told before a passphrase is asked for.
            card.decode()?.verify_pin(repo)?;
            card.restore(repo, &key.path, key.ask(true, until)?, options)?;
        }
    }
    output.people(|out| {
        writeln!(out, "repository {}", crate::session::spelled(&repo))?;
        writeln!(out, "the root file is there, and opens with its passphrase")
    })?;
    Ok(Some(Box::new(Object::new().put("repo", &repo).value())))
}

/// Show the card of the store's repository.
pub fn card(output: &mut Output<'_>, place: Place, key: RootFile, to: Option<File>) -> Answer {
    if key.passphrase.is_none() || to.is_none() {
        check_terminal(card::WHAT)?;
    }
    let (found, until) = found(place)?;
    let card = PaperCard::encode(&unlocked(&found, &key, until)?);
    let presented = match to {
        Some(mut to) => card::give(&card, &mut to, until)?,
        None => card::show(&card, until)?,
    };
    let verified = matches!(presented, Presented::Verified(_));
    checked(output, found.place.repo, verified)
}

/// Compare the card on paper with the configuration of the store.
pub fn drill(output: &mut Output<'_>, place: Place) -> Answer {
    check_terminal(card::WHAT)?;
    let (found, until) = found(place)?;
    let (path, descriptor) = descriptor(&found)?;
    let repo = found.place.repo;
    let descriptor = descriptor.ok_or_else(|| Failure::no_descriptor(&path))?;
    let mut terminal = terminal(card::WHAT)?;
    card::check_paper(&mut terminal, repo, descriptor, until)??;
    checked(output, repo, true)
}

fn checked(output: &mut Output<'_>, repo: deve_model::RepoId, verified: bool) -> Answer {
    output.people(|out| {
        writeln!(out, "repository {}", crate::session::spelled(&repo))?;
        match verified {
            true => writeln!(out, "the card on paper is right"),
            false => writeln!(
                out,
                "the card on paper was not checked: `deve root drill` does it"
            ),
        }
    })?;
    let result = Object::new().put("repo", &repo).put("verified", &verified);
    Ok(Some(Box::new(result.value())))
}
