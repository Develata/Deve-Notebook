//! The commands that write, and those of the journal.

use super::{
    at_host, branch, digits16, digits32, encoded_or_literal, flag, group, spelled, version,
    with_branch, with_node,
};
use crate::{
    cli::error::Failure,
    journal::EntryId,
    session::{Branch, Node, Version},
};
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command as Clap, value_parser};
use deve_model::{ActorId, BranchId, IntentId, NodeId, NodeKind, OpId, wire::TreeRoot};
use std::{collections::BTreeSet, path::PathBuf};

/// A command that writes.
#[derive(Debug, Eq, PartialEq)]
pub struct Write {
    /// What it changes.
    pub change: Change,
    /// The answer to the re-run guard's question (S2 §1.8).
    pub new_action: bool,
}

/// What a command changes, as its user named it.
#[derive(Debug, Eq, PartialEq)]
pub enum Change {
    /// A new node.
    Create {
        /// The branch.
        branch: Branch,
        /// What it is.
        kind: NodeKind,
        /// Where it goes, and its name.
        place: New,
    },
    /// The text of a document.
    Edit {
        /// The branch.
        branch: Branch,
        /// The document.
        node: Node,
        /// The version that the input is based on.
        base: Version,
        /// What the text becomes, or how it changes.
        input: Input,
        /// `--merge`.
        merge: bool,
    },
    /// The place or the name of a node.
    Tree {
        /// The branch.
        branch: Branch,
        /// The node.
        node: Node,
        /// `--base`, else the version at which the node was found.
        base: Option<Version>,
        /// What becomes of it.
        act: Act,
    },
    /// A name for a version.
    Anchor {
        /// The branch.
        branch: Branch,
        /// The name.
        name: String,
        /// Its message.
        message: String,
        /// The version, else the repository's newest.
        base: Option<Version>,
    },
    /// The end of an action's effect.
    Undo {
        /// The branch.
        branch: Branch,
        /// The action.
        intent: IntentId,
        /// Its author, else the session's.
        author: Option<ActorId>,
        /// `--base`, else the repository's newest version.
        base: Option<Version>,
    },
    /// The end of the effect of some undos.
    Redo {
        /// The branch.
        branch: Branch,
        /// The undos.
        ops: BTreeSet<OpId>,
        /// `--base`, else the repository's newest version.
        base: Option<Version>,
    },
    /// A name of a branch on this host.
    Point {
        /// The name.
        name: String,
        /// The branch it has now. `None`: it must be free.
        expected: Option<BranchId>,
        /// The branch it gets. `None`: a new one.
        to: Option<BranchId>,
    },
    /// The end of such a name.
    Unpoint {
        /// The name.
        name: String,
        /// The branch it has now.
        expected: BranchId,
    },
}

/// The place of a new node.
#[derive(Debug, Eq, PartialEq)]
pub enum New {
    /// By its whole path, which has at least one name.
    Path(Vec<String>),
    /// By the directory's ID, and the name in it.
    In(NodeId, String),
}

/// What becomes of a node.
#[derive(Debug, Eq, PartialEq)]
pub enum Act {
    /// It gets this name.
    Rename(String),
    /// It goes to this directory.
    Move(Node),
    /// It goes to the trash.
    Delete,
    /// It comes back from the trash, to this directory.
    Restore(Node),
}

/// The file of a text input. `-` is standard input.
#[derive(Debug, Eq, PartialEq)]
pub enum Input {
    /// The whole new text.
    Whole(PathBuf),
    /// A JSON array of splices.
    Splices(PathBuf),
}

/// A command on the journal (S2 §1.8, "The commands").
#[derive(Debug, Eq, PartialEq)]
pub enum Request {
    /// The entries.
    List {
        /// Those of every store.
        all: bool,
        /// With what the host says about each.
        status: bool,
    },
    /// Send one, or all of this store. `None` is `--all`.
    Resend(Option<EntryId>),
    /// Give one up.
    Abandon(EntryId),
}

/// The write that a line asks for, if its command is one.
pub(super) fn write(group: &str, name: &str, args: &ArgMatches) -> Result<Option<Write>, Failure> {
    let text = |name| args.get_one::<String>(name).expect("required").clone();
    let id = |name| args.get_one::<[u8; 16]>(name).copied();
    let base = || args.get_one::<Version>("base").cloned();
    let node = || super::node(args).map(|node| node.expect("required"));
    let change = match (group, name) {
        ("doc" | "dir", "create") => Change::Create {
            branch: branch(args),
            kind: match group {
                "doc" => NodeKind::Doc,
                _ => NodeKind::Dir,
            },
            place: place(args)?,
        },
        ("doc", "edit") => Change::Edit {
            branch: branch(args),
            node: node()?,
            base: base().expect("required"),
            input: match args.get_one::<PathBuf>("file") {
                Some(file) => Input::Whole(file.clone()),
                None => Input::Splices(super::required(args, "splices")),
            },
            merge: args.get_flag("merge"),
        },
        ("tree", "rename" | "move" | "delete" | "restore") => Change::Tree {
            branch: branch(args),
            node: node()?,
            base: base(),
            act: match name {
                "rename" => Act::Rename(text("name")),
                "move" => Act::Move(destination(args)?),
                "restore" => Act::Restore(destination(args)?),
                _ => Act::Delete,
            },
        },
        ("anchor", "create") => Change::Anchor {
            branch: branch(args),
            name: text("name"),
            message: args.get_one("message").cloned().unwrap_or_default(),
            base: base(),
        },
        ("undo", _) => Change::Undo {
            branch: branch(args),
            intent: id("undone").map(IntentId).expect("required"),
            author: args.get_one("author").copied().map(ActorId),
            base: base(),
        },
        ("redo", _) => Change::Redo {
            branch: branch(args),
            ops: args
                .get_many("ops")
                .expect("required")
                .copied()
                .map(OpId)
                .collect(),
            base: base(),
        },
        ("branch", "put") => Change::Point {
            name: text("name"),
            expected: id("expected").map(BranchId),
            to: id("to").map(BranchId),
        },
        ("branch", "remove") => Change::Unpoint {
            name: text("name"),
            expected: id("expected").map(BranchId).expect("required"),
        },
        _ => return Ok(None),
    };
    Ok(Some(Write {
        change,
        new_action: args.get_flag("new-action"),
    }))
}

fn place(args: &ArgMatches) -> Result<New, Failure> {
    if let Some(parent) = args.get_one::<[u8; 32]>("parent-id") {
        let name = args.get_one::<String>("name").expect("required").clone();
        return Ok(New::In(NodeId(*parent), name));
    }
    let names = encoded_or_literal(args, "path", "path-encoded")?.expect("required");
    match names.is_empty() {
        true => Err(Failure::usage("/ is there already: name a new node in it")),
        false => Ok(New::Path(names)),
    }
}

fn destination(args: &ArgMatches) -> Result<Node, Failure> {
    Ok(
        match encoded_or_literal(args, "to-path", "to-path-encoded")? {
            Some(names) => Node::Path(TreeRoot::Root, names),
            None => Node::Id(NodeId(*args.get_one("to-id").expect("required"))),
        },
    )
}

/// The journal's command that a line asks for.
pub(super) fn request(name: &str, args: &ArgMatches) -> Request {
    let id = || args.get_one::<EntryId>("entry").copied();
    match name {
        "list" => Request::List {
            all: args.get_flag("all"),
            status: args.get_flag("status"),
        },
        "resend" => Request::Resend(id()),
        _ => Request::Abandon(id().expect("required")),
    }
}

/// A command that makes a request of its own, and so meets the re-run guard.
pub(super) fn writes(name: &'static str) -> Clap {
    at_host(name).arg(
        flag("new-action")
            .help("Run it although an earlier request of the same action is not settled"),
    )
}

fn base() -> Arg {
    Arg::new("base")
        .long("base")
        .value_name("VERSION")
        .value_parser(version)
        .help("tip, heads:ID,ID,…, anchor:ID or ref:HEX")
}

fn name() -> Arg {
    Arg::new("name").long("name").value_name("NAME")
}

fn positional(name: &'static str, about: &'static str) -> Arg {
    Arg::new(name)
        .value_name(about)
        .required(true)
        .allow_hyphen_values(false)
}

fn creates(about: &'static str) -> Clap {
    with_branch(writes("create").about(about))
        .arg(spelled("path").help("The new node by its names: /notes/a b"))
        .arg(spelled("path-encoded").help("The same with %HH for a byte: /notes/a%20b"))
        .arg(
            digits32("parent-id")
                .requires("name")
                .help("The directory by its ID, with --name"),
        )
        .arg(
            name()
                .conflicts_with_all(["path", "path-encoded"])
                .help("The name in the directory of --parent-id"),
        )
        .group(
            ArgGroup::new("new")
                .args(["path", "path-encoded", "parent-id"])
                .required(true),
        )
}

fn on_node(name: &'static str, about: &'static str) -> Clap {
    with_node(with_branch(writes(name).about(about)))
        .mut_group("node", |group| group.required(true))
        .arg(base())
}

fn with_destination(command: Clap) -> Clap {
    command
        .arg(spelled("to-path").help("A directory by its names"))
        .arg(spelled("to-path-encoded").help("The same with %HH for a byte"))
        .arg(digits32("to-id").help("A directory by its ID"))
        .group(
            ArgGroup::new("destination")
                .args(["to-path", "to-path-encoded", "to-id"])
                .required(true),
        )
}

fn file(name: &'static str, about: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("FILE")
        .value_parser(value_parser!(PathBuf))
        .help(about)
}

/// `doc` and `dir`.
pub(super) fn nodes() -> [Clap; 2] {
    [
        group("doc", "Documents")
            .subcommand(creates("Make an empty document"))
            .subcommand(
                on_node("edit", "Change a document's text")
                    .after_help(
                        "One edit takes at most 10,000 operations, and a replacement takes at \
                         least two. Send a larger change in parts.",
                    )
                    .mut_arg("base", |base| base.required(true))
                    .arg(file("file", "The whole new text, - for standard input"))
                    .arg(file(
                        "splices",
                        "A JSON array of {\"pos\",\"len\",\"text\"} against the base, - for standard input",
                    ))
                    .group(
                        ArgGroup::new("input")
                            .args(["file", "splices"])
                            .required(true),
                    )
                    .arg(flag("merge").help(
                        "Also where others changed the same text since the base, after a question",
                    )),
            ),
        group("dir", "Directories").subcommand(creates("Make a directory")),
    ]
}

/// What `tree` has beside its reads.
pub(super) fn tree() -> [Clap; 4] {
    [
        on_node("rename", "Give a node another name").arg(name().required(true)),
        with_destination(on_node("move", "Move a node to another directory")),
        on_node("delete", "Move a node to the trash"),
        with_destination(on_node("restore", "Bring a node back from the trash")),
    ]
}

/// `anchor create`.
pub(super) fn anchor() -> Clap {
    with_branch(writes("create").about("Give a version a name"))
        .arg(positional("name", "NAME"))
        .arg(
            Arg::new("message")
                .long("message")
                .value_name("TEXT")
                .help("What to know about it"),
        )
        .arg(base())
}

/// `branch put` and `branch remove`.
pub(super) fn branches() -> [Clap; 2] {
    [
        writes("put")
            .about("Name a branch")
            .arg(positional("name", "NAME"))
            .arg(flag("new").help("A new branch"))
            .arg(digits16("to").help("A branch by its ID"))
            .group(ArgGroup::new("which").args(["new", "to"]).required(true))
            .arg(digits16("expected").help("The branch that has the name now, if one has")),
        writes("remove")
            .about("Remove a name")
            .arg(positional("name", "NAME"))
            .arg(
                digits16("expected")
                    .required(true)
                    .help("The branch that has the name now"),
            ),
    ]
}

/// `undo` and `redo`.
pub(super) fn controls() -> [Clap; 2] {
    let intent = |text: &str| super::hex::<16>(text).ok_or("expected 32 hexadecimal digits");
    let op = |text: &str| super::hex::<32>(text).ok_or("expected 64 hexadecimal digits");
    [
        with_branch(writes("undo").about("Undo what an action did"))
            .arg(positional("undone", "INTENT").value_parser(intent))
            .arg(digits32("author").help("The action's author, this device's by default"))
            .arg(base()),
        with_branch(writes("redo").about("Undo undos"))
            .arg(
                positional("ops", "OP")
                    .value_parser(op)
                    .num_args(1..)
                    .action(ArgAction::Append),
            )
            .arg(base()),
    ]
}

/// `request`.
pub(super) fn requests() -> Clap {
    let entry =
        |text: &str| EntryId::parse(text).ok_or("expected an ID as `deve request list` prints it");
    let entry = move || Arg::new("entry").value_name("ID").value_parser(entry);
    group("request", "Requests that are not settled")
        .subcommand(
            at_host("list")
                .about("Every one of this store")
                .arg(flag("all").help("Those of other stores too"))
                .arg(flag("status").help("With what the host says about each")),
        )
        .subcommand(
            at_host("resend")
                .about("Settle one, or all of this store. They stay for their own command")
                .arg(entry())
                .arg(flag("all").help("All of this store"))
                .group(ArgGroup::new("which").args(["entry", "all"]).required(true)),
        )
        .subcommand(
            at_host("abandon")
                .about("Give one up, when nobody will run its command again")
                .arg(entry().required(true)),
        )
}
