//! A request of the journal, its receipt, and the notice about it, as a command shows them
//! (P7, "Output, exit codes and waiting").

use super::{
    detail,
    error::Failure,
    output::{Json, Object, line},
    path,
    read::{utc, version},
    write,
};
#[cfg(feature = "owner")]
use crate::init::FirstRequest;
use crate::{
    drafts::Holds,
    journal::{Entry, EntryId, Form, Head, Listed, Target, TargetKind},
    session::{Beside, spelled},
};
use deve_ledger::{
    decode_body, parse_frame,
    store::codec::{Detail, RequestKey, decode_detail},
};
use deve_model::{
    IntentId,
    json::Encode,
    request::{Command, CommandBase, CommandV1},
    wire,
};
use std::{os::unix::ffi::OsStrExt, path::Path};

impl Encode for EntryId {
    fn write_json(&self, out: &mut dyn std::io::Write) -> std::io::Result<()> {
        self.to_string().write_json(out)
    }
}

/// A path under the state root, for programs.
pub fn file(at: &Path) -> String {
    path::of_file(at.as_os_str().as_bytes())
}

/// The branch, the version and the intent of a command. Only one for an alias has no base.
fn base<'c>(command: &'c Command<'_>) -> Option<&'c CommandBase> {
    match command {
        Command::DocCreate { base, .. }
        | Command::DirCreate { base, .. }
        | Command::TreeRename { base, .. }
        | Command::TreeMove { base, .. }
        | Command::TreeDelete { base, .. }
        | Command::TreeRestore { base, .. }
        | Command::DocEdit { base, .. }
        | Command::AnchorCreate { base, .. }
        | Command::UndoIntent { base, .. }
        | Command::RedoOps { base, .. } => Some(base),
        Command::BranchAliasPut { .. } | Command::BranchAliasRemove { .. } => None,
    }
}

fn intent_of(entry: &Entry) -> Option<IntentId> {
    let command = match entry.form() {
        Form::Command(command) => command,
        // Every operation of a signed entry that this program makes has the same.
        Form::Entry(frames) => {
            let body = parse_frame(frames.first()?).ok()?.body;
            return Some(decode_body(body).ok()?.op.intent);
        }
    };
    match command.command() {
        Command::BranchAliasPut { intent, .. } | Command::BranchAliasRemove { intent, .. } => {
            Some(*intent)
        }
        command => base(command).map(|base| base.intent),
    }
}

/// What a command was told, by the names of the wire. `None` for an edit: its input is in its
/// draft.
fn arguments(command: &Command<'_>) -> Option<Vec<(&'static str, Json)>> {
    let json = |value: &dyn Encode| Json(value.to_json());
    let mut said = match command {
        Command::DocEdit { .. } => return None,
        Command::DocCreate { parent, name, .. } | Command::DirCreate { parent, name, .. } => {
            vec![("parent", json(parent)), ("name", json(name))]
        }
        Command::TreeRename { node, name, .. } => {
            vec![("node", json(node)), ("name", json(name))]
        }
        Command::TreeMove { node, dst, .. } | Command::TreeRestore { node, dst, .. } => {
            vec![("node", json(node)), ("dst", json(dst))]
        }
        Command::TreeDelete { node, .. } => vec![("node", json(node))],
        Command::AnchorCreate { name, message, .. } => {
            vec![("name", json(name)), ("message", json(message))]
        }
        Command::UndoIntent {
            target_author,
            target_intent,
            ..
        } => vec![
            ("target_author", json(target_author)),
            ("target_intent", json(target_intent)),
        ],
        Command::RedoOps { targets, .. } => vec![("targets", json(targets))],
        Command::BranchAliasPut {
            name, expected, to, ..
        } => {
            let expected = expected
                .as_ref()
                .map(|expected| ("expected", json(expected)));
            let mut said = vec![("name", json(name)), ("to", json(to))];
            said.extend(expected);
            said
        }
        Command::BranchAliasRemove { name, expected, .. } => {
            vec![("name", json(name)), ("expected", json(expected))]
        }
    };
    if let Some(base) = base(command) {
        said.extend([("branch", json(&base.branch)), ("base", json(&base.base))]);
    }
    Some(said)
}

/// The identity of a request, and its intent if it has one.
pub fn request(entry: &Entry) -> Json {
    let head = &entry.head;
    identity(&head.key, &head.digest, intent_of(entry))
}

fn identity(key: &RequestKey, digest: &[u8; 32], intent: Option<IntentId>) -> Json {
    Object::new()
        .put("creating_key", &key.creating_key)
        .put("request_id", &key.request_id)
        .put("digest", digest)
        .put("intent", &intent)
        .value()
}

fn target(target: &Target) -> Object {
    let (kind, id) = (kind(target.kind), &target.id);
    let id = match target.kind {
        TargetKind::Alias => String::from_utf8_lossy(id).into_owned(),
        _ => hex(id),
    };
    Object::new().put("kind", kind).put("id", id.as_str())
}

fn kind(kind: TargetKind) -> &'static str {
    match kind {
        TargetKind::Document => "document",
        TargetKind::Node => "node",
        TargetKind::Parent => "parent",
        TargetKind::Grantee => "grantee",
        TargetKind::Grant => "grant",
        TargetKind::Device => "device",
        TargetKind::Alias => "alias",
    }
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(text, "{byte:02x}").expect("a string takes everything");
    }
    text
}

/// What an entry is about, for programs. One without a readable head is damaged.
pub fn about(id: EntryId, head: Option<&Head>) -> Object {
    let object = Object::new().put("id", &id);
    match head {
        Some(head) => object
            .put("method", head.method.as_str())
            .put("target", &head.target.as_ref().map(|at| target(at).value()))
            .put("input", &head.input.as_deref())
            .put("created", &head.created),
        None => object.put("corrupt", &true),
    }
}

/// The command that made an entry, in one line for people.
pub fn made_by(head: &Head) -> String {
    let mut said = line(&head.method);
    let named = match (&head.input, &head.target) {
        // It is the `--path-encoded` form already, so nothing in it steers a terminal.
        (Some(input), _)
            if ["doc.", "dir.", "tree."]
                .iter()
                .any(|group| head.method.starts_with(group)) =>
        {
            Some(pasted(input))
        }
        (Some(input), _) => Some(line(input)),
        (None, Some(target)) if target.kind == TargetKind::Alias => {
            Some(line(&String::from_utf8_lossy(&target.id)))
        }
        (None, Some(target)) => Some(format!("{} {}", kind(target.kind), hex(&target.id))),
        (None, None) => None,
    };
    if let Some(named) = named {
        said.push(' ');
        said.push_str(&named);
    }
    if let Some(created) = head.created {
        said.push_str(&format!(" of {}", utc(created.saturating_mul(1000))));
    }
    said
}

/// An input that is a path, as an argument to paste.
pub fn pasted(input: &str) -> String {
    match input.strip_prefix("trash:") {
        Some(path) => format!("--trash --path-encoded '{}'", line(path)),
        None => format!("--path-encoded '{}'", line(input)),
    }
}

/// The input of a command that names a node: one spelling for both options.
pub fn spelling(trash: bool, names: &[String]) -> String {
    let path = path::printed(names.iter().map(String::as_str));
    match trash {
        true => format!("trash:{path}"),
        false => path,
    }
}

/// The orphaned entries that a command leaves in the journal.
pub struct Notices {
    entries: Vec<Listed>,
    /// Whether each is named, as after a write, or only counted.
    named: bool,
}

impl Notices {
    /// After a read, which only counts them.
    pub fn counted(entries: Vec<Listed>) -> Self {
        Self {
            entries,
            named: false,
        }
    }

    /// After a write.
    pub fn named(entries: Vec<Listed>) -> Self {
        Self {
            entries,
            named: true,
        }
    }

    pub(super) fn object(&self) -> Object {
        let object = Object::new().put("orphaned", &(self.entries.len() as u32));
        if !self.named || self.entries.is_empty() {
            return object;
        }
        let entries = self.entries.iter();
        let entries: Vec<Json> = entries
            .map(|entry| about(entry.id, entry.head.as_ref()).value())
            .collect();
        object.put("entries", &entries)
    }

    pub(super) fn lines(&self) -> Vec<String> {
        if self.entries.is_empty() {
            return Vec::new();
        }
        if !self.named {
            let count = self.entries.len();
            return vec![format!(
                "deve: {count} requests of earlier commands are not settled: `deve request list` names them"
            )];
        }
        let line = |Listed { id, head }: &Listed| match head {
            Some(head) => format!(
                "deve: not settled: {}: `deve request resend {id}`",
                made_by(head)
            ),
            None => format!("deve: JournalCorrupt: the head of {id} cannot be read"),
        };
        self.entries.iter().map(line).collect()
    }
}

/// A terminal receipt, as one command gives it.
pub struct Settled<'a> {
    /// The entry.
    pub entry: &'a Entry,
    /// Its receipt.
    pub receipt: &'a wire::Receipt,
    /// The next base, which only the answer to a send has.
    pub next_base: Option<&'a wire::NextBase>,
    /// Where its rejected record is.
    pub record: Option<&'a Path>,
    /// What was found for it.
    pub beside: &'a Beside,
    /// Whether an earlier command made it.
    pub recovered: bool,
    /// Whether the entry stays, for its own command.
    pub stays: bool,
}

/// What a grant does that takes the default author of its device away (D145).
pub const NO_AUTHOR: &str =
    "The device has no author of its own after this grant: its later commands get AuthorNotBound";

/// The command that clears an entry whose result was given.
pub fn clears(id: EntryId) -> String {
    format!("deve request abandon {id}")
}

/// The inline part of a receipt's detail. A longer one is in the rejected record.
fn detail_of(receipt: &wire::Receipt) -> Option<Detail> {
    let bytes = receipt.detail.as_ref()?;
    decode_detail(receipt.detail_tag, &bytes.0).ok()
}

/// What a receipt says, in short.
fn result_of(receipt: &wire::Receipt) -> String {
    match &receipt.state {
        wire::ReceiptState::Committed => "committed".to_owned(),
        wire::ReceiptState::Rejected(rejection) => {
            format!("rejected as {}", rejection.code.name())
        }
    }
}

/// Who made the request of a receipt.
fn maker(recovered: bool) -> &'static str {
    match recovered {
        true => "earlier request ",
        false => "",
    }
}

/// The identity of a first request, as [`request`] gives that of an entry.
#[cfg(feature = "owner")]
pub fn first_request(request: &FirstRequest) -> Json {
    identity(&request.key, &request.digest, Some(request.intent))
}

/// The receipt of a first request, which is in no journal: the line for programs, and those
/// for people.
#[cfg(feature = "owner")]
pub fn first(
    receipt: &wire::Receipt,
    request: &FirstRequest,
    recovered: bool,
) -> (Object, Vec<String>) {
    let detail = detail_of(receipt);
    let object = Object::new()
        .put("method", "init")
        .put("request", &first_request(request))
        .put("receipt", receipt)
        .put("detail", &detail.as_ref().and_then(detail::json))
        .put("recovered", &recovered);
    let mut lines = vec![
        format!("{}{}: init", maker(recovered), result_of(receipt)),
        format!("request {}", EntryId(request.key)),
        format!("intent {}", spelled(&request.intent)),
    ];
    lines.extend(detail.iter().flat_map(detail::lines));
    (object, lines)
}

impl Settled<'_> {
    fn is_committed(&self) -> bool {
        matches!(self.receipt.state, wire::ReceiptState::Committed)
    }

    /// The rejected command, whose arguments go back to its user (S2 §2.7).
    fn rejected(&self) -> Option<CommandV1<'_>> {
        match self.entry.form() {
            Form::Command(command) if !self.is_committed() => Some(command),
            _ => None,
        }
    }

    fn arguments(&self) -> Option<Json> {
        let mut object = Object::new();
        for (name, value) in arguments(self.rejected()?.command())? {
            object = object.put(name, &value);
        }
        Some(object.value())
    }

    /// The same for people, who get a wide base in short.
    fn arguments_lines(&self) -> Option<Vec<String>> {
        let command = self.rejected()?;
        let command = command.command();
        let said = |(name, value): (&str, Json)| {
            let value = match (name, base(command)) {
                ("base", Some(base)) => write::version(&base.base),
                _ => line(&value.0),
            };
            format!("argument {name} {value}")
        };
        Some(arguments(command)?.into_iter().map(said).collect())
    }

    /// The line for programs.
    pub fn object(&self) -> Object {
        let grant = self.beside.grant.as_ref();
        let grant = grant.and_then(|read| read.as_ref().ok());
        let takes = grant.is_some_and(|now| now.takes_default_author);
        let record = self.record.map(file);
        let kept = self.beside.draft.as_ref();
        let draft = kept.map(|draft| file(&draft.path));
        let holds = |what| {
            let is = kept.is_some_and(|draft| draft.holds == what);
            is.then_some(true)
        };
        Object::new()
            .put("method", self.entry.head.method.as_str())
            .put("request", &request(self.entry))
            .put("receipt", self.receipt)
            .put(
                "detail",
                &detail_of(self.receipt).as_ref().and_then(detail::json),
            )
            .put("next_base", &self.next_base)
            .put("draft", &draft.as_deref())
            .put("draft_without_old", &holds(Holds::WithoutOld))
            .put("draft_was_there", &holds(Holds::Earlier))
            .put("arguments", &self.arguments())
            .put("record", &record.as_deref())
            .put("recovered", &self.recovered)
            .put("revoked", &grant.map(|now| now.revoked))
            .put("takes_default_author", &takes.then_some(true))
    }

    /// The lines for people.
    pub fn lines(&self) -> Vec<String> {
        let head = &self.entry.head;
        let (who, result) = (maker(self.recovered), result_of(self.receipt));
        let mut lines = vec![
            format!("{who}{result}: {}", made_by(head)),
            format!("request {}", EntryId(head.key)),
        ];
        lines.extend(intent_of(self.entry).map(|intent| format!("intent {}", spelled(&intent))));
        if let wire::ReceiptState::Rejected(rejection) = &self.receipt.state {
            lines.extend(Failure::advice(rejection.code).map(str::to_owned));
        }
        match detail_of(self.receipt) {
            Some(detail) => lines.extend(detail::lines(&detail)),
            None if self.record.is_some() => {
                lines.push("its detail is too long to show here: the record has it".into());
            }
            None => lines.push("its detail is too long to show here".into()),
        }
        lines.extend(
            self.record
                .map(|path| format!("record {}", line(&file(path)))),
        );
        if let Some(draft) = &self.beside.draft {
            lines.push(format!("draft {}", line(&file(&draft.path))));
            let more = match draft.holds {
                Holds::Input => None,
                Holds::WithoutOld => Some(
                    "the draft does not say what it was to replace: the base could not be read",
                ),
                Holds::Earlier => {
                    Some("the draft was there already, from an earlier run, and stayed as it was")
                }
            };
            lines.extend(more.map(str::to_owned));
        }
        lines.extend(self.arguments_lines().into_iter().flatten());
        match &self.beside.grant {
            Some(Ok(now)) => {
                let state = if now.revoked {
                    "revoked now"
                } else {
                    "not revoked"
                };
                lines.push(format!("the grant is {state}"));
                lines.extend(now.takes_default_author.then(|| NO_AUTHOR.to_owned()));
            }
            Some(Err(why)) => {
                lines.push(format!(
                    "whether the grant is revoked now is not known: {why}"
                ));
            }
            None => {}
        }
        match self.next_base {
            Some(wire::NextBase::Version(at)) => lines.push(format!("next base {}", version(at))),
            Some(wire::NextBase::Unavailable(_)) => {
                lines.push("next base: too wide to name, so read the version again".into());
            }
            None if self.is_committed() && self.recovered => {
                lines.push("read the version again for a next base".into());
            }
            None => {}
        }
        if self.stays {
            let clears = clears(EntryId(head.key));
            lines.push(format!(
                "it stays for its own command: `{clears}` clears it"
            ));
        }
        lines
    }
}
