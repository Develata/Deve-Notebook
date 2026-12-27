//! Folder controls are local to a device. Nothing in these commands
//! publishes a journal entry or confirms a pending one.
use super::*;
use deve_model::wire::{Bytes, FolderCopy, FolderMarkId};

#[derive(Debug, Eq, PartialEq)]
pub enum Action {
    /// End an active binding, preserving records and files.
    Detach,
    /// Force a scan, optionally reading unchanged files as well.
    Scan(bool),
    /// Change the recorded location after a move on disk.
    Move(PathBuf),
    /// The files are right.
    Resume(Option<NodeId>, bool),
    /// The notebook is right.
    Restore(Option<NodeId>, bool),
    /// A page at a time, including unowned old files.
    Kept,
    /// Copy into a fresh file.
    Export(FolderCopy, PathBuf),
    /// Remove a single local copy.
    Discard(FolderCopy),
    /// Local proposal reasons.
    Candidates,
    /// Show both differences for one proposal.
    Candidate(BranchId),
    /// Local marks, with a separate view of external overwrites.
    Marks(bool),
    /// Show the text at the recorded frontier.
    Mark(FolderMarkId),
    /// Forget a local note.
    Clear(FolderMarkId),
}

fn copy(s: &str) -> Result<FolderCopy, &'static str> {
    let (owner, key) = s.split_once(':').ok_or("expected DOC:HASH or old:HEX")?;
    let (doc, key) = if owner == "old" {
        // The key is the hash and one native name in hex.
        if !(66..=2 * (32 + 1024)).contains(&key.len())
            || !key.len().is_multiple_of(2)
            || !key.is_ascii()
        {
            return Err("expected the key shown by folder kept");
        }
        let mut bytes = Vec::with_capacity(key.len() / 2);
        for pair in key.as_bytes().chunks_exact(2) {
            bytes.push(hex::<1>(std::str::from_utf8(pair).unwrap()).ok_or("invalid hex")?[0]);
        }
        (None, bytes)
    } else {
        let doc = NodeId(hex(owner).ok_or("expected a document ID")?);
        (
            Some(doc),
            hex::<32>(key).ok_or("expected a content hash")?.to_vec(),
        )
    };
    Ok(FolderCopy {
        doc,
        key: Bytes(key),
    })
}

fn mark(s: &str) -> Result<FolderMarkId, &'static str> {
    let (doc, tail) = s.split_once(':').ok_or("expected DOC:NUMBER:HASH")?;
    let (number, stamp) = tail
        .split_once(':')
        .ok_or("expected the key shown by folder marks")?;
    Ok(FolderMarkId {
        doc: NodeId(hex(doc).ok_or("expected a document ID")?),
        number: number.parse().map_err(|_| "invalid mark number")?,
        stamp: hex(stamp).ok_or("expected the mark hash")?,
    })
}

pub(super) fn extend(folder: Clap) -> Clap {
    let choose = |name| {
        at_host(name)
            .arg(
                Arg::new("document")
                    .value_name("DOC")
                    .value_parser(|s: &str| {
                        hex::<32>(s).map(NodeId).ok_or("expected a document ID")
                    }),
            )
            .arg(flag("yes").help("Continue with the listed requests still open"))
    };
    let stored = |name| {
        at_host(name).arg(
            Arg::new("copy")
                .value_name("DOC:HASH|old:HEX")
                .required(true)
                .value_parser(copy),
        )
    };
    let note = |name| {
        at_host(name).arg(
            Arg::new("mark")
                .value_name("DOC:NUMBER:HASH")
                .required(true)
                .value_parser(mark),
        )
    };
    let directory = || {
        Arg::new("directory")
            .value_name("DIR")
            .required(true)
            .value_parser(value_parser!(PathBuf))
    };
    folder
        .subcommand(
            at_host("attach")
                .about("Preview and bind a Markdown folder")
                .arg(directory())
                .arg(flag("yes").help("Confirm the first scan without prompting")),
        )
        .subcommand(at_host("detach").about("Stop scans and leave files and records in place"))
        .subcommand(
            at_host("scan")
                .about("Scan and wait for the observed saves")
                .arg(flag("full").help("Read files even when their times and size match")),
        )
        .subcommand(
            at_host("move")
                .about("Find this folder after moving it")
                .arg(directory()),
        )
        .subcommand(choose("resume").about("Take the contents of the files"))
        .subcommand(
            choose("restore").about("Write the notebook and preserve other contents for review"),
        )
        .subcommand(
            at_host("kept")
                .about("List preserved versions and unclaimed files")
                .subcommand(
                    stored("export")
                        .about("Export exact bytes to a new file")
                        .arg(
                            Arg::new("output")
                                .value_name("FILE")
                                .required(true)
                                .value_parser(value_parser!(PathBuf)),
                        ),
                )
                .subcommand(stored("discard").about("Discard the named copy")),
        )
        .subcommand(
            at_host("candidates")
                .about("List proposed saves")
                .subcommand(
                    at_host("show")
                        .about("Compare a proposed text to its base and MAIN")
                        .arg(
                            Arg::new("proposal")
                                .required(true)
                                .value_name("BRANCH")
                                .value_parser(|s: &str| {
                                    hex::<16>(s).map(BranchId).ok_or("expected a branch ID")
                                }),
                        ),
                ),
        )
        .subcommand(
            at_host("marks")
                .about("List local notes")
                .arg(flag("saved-over").help("Show the last 100 external overwrites per document"))
                .subcommand(note("show").about("Show the passage"))
                .subcommand(note("clear").about("Remove the note")),
        )
}

pub(super) fn parse(name: &str, args: &ArgMatches) -> Action {
    let child = args.subcommand();
    let item = child.map_or(args, |(_, a)| a);
    let doc = || item.get_one("document").copied();
    match (name, child.map(|(s, _)| s)) {
        ("detach", _) => Action::Detach,
        ("scan", _) => Action::Scan(item.get_flag("full")),
        ("move", _) => Action::Move(required(item, "directory")),
        ("resume", _) => Action::Resume(doc(), item.get_flag("yes")),
        ("restore", _) => Action::Restore(doc(), item.get_flag("yes")),
        ("kept", Some("export")) => Action::Export(
            item.get_one::<FolderCopy>("copy").unwrap().clone(),
            required(item, "output"),
        ),
        ("kept", Some("discard")) => {
            Action::Discard(item.get_one::<FolderCopy>("copy").unwrap().clone())
        }
        ("kept", None) => Action::Kept,
        ("candidates", None) => Action::Candidates,
        ("candidates", Some("show")) => Action::Candidate(*item.get_one("proposal").unwrap()),
        ("marks", None) => Action::Marks(item.get_flag("saved-over")),
        ("marks", Some("clear")) => {
            Action::Clear(item.get_one::<FolderMarkId>("mark").unwrap().clone())
        }
        ("marks", Some("show")) => {
            Action::Mark(item.get_one::<FolderMarkId>("mark").unwrap().clone())
        }
        _ => unreachable!("folder method validated by clap"),
    }
}
