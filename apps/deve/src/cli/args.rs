//! The command line to one typed command (P7, "The commands"). It reads no file, and asks
//! nobody.

mod folder;
#[cfg(feature = "owner")]
mod govern;
#[cfg(feature = "owner")]
mod owner;
mod write;
pub use folder::Action as FolderAction;

#[cfg(feature = "owner")]
pub use govern::{CAPS, Granted, Sign};
#[cfg(feature = "owner")]
pub use owner::{Backup, Key, Owner};
pub use write::{Act, Change, Input, New, Request, Write};

use super::{
    error::Failure,
    path::{self, PathError},
};
use crate::{
    device::agent,
    host, launch,
    session::{Branch, Node, Version},
};
use clap::{Arg, ArgAction, ArgGroup, ArgMatches, Command as Clap, value_parser};
use clap_complete::Shell;
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, OpId, RepoId, SignerKey, wire::TreeRoot,
};
use std::{ffi::OsString, path::PathBuf, time::Duration};

/// One command with its arguments.
pub enum Command {
    /// Generate a static script from this build's command tree.
    Completions(Shell, Box<Clap>),
    /// Serve one MCP client over stdio.
    Mcp(Box<Common>, agent::Name, BranchId),
    /// Create a named key on this device, without a store.
    AgentCreate {
        name: agent::Name,
        state_dir: Option<PathBuf>,
        device_dir: Option<PathBuf>,
    },
    /// Serve all stores of this device.
    Host(Box<host::Config>, Option<OsString>),
    /// Check a stopped store on a private copy.
    Check {
        /// The store.
        store: PathBuf,
        /// Its repository.
        repo: RepoId,
    },
    /// Write signed history as JSON Lines.
    Export { store: PathBuf, repo: RepoId },
    /// Publish a verified copy of the ledger.
    Backup {
        store: PathBuf,
        repo: RepoId,
        to: PathBuf,
    },
    /// Rebuild a store's derived tables.
    Recover {
        /// The store.
        store: PathBuf,
        /// Its repository.
        repo: RepoId,
    },
    /// Try a local folder, then bind it after confirmation.
    Attach(Box<Common>, PathBuf, bool),
    /// Ask the store's host.
    AtHost(Box<Common>, Ask),
    /// Have the store's host write.
    Write(Box<Common>, Box<Write>),
    /// Work on the journal.
    Request(Box<Common>, Request),
    /// Use the root key.
    #[cfg(feature = "owner")]
    Owner(Box<Common>, Owner),
}

/// What a command asks its host.
#[derive(Debug, Eq, PartialEq)]
pub enum Ask {
    /// The state of the repository.
    RepoStatus,
    /// The local Markdown binding.
    FolderStatus,
    /// Local inspection, review or repair.
    Folder(FolderAction),
    /// Retire a detached binding and its scoped records.
    FolderForget([u8; 16], bool),
    /// The nodes in a directory.
    TreeList(Cut, Node),
    /// The node of a path.
    TreeResolve(Cut, TreeRoot, Vec<String>),
    /// A version, to read.
    View(Cut, Scope),
    /// A version, to keep: in this file, or on standard output.
    Checkout(Cut, Scope, Option<PathBuf>),
    /// The operations on a document.
    History {
        /// Up to where.
        cut: Cut,
        /// The document.
        node: Node,
        /// Only this author's.
        author: Option<ActorId>,
        /// Only this action's.
        intent: Option<IntentId>,
    },
    /// The named versions, or those of one name.
    AnchorList(Cut, Option<String>),
    /// The branches that have a name on this host.
    BranchList,
    /// The branch of a name.
    BranchResolve(String),
    /// Who may write, or what one device may.
    IdentityGrants(Version, Option<SignerKey>),
}

/// A branch at a version.
#[derive(Debug, Eq, PartialEq)]
pub struct Cut {
    /// `--branch` or `--branch-id`, else `main`.
    pub branch: Branch,
    /// `--at`, else the newest.
    pub at: Version,
}

/// How much of a version is read.
#[derive(Debug, Eq, PartialEq)]
pub enum Scope {
    /// One document.
    Node(Node),
    /// The tree.
    Tree,
    /// The tree and every document.
    Repository,
}

/// What every command that contacts a host takes.
#[derive(Debug)]
pub struct Common {
    /// The store: `--store`, else `DEVE_STORE`.
    pub store: PathBuf,
    /// `--repo`. The configuration's pin needs none.
    pub repo: Option<RepoId>,
    /// `--state-dir`, else the account's.
    pub state_dir: Option<PathBuf>,
    /// `--device-dir`, else the state root's.
    pub device_dir: Option<PathBuf>,
    /// `--runtime-dir`, else the account's.
    pub runtime_dir: Option<PathBuf>,
    /// `--deadline-ms`: a bound on the whole command.
    pub deadline: Option<Duration>,
}

/// A command line that names a command.
pub struct Invocation {
    /// The command.
    pub command: Command,
    /// Its words, such as `repo status`.
    pub words: String,
    /// `--json`.
    pub json: bool,
}

/// A command line that ends here.
pub enum Stop {
    /// Help was asked for.
    Help(String),
    /// It cannot be understood.
    Wrong {
        /// The words of the command, as far as they name one.
        words: String,
        /// Whether `--json` was among the arguments.
        json: bool,
        /// What is wrong.
        failure: Failure,
    },
}

/// Understand a command line. `store` is the value of `DEVE_STORE`.
pub fn parse(args: &[OsString], store: Option<OsString>) -> Result<Invocation, Stop> {
    let mut tree = tree();
    // Known before the rest is understood, since the answer to a wrong line depends on it.
    let words = words(&tree, args);
    let json = args
        .iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--json");
    let wrong = |failure| Stop::Wrong {
        words: words.clone(),
        json,
        failure,
    };
    let program = [OsString::from("deve")];
    let matches = match tree.try_get_matches_from_mut(program.iter().chain(args)) {
        Ok(matches) => matches,
        Err(error) if !error.use_stderr() => return Err(Stop::Help(error.to_string())),
        Err(error) => return Err(wrong(Failure::usage(error.to_string().trim_end()))),
    };
    let command = command(&matches, store, tree).map_err(wrong)?;
    Ok(Invocation {
        command,
        words,
        json,
    })
}

fn words(tree: &Clap, args: &[OsString]) -> String {
    let mut words = Vec::new();
    let mut here = tree;
    for next in args.iter().map_while(|arg| arg.to_str()) {
        let Some(found) = here.find_subcommand(next) else {
            break;
        };
        words.push(next);
        here = found;
    }
    words.join(" ")
}

fn command(
    matches: &ArgMatches,
    store: Option<OsString>,
    mut tree: Clap,
) -> Result<Command, Failure> {
    Ok(match matches.subcommand().expect("required") {
        ("completions", args) => {
            // Complete the same declarations that accepted the command,
            // including paths the parser did not visit.
            tree.build();
            Command::Completions(
                *args.get_one::<Shell>("shell").expect("required"),
                Box::new(tree),
            )
        }
        ("mcp", args) => Command::Mcp(
            Box::new(common(args, store)?),
            args.get_one::<agent::Name>("agent")
                .expect("required")
                .clone(),
            args.get_one("branch-id")
                .copied()
                .map(BranchId)
                .unwrap_or(BranchId::MAIN),
        ),
        ("agent", args) => {
            let args = args.subcommand_matches("create").expect("required");
            Command::AgentCreate {
                name: args
                    .get_one::<agent::Name>("name")
                    .expect("required")
                    .clone(),
                state_dir: optional(args, "state-dir"),
                device_dir: optional(args, "device-dir"),
            }
        }
        ("host", args) => {
            let mut config = host::Config::device(required(args, "device-dir"));
            if let Some(store) = optional(args, "store") {
                config.initial = Some(host::Repository {
                    store,
                    repo: repo(args),
                    descriptor: args.get_one("descriptor").copied(),
                });
            }
            config.runtime_dir = optional(args, "runtime-dir");
            config.spawned = args.get_flag("spawned");
            Command::Host(
                Box::new(config),
                args.get_one::<OsString>("memory").cloned(),
            )
        }
        ("check", args) => Command::Check {
            store: required(args, "store"),
            repo: repo(args),
        },
        ("export", args) => Command::Export {
            store: required(args, "store"),
            repo: repo(args),
        },
        ("backup", args) => Command::Backup {
            store: required(args, "store"),
            repo: repo(args),
            to: required(args, "to"),
        },
        ("recover", args) => Command::Recover {
            store: required(args, "store"),
            repo: repo(args),
        },
        (group, args) => {
            let (name, args) = args.subcommand().unwrap_or(("", args));
            // What stands in the line comes first: an `InvalidPath` needs no store.
            if (group, name) == ("folder", "attach") {
                return Ok(Command::Attach(
                    Box::new(common(args, store)?),
                    required(args, "directory"),
                    args.get_flag("yes"),
                ));
            }
            if group == "request" {
                let request = write::request(name, args);
                return Ok(Command::Request(Box::new(common(args, store)?), request));
            }
            #[cfg(feature = "owner")]
            if let Some(owner) = owner::owner(group, name, args)? {
                return Ok(Command::Owner(Box::new(common(args, store)?), owner));
            }
            if let Some(write) = write::write(group, name, args)? {
                return Ok(Command::Write(
                    Box::new(common(args, store)?),
                    Box::new(write),
                ));
            }
            let ask = ask(group, name, args)?;
            let common_args = if group == "folder" {
                args.subcommand().map_or(args, |(_, child)| child)
            } else {
                args
            };
            Command::AtHost(Box::new(common(common_args, store)?), ask)
        }
    })
}

fn ask(group: &str, name: &str, args: &ArgMatches) -> Result<Ask, Failure> {
    Ok(match (group, name) {
        ("repo", "status") => Ask::RepoStatus,
        ("folder", "status") => Ask::FolderStatus,
        ("folder", "forget") => Ask::FolderForget(
            *args.get_one("folder-id").expect("required"),
            args.get_flag("yes"),
        ),
        ("folder", _) => Ask::Folder(folder::parse(name, args)),
        ("tree", "list") => {
            let top = Node::Path(start(args), Vec::new());
            Ask::TreeList(cut(args), node(args)?.unwrap_or(top))
        }
        ("tree", "resolve") => match node(args)?.expect("required") {
            Node::Path(root, names) => Ask::TreeResolve(cut(args), root, names),
            Node::Id(_) => unreachable!("it has no --id"),
        },
        ("view", _) => Ask::View(cut(args), scope(args)?),
        ("checkout", _) => Ask::Checkout(cut(args), scope(args)?, optional(args, "output")),
        ("history", _) => Ask::History {
            cut: cut(args),
            node: node(args)?.expect("required"),
            author: args.get_one("author").copied().map(ActorId),
            intent: args.get_one("intent").copied().map(IntentId),
        },
        ("anchor", "list") => Ask::AnchorList(cut(args), args.get_one("name").cloned()),
        ("branch", "list") => Ask::BranchList,
        ("branch", "resolve") => {
            Ask::BranchResolve(args.get_one::<String>("name").expect("required").clone())
        }
        ("identity", "grants") => {
            Ask::IdentityGrants(at(args), args.get_one("grantee").copied().map(SignerKey))
        }
        _ => unreachable!("a command of the tree"),
    })
}

fn at(args: &ArgMatches) -> Version {
    args.get_one("at").cloned().unwrap_or(Version::Tip)
}

fn branch(args: &ArgMatches) -> Branch {
    let id = args.get_one("branch-id").copied().map(BranchId);
    match args.get_one::<String>("branch") {
        Some(name) => Branch::Alias(name.clone()),
        // Its alias is fixed, so nothing has to be looked up.
        None => Branch::Id(id.unwrap_or(BranchId::MAIN)),
    }
}

fn cut(args: &ArgMatches) -> Cut {
    Cut {
        branch: branch(args),
        at: at(args),
    }
}

fn start(args: &ArgMatches) -> TreeRoot {
    match args.get_flag("trash") {
        true => TreeRoot::Trash,
        false => TreeRoot::Root,
    }
}

/// The names of a path in one of its two spellings, if the line has one.
fn encoded_or_literal(
    args: &ArgMatches,
    literal: &str,
    encoded: &str,
) -> Result<Option<Vec<String>>, PathError> {
    let given = |name| args.try_get_one::<OsString>(name).ok().flatten();
    Ok(match (given(literal), given(encoded)) {
        (Some(text), _) => Some(path::literal(path::text(text)?)?),
        (_, Some(text)) => Some(path::encoded(path::text(text)?)?),
        _ => None,
    })
}

/// The node that the line names, if it names one.
fn node(args: &ArgMatches) -> Result<Option<Node>, PathError> {
    if let Some(names) = encoded_or_literal(args, "path", "path-encoded")? {
        return Ok(Some(Node::Path(start(args), names)));
    }
    let id = args.try_get_one::<[u8; 32]>("id").ok().flatten();
    Ok(id.copied().map(NodeId).map(Node::Id))
}

fn scope(args: &ArgMatches) -> Result<Scope, PathError> {
    if args.get_flag("tree") {
        return Ok(Scope::Tree);
    }
    if args.get_flag("repository") {
        return Ok(Scope::Repository);
    }
    Ok(Scope::Node(node(args)?.expect("required")))
}

/// `tip`, `heads:ID,ID,…`, `anchor:ID` or `ref:HEX32`.
pub(super) fn version(text: &str) -> Result<Version, &'static str> {
    const FORMS: &str = "expected tip, heads:ID,ID,…, anchor:ID or ref:HEX, with 64 hexadecimal digits for each ID and 32 for a ref";
    if text == "tip" {
        return Ok(Version::Tip);
    }
    let (kind, rest) = text.split_once(':').ok_or(FORMS)?;
    match kind {
        "heads" if rest.is_empty() => Some(Version::Heads(Frontier::root())),
        "heads" => {
            let heads: Option<Frontier> = rest.split(',').map(|id| hex(id).map(OpId)).collect();
            heads.map(Version::Heads)
        }
        "anchor" => hex(rest).map(OpId).map(Version::Anchor),
        "ref" => hex(rest).map(Version::Ref),
        _ => None,
    }
    .ok_or(FORMS)
}

fn optional(args: &ArgMatches, name: &str) -> Option<PathBuf> {
    args.get_one::<PathBuf>(name).cloned()
}

fn required(args: &ArgMatches, name: &str) -> PathBuf {
    optional(args, name).expect("required")
}

fn repo(args: &ArgMatches) -> RepoId {
    *args.get_one("repo").expect("required")
}

fn common(args: &ArgMatches, store: Option<OsString>) -> Result<Common, Failure> {
    let store = optional(args, "store")
        .or(store.map(PathBuf::from))
        .filter(|store| !store.as_os_str().is_empty())
        .ok_or_else(|| Failure::usage("no store: give --store DIR, or set DEVE_STORE"))?;
    Ok(Common {
        store,
        // `init` has none: it makes one, or is told which with `--adopt`.
        repo: args.try_get_one("repo").ok().flatten().copied(),
        state_dir: optional(args, "state-dir"),
        device_dir: optional(args, "device-dir"),
        runtime_dir: optional(args, "runtime-dir"),
        deadline: args
            .get_one("deadline-ms")
            .copied()
            .map(Duration::from_millis),
    })
}

fn directory(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("DIR")
        .value_parser(value_parser!(PathBuf))
}

fn pin() -> Arg {
    let read = |text: &str| {
        hex(text)
            .map(RepoId)
            .ok_or("expected 64 hexadecimal digits")
    };
    Arg::new("repo")
        .long("repo")
        .value_name("HEX")
        .value_parser(read)
}

/// An ID or a key.
fn digits32(name: &'static str) -> Arg {
    let read = |text: &str| hex::<32>(text).ok_or("expected 64 hexadecimal digits");
    Arg::new(name)
        .long(name)
        .value_name("HEX64")
        .value_parser(read)
}

fn digits16(name: &'static str) -> Arg {
    let read = |text: &str| hex::<16>(text).ok_or("expected 32 hexadecimal digits");
    Arg::new(name)
        .long(name)
        .value_name("HEX32")
        .value_parser(read)
}

fn flag(name: &'static str) -> Arg {
    Arg::new(name).long(name).action(ArgAction::SetTrue)
}

fn version_at() -> Arg {
    Arg::new("at")
        .long("at")
        .value_name("VERSION")
        .value_parser(version)
        .help("tip, heads:ID,ID,…, anchor:ID or ref:HEX. The newest by default")
}

/// `--branch` and `--branch-id`.
fn with_branch(command: Clap) -> Clap {
    command
        .arg(
            Arg::new("branch")
                .long("branch")
                .value_name("NAME")
                .help("A branch by its name on this host, main by default"),
        )
        .arg(
            digits16("branch-id")
                .conflicts_with("branch")
                .help("A branch by its ID"),
        )
}

/// The same and `--at`.
fn with_cut(command: Clap) -> Clap {
    with_branch(command).arg(version_at())
}

/// A path, whose own rules judge it.
fn spelled(name: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("PATH")
        .value_parser(value_parser!(OsString))
}

/// Two spellings of a path, and `--trash`.
fn with_path(command: Clap) -> Clap {
    command
        .arg(spelled("path").help("A node by its names, each as it is: /notes/a b"))
        .arg(spelled("path-encoded").help("The same with %HH for a byte: /notes/a%20b"))
        .arg(flag("trash").help("Start the path at the trash"))
        .group(ArgGroup::new("node").args(["path", "path-encoded"]))
}

/// A path or an ID.
fn with_node(command: Clap) -> Clap {
    with_path(command)
        .arg(
            digits32("id")
                .conflicts_with("trash")
                .help("A node by its ID, which is never looked up as a name"),
        )
        .mut_group("node", |group| group.arg("id"))
}

/// A document, the tree or everything.
fn with_scope(command: Clap) -> Clap {
    with_node(command)
        .arg(
            flag("tree")
                .conflicts_with("trash")
                .help("Every node of the tree in place of a document"),
        )
        .arg(
            flag("repository")
                .conflicts_with("trash")
                .help("The tree and every document"),
        )
        .mut_group("node", |group| {
            group.args(["tree", "repository"]).required(true)
        })
}

/// Exactly the digits of `N` bytes.
pub(super) fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != 2 * N {
        return None;
    }
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
        let digit = |digit: u8| (digit as char).to_digit(16);
        *byte = (digit(pair[0])? << 4 | digit(pair[1])?) as u8;
    }
    Some(bytes)
}

/// A command that contacts the store's host.
fn at_host(name: &'static str) -> Clap {
    placed(name).arg(pin().help("The repository, for a store without a configuration here"))
}

/// A command of a store, which knows its repository by other means.
fn placed(name: &'static str) -> Clap {
    Clap::new(name)
        .arg(directory("store").help("The store [env: DEVE_STORE]"))
        .arg(directory("state-dir").help("The state root, ~/.deve by default"))
        .arg(
            directory("device-dir")
                .help("The device key's directory, in the state root by default"),
        )
        .arg(directory("runtime-dir").help("The sockets' directory, ~/.deve/run by default"))
        .arg(
            Arg::new("deadline-ms")
                .long("deadline-ms")
                .value_name("N")
                .value_parser(value_parser!(u64))
                .help("Give up after this time"),
        )
        .arg(flag("json").help("One JSON object on each line"))
}

/// Commands under one word.
fn group(name: &'static str, about: &'static str) -> Clap {
    Clap::new(name)
        .about(about)
        .subcommand_required(true)
        .arg_required_else_help(true)
}

fn tree() -> Clap {
    let store = || directory("store").required(true);
    let deve = Clap::new("deve");
    #[cfg(feature = "owner")]
    let deve = deve.subcommands(owner::tree()).subcommands(govern::tree());
    deve.about("A self-hosted collaborative Markdown notebook")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .disable_help_subcommand(true)
        .subcommand(
            Clap::new("completions")
                .about("Print a shell completion script for this build")
                .arg(
                    Arg::new("shell")
                        .required(true)
                        .value_parser(value_parser!(Shell)),
                ),
        )
        .subcommand(
            at_host("mcp")
                .about("Serve notebook tools to one MCP client over stdio")
                .arg(
                    Arg::new("agent")
                        .long("agent")
                        .required(true)
                        .value_parser(agent::Name::parse),
                )
                .arg(digits16("branch-id")),
        )
        .subcommand(
            group("agent", "Agent keys on this device").subcommand(
                Clap::new("create")
                    .about("Create or reopen an agent key and print its public key")
                    .arg(
                        Arg::new("name")
                            .value_name("NAME")
                            .required(true)
                            .value_parser(agent::Name::parse),
                    )
                    .arg(directory("state-dir").help("The state root, ~/.deve by default"))
                    .arg(
                        directory("device-dir")
                            .conflicts_with("state-dir")
                            .help("Use this device directory directly"),
                    )
                    .arg(flag("json")),
            ),
        )
        .subcommand(
            Clap::new("host")
                .visible_alias("serve")
                .about("Serve this device, optionally opening a store at startup")
                .arg(directory("store").requires("repo"))
                .arg(pin().requires("store"))
                .arg(directory("device-dir").required(true))
                .arg(directory("runtime-dir"))
                .arg(
                    Arg::new("memory")
                        .long("memory")
                        .value_name("SIZE")
                        .value_parser(value_parser!(OsString))
                        .help("Memory allowance in bytes, MB, GB, MiB or GiB (minimum 128 MB)"),
                )
                .arg(flag("spawned").help("Report startup on stdout and exit when idle"))
                .arg(
                    Arg::new("descriptor")
                        .long("descriptor")
                        .requires("store")
                        .value_name("HEX")
                        .value_parser(launch::descriptor_from_hex)
                        .help(
                            "Create the store if none exists: the repository's public \
                             descriptor (root public key and nonce), 96 hex digits",
                        ),
                ),
        )
        .subcommand(folder::extend(
            group("folder", "The Markdown folder")
                .subcommand(at_host("status").about("Show the binding and its external editor"))
                .subcommand(
                    at_host("forget")
                        .about("Remove a detached folder's records without deleting files")
                        .arg(
                            Arg::new("folder-id")
                                .value_name("ID")
                                .required(true)
                                .value_parser(|s: &str| {
                                    hex::<16>(s).ok_or("expected 32 hexadecimal digits")
                                }),
                        )
                        .arg(flag("yes").help("Also retire old-file records and open publishes")),
                ),
        ))
        .subcommand(
            group("repo", "The repository").subcommand(
                at_host("status").about("Its state, and the versions it can be read in"),
            ),
        )
        .subcommand(
            group("tree", "Directories and documents")
                .subcommand(with_node(with_cut(
                    at_host("list").about("What is in a directory, / by default"),
                )))
                .subcommand(
                    with_path(with_cut(at_host("resolve").about("The node of a path")))
                        .mut_group("node", |group| group.required(true)),
                )
                .subcommands(write::tree()),
        )
        .subcommands(write::nodes())
        .subcommand(with_scope(with_cut(at_host("view").about(
            "A document, the tree or everything, with the version it is at",
        ))))
        .subcommand(
            with_scope(with_cut(at_host("checkout").about(
                "One version, to keep: a document's text, or a JSON object for each node",
            )))
            .arg(
                Arg::new("output")
                    .long("output")
                    .value_name("FILE")
                    .value_parser(value_parser!(PathBuf))
                    .help("A new file, in place of standard output"),
            ),
        )
        .subcommand(
            with_node(with_cut(
                at_host("history").about("The operations on a document"),
            ))
            .arg(digits32("author").help("Only this author's"))
            .arg(digits16("intent").help("Only those of this action"))
            .mut_group("node", |group| group.required(true)),
        )
        .subcommand(
            group("anchor", "Versions with a name")
                .subcommand(
                    with_cut(at_host("list").about("Every anchor, or those of one name")).arg(
                        Arg::new("name")
                            .long("name")
                            .value_name("NAME")
                            .help("Only those of this name"),
                    ),
                )
                .subcommand(write::anchor()),
        )
        .subcommands(write::controls())
        .subcommand(
            group("branch", "Names of branches on this host")
                .subcommand(at_host("list").about("Every name, with its branch"))
                .subcommand(
                    at_host("resolve")
                        .about("The branch of a name")
                        .arg(Arg::new("name").value_name("NAME").required(true)),
                )
                .subcommands(write::branches()),
        )
        .subcommand(write::requests())
        .subcommand(
            group("identity", "Who may write").subcommand(
                at_host("grants")
                    .about("Every grant and revocation")
                    .arg(digits32("grantee").help("Only those of this device"))
                    .arg(version_at()),
            ),
        )
        .subcommand(
            Clap::new("check")
                .about("Check a stopped store on a private copy. Allow space for one more ledger")
                .arg(store())
                .arg(pin().required(true)),
        )
        .subcommand(
            Clap::new("export")
                .about("Write a stopped store's signed history as JSON Lines to standard output")
                .arg(store())
                .arg(pin().required(true)),
        )
        .subcommand(
            Clap::new("backup")
                .about("Back up a stopped store's ledger to a new directory")
                .arg(store())
                .arg(pin().required(true))
                .arg(directory("to").required(true)),
        )
        .subcommand(
            Clap::new("recover")
                .about("Rebuild the derived tables of a store no host holds")
                .arg(store())
                .arg(pin().required(true)),
        )
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::output::Outcome;
    use super::*;

    fn parsed(line: &str, store: Option<&str>) -> Result<Invocation, Stop> {
        let args: Vec<_> = line.split_whitespace().map(OsString::from).collect();
        parse(&args, store.map(OsString::from))
    }

    /// The command of a line that uses the root key.
    #[cfg(feature = "owner")]
    pub fn owned(line: &str) -> Owner {
        match parsed(line, Some("/s")) {
            Ok(Invocation {
                command: Command::Owner(_, owner),
                ..
            }) => owner,
            Err(Stop::Wrong { failure, .. }) => panic!("{line}: {}", failure.text),
            _ => panic!("{line}"),
        }
    }

    pub fn wrong(line: &str) -> (String, bool, String) {
        match parsed(line, None) {
            Err(Stop::Wrong {
                words,
                json,
                failure,
            }) => {
                assert_eq!(
                    (&failure.code[..], failure.outcome),
                    ("Usage", Outcome::Usage)
                );
                (words, json, failure.text)
            }
            _ => panic!("{line} is understood"),
        }
    }

    #[test]
    fn the_tree_is_sound() {
        tree().debug_assert();
    }

    #[test]
    fn the_places_and_their_defaults() {
        let status = |line, store| match parsed(line, store).ok().unwrap().command {
            Command::AtHost(common, Ask::RepoStatus) => common,
            _ => panic!("another command"),
        };
        let bare = status("repo status", Some("/env"));
        assert_eq!(bare.store, PathBuf::from("/env"));
        assert!(bare.repo.is_none() && bare.state_dir.is_none() && bare.deadline.is_none());
        let id = "0aB1".repeat(16);
        let line = format!(
            "repo status --store /s --repo {id} --state-dir /t --device-dir /d --runtime-dir /r --deadline-ms 7"
        );
        let full = status(&line, Some("/env"));
        assert_eq!(full.store, PathBuf::from("/s"), "the flag wins");
        assert_eq!(full.repo.unwrap().0[..2], [0x0a, 0xb1]);
        assert_eq!(full.state_dir, Some("/t".into()));
        assert_eq!(full.device_dir, Some("/d".into()));
        assert_eq!(full.runtime_dir, Some("/r".into()));
        assert_eq!(full.deadline, Some(Duration::from_millis(7)));
    }

    /// What a line asks. Its words are split at spaces.
    fn asked(line: &str) -> Ask {
        match parsed(line, Some("/s")) {
            Ok(Invocation {
                command: Command::AtHost(_, ask),
                ..
            }) => ask,
            Err(Stop::Wrong { failure, .. }) => panic!("{line}: {}", failure.text),
            _ => panic!("{line}"),
        }
    }

    #[test]
    fn a_node_is_a_path_or_an_id() {
        let main = || Cut {
            branch: Branch::Id(BranchId::MAIN),
            at: Version::Tip,
        };
        let path = |root, names: &[&str]| {
            Node::Path(root, names.iter().map(|&name| name.to_owned()).collect())
        };
        let id = "0aB1".repeat(16);
        let known = NodeId([0x0a, 0xb1].repeat(16).try_into().unwrap());
        for (line, node) in [
            ("", path(TreeRoot::Root, &[])),
            ("--trash", path(TreeRoot::Trash, &[])),
            ("--path /", path(TreeRoot::Root, &[])),
            ("--path /a%2F/b", path(TreeRoot::Root, &["a%2F", "b"])),
            ("--path-encoded /a%20/b", path(TreeRoot::Root, &["a ", "b"])),
            ("--trash --path /a", path(TreeRoot::Trash, &["a"])),
            (&format!("--id {id}"), Node::Id(known)),
            // A name that looks like an ID is a name.
            (&format!("--path /{id}"), path(TreeRoot::Root, &[&id])),
        ] {
            assert_eq!(
                asked(&format!("tree list {line}")),
                Ask::TreeList(main(), node),
                "{line}"
            );
        }
        assert_eq!(
            asked("tree resolve --trash --path /a"),
            Ask::TreeResolve(main(), TreeRoot::Trash, vec!["a".to_owned()])
        );
        assert_eq!(asked("view --tree"), Ask::View(main(), Scope::Tree));
        assert_eq!(
            asked("checkout --repository --output new"),
            Ask::Checkout(main(), Scope::Repository, Some("new".into()))
        );
        let digits = "ab".repeat(16);
        assert_eq!(
            asked(&format!(
                "history --id {id} --author {id} --intent {digits}"
            )),
            Ask::History {
                cut: main(),
                node: Node::Id(known),
                author: Some(ActorId(known.0)),
                intent: Some(IntentId([0xab; 16])),
            }
        );
        assert_eq!(
            asked(&format!("identity grants --grantee {id}")),
            Ask::IdentityGrants(Version::Tip, Some(SignerKey(known.0)))
        );

        // Two names for one thing, or none where one is needed.
        for line in [
            "tree list --path /a --path-encoded /a",
            &format!("tree list --path /a --id {id}"),
            &format!("tree list --trash --id {id}"),
            "tree list --id 12",
            "tree list /a",
            "tree resolve",
            "tree resolve --trash",
            &format!("tree resolve --id {id}"),
            "view",
            "view --trash",
            "view --tree --repository",
            "view --tree --path /a",
            "view --tree --trash",
            "view --path /a --output new",
            "checkout --output new",
            "history",
            "branch resolve",
            "branch list --at tip",
            "identity grants --branch main",
        ] {
            wrong(&format!("{line} --store /s"));
        }
    }

    #[test]
    fn a_branch_and_a_version() {
        let cut = |line: &str| match asked(&format!("tree list {line}")) {
            Ask::TreeList(cut, _) => (cut.branch, cut.at),
            ask => panic!("{ask:?}"),
        };
        let digits = "0c".repeat(16);
        let main = Branch::Id(BranchId::MAIN);
        assert_eq!(cut("").0, main);
        assert_eq!(cut("--branch main").0, Branch::Alias("main".to_owned()));
        // The text of an ID is a name like any other.
        assert_eq!(
            cut(&format!("--branch {digits}")).0,
            Branch::Alias(digits.clone())
        );
        assert_eq!(
            cut(&format!("--branch-id {digits}")).0,
            Branch::Id(BranchId([12; 16]))
        );
        let (one, two) = ("01".repeat(32), "02".repeat(32));
        let op = |n| OpId([n; 32]);
        for (text, version) in [
            ("tip", Version::Tip),
            ("heads:", Version::Heads(Frontier::root())),
            (&format!("heads:{one}"), Version::Heads([op(1)].into())),
            (
                &format!("heads:{two},{one}"),
                Version::Heads([op(1), op(2)].into()),
            ),
            (&format!("anchor:{two}"), Version::Anchor(op(2))),
            (&format!("ref:{digits}"), Version::Ref([12; 16])),
        ] {
            assert_eq!(cut(&format!("--at {text}")).1, version, "{text}");
        }
        for text in [
            "",
            "Tip",
            "tip:",
            "newest",
            &one,
            "heads",
            "heads:12",
            &format!("heads:{one},"),
            &format!("heads:{one};{two}"),
            "anchor:",
            &format!("anchor:{digits}"),
            &format!("ref:{one}"),
        ] {
            let (_, _, said) = wrong(&format!("tree list --store /s --at={text}"));
            assert!(said.contains("--at"), "{text}: {said}");
        }
        wrong(&format!(
            "tree list --store /s --branch a --branch-id {digits}"
        ));
    }

    #[test]
    fn a_wrong_path_is_found_before_the_store() {
        use std::os::unix::ffi::OsStringExt;
        let code = |args: Vec<OsString>| match parse(&args, None) {
            Err(Stop::Wrong { failure, .. }) => {
                assert_eq!(failure.outcome, Outcome::Usage);
                (failure.code, failure.text)
            }
            _ => panic!("{args:?} is understood"),
        };
        for (option, text) in [
            ("--path", "a"),
            ("--path", ""),
            ("--path", "/a//b"),
            ("--path", "/a/"),
            ("--path", "/a/../b"),
            ("--path-encoded", "/a%2Fb"),
            ("--path-encoded", "/a%2"),
            ("--path-encoded", "/%ff"),
        ] {
            let args = ["tree", "resolve", option, text].map(OsString::from);
            assert_eq!(code(args.into()).0, "InvalidPath", "{option} {text}");
        }
        for option in ["--path", "--path-encoded"] {
            let mut args = ["view", option].map(OsString::from).to_vec();
            args.push(OsString::from_vec(b"/a/\xff".to_vec()));
            let (code, text) = code(args);
            assert_eq!(code, "InvalidPath");
            assert!(text.contains("component 1"), "{text}");
        }
    }

    #[test]
    fn a_wrong_line_still_names_its_command_and_its_form() {
        for (line, words, json) in [
            ("", "", false),
            ("--json", "", true),
            ("nothing", "", false),
            ("repo", "repo", false),
            ("repo --json", "repo", true),
            ("repo status", "repo status", false),
            ("repo status --store /s --what --json", "repo status", true),
            (
                "repo status --store /s --what -- --json",
                "repo status",
                false,
            ),
            ("repo status --store /s --repo 12", "repo status", false),
            (
                "repo status --store /s --deadline-ms soon",
                "repo status",
                false,
            ),
            ("repo status --store /s --spawned", "repo status", false),
            ("host --store /s", "host", false),
            ("recover --json", "recover", true),
            ("check --json", "check", true),
        ] {
            let (named, form, text) = wrong(line);
            assert_eq!((&named[..], form), (words, json), "{line:?}");
            assert!(!text.is_empty());
        }
        let long = format!("repo status --store /s --repo {}", "é".repeat(32));
        wrong(&long);
        // Complete, but for `--json`, which these two do not have (D105).
        let complete = format!("--store /s --repo {}", "ab".repeat(32));
        for line in [
            format!("recover {complete}"),
            format!("host --device-dir /d {complete}"),
        ] {
            assert!(parsed(&line, None).is_ok(), "{line}");
            let (_, _, text) = wrong(&format!("{line} --json"));
            assert!(text.contains("--json"), "{text}");
        }
        assert!(matches!(
            parsed("repo status", Some("")),
            Err(Stop::Wrong { .. })
        ));
    }

    #[test]
    fn help_is_no_error() {
        for line in ["--help", "repo --help", "repo status --help", "host --help"] {
            let Err(Stop::Help(text)) = parsed(line, None) else {
                panic!("{line}")
            };
            assert!(text.contains("Usage: deve"), "{text}");
        }
    }
}
