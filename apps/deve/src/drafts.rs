//! What a refused command leaves of its input for its user (S2 §2.7, §6.2; P7, "Drafts"). The
//! files are written here and nowhere else, and nothing reads them back.

use crate::journal::{Entry, EntryId, Publication};
use deve_local::{
    key_file::Directory,
    state::{StateError, StateRoot},
};
use deve_model::{
    NodeId,
    code::Code,
    json::Encode,
    request::{CommandBase, EditInput, Splice},
};
use std::{
    ffi::CString,
    fmt::Write as _,
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, ErrorKind, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// Their directory in the state root.
pub const DIRECTORY: &str = "drafts";

/// Where the input of a rejected edit is.
#[derive(Debug, Eq, PartialEq)]
pub struct Draft {
    /// The file.
    pub path: PathBuf,
    /// What it holds.
    pub holds: Holds,
}

/// What is known of the content of a [`Draft`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Holds {
    /// The whole input, and what its splices covered at the base.
    Input,
    /// The same without what the splices covered: the base could not be read.
    WithoutOld,
    /// Nothing. It was there already, from an earlier run, and nobody reads it back. Its user
    /// may have edited it, and that run may not have known what the splices covered.
    Earlier,
}

/// An edit that the host rejected.
pub struct Rejected<'a> {
    /// Its entry.
    pub entry: &'a Entry,
    /// The document.
    pub doc: NodeId,
    /// The version that its positions are of.
    pub base: &'a CommandBase,
    /// What it was to do.
    pub input: &'a EditInput<'a>,
    /// What its splices covered at the base, if that is known.
    pub covered: Option<Vec<String>>,
    /// The fingerprint of its receipt.
    pub fingerprint: &'a [u8; 32],
    /// The receipt's code.
    pub code: Code,
}

impl Rejected<'_> {
    /// Keep its input. When this returns, the draft is durable.
    ///
    /// Its name holds the request and the fingerprint, so a file of that name is this draft,
    /// perhaps edited since, and stays as it is (D101). `file` is where the command itself had
    /// a whole text from: no copy is made while that still holds it, and can be made durable.
    pub fn keep(&self, root: &StateRoot, file: Option<&Path>) -> Result<Draft, StateError> {
        let extension = match self.input {
            EditInput::Whole(text) => {
                if let Some(path) = file.and_then(|file| holding(file, text)) {
                    let holds = Holds::Input;
                    return Ok(Draft { path, holds });
                }
                "txt"
            }
            EditInput::Splices(_) => "json",
        };
        let mut name = format!("{}-", EntryId(self.entry.head.key));
        for byte in self.fingerprint {
            write!(name, "{byte:02x}").expect("a string takes everything");
        }
        let name = format!("{name}.{extension}");
        let directory = root.directory(DIRECTORY)?;
        let path = root.path(DIRECTORY).join(&name);
        let new = publish(&directory, &name, |out| self.write(out));
        let new = new.map_err(StateError::io(path.clone()))?;
        let holds = match self.input {
            _ if !new => Holds::Earlier,
            EditInput::Splices(_) if self.covered.is_none() => Holds::WithoutOld,
            _ => Holds::Input,
        };
        Ok(Draft { path, holds })
    }

    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match self.input {
            EditInput::Whole(text) => out.write_all(text.as_bytes()),
            EditInput::Splices(splices) => self.positional(splices, out),
        }
    }

    /// The draft of splices: one JSON object, with each splice on a line of its own. It is an
    /// object and no array, so that `--splices` refuses it: its positions are of the old base.
    fn positional(&self, splices: &[Splice<'_>], out: &mut impl Write) -> io::Result<()> {
        out.write_all(br#"{"format":"deve-draft","version":1"#)?;
        let mut member = |name: &str, value: &dyn Encode| -> io::Result<()> {
            write!(out, ",\"{name}\":")?;
            value.write_json(out)
        };
        member("repo", &self.entry.head.repo)?;
        member("branch", &self.base.branch)?;
        member("doc", &self.doc)?;
        member("base", &self.base.base)?;
        member("units", &"unicode scalar")?;
        member("code", &self.code)?;
        member("request_id", &self.entry.head.key.request_id)?;
        out.write_all(b",\"splices\":[")?;
        for (n, Splice { pos, len, text }) in splices.iter().enumerate() {
            let comma = if n == 0 { "" } else { "," };
            write!(out, "{comma}\n{{\"pos\":{pos},\"len\":{len},\"text\":")?;
            text.write_json(out)?;
            if let Some(covered) = &self.covered {
                out.write_all(b",\"old\":")?;
                covered[n].write_json(out)?;
            }
            out.write_all(b"}")?;
        }
        out.write_all(b"\n]}\n")
    }
}

/// Publish a draft. Says whether there was no such file yet.
fn publish(
    directory: &Directory,
    name: &str,
    write: impl FnOnce(&mut BufWriter<Publication<'_>>) -> io::Result<()>,
) -> io::Result<bool> {
    let mut out = BufWriter::new(Publication::create(directory)?);
    write(&mut out)?;
    let mut publication = out.into_inner()?;
    publication.sync()?;
    let name = CString::new(name).expect("hex and ASCII");
    let new = match publication.link(&name) {
        Ok(_) => true,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    #[cfg(feature = "testkit")]
    crate::steps::reached("draft-linked");
    // Also for one that was there: who made it may have died before this.
    directory.sync()?;
    #[cfg(feature = "testkit")]
    crate::steps::reached("draft-synced");
    Ok(new)
}

/// Keep what was to be signed, and did not fit one operation (S2 §6.2). There is no request,
/// so the draft has the name of its intent. When this returns, it is durable.
#[cfg(feature = "owner")]
pub fn unsigned(
    root: &StateRoot,
    repo: deve_model::RepoId,
    draft: crate::entries::Draft,
) -> Result<PathBuf, StateError> {
    use crate::entries::GovernanceAction::{Grant, RevokeDevice, RevokeGrant};
    let mut name = String::new();
    for byte in draft.intent.0 {
        write!(name, "{byte:02x}").expect("a string takes everything");
    }
    let name = format!("{name}.json");
    let directory = root.directory(DIRECTORY)?;
    let path = root.path(DIRECTORY).join(&name);
    let new = publish(&directory, &name, |out| {
        out.write_all(br#"{"format":"deve-governance-draft","version":1"#)?;
        let mut member = |name: &str, value: &dyn Encode| -> io::Result<()> {
            write!(out, ",\"{name}\":")?;
            value.write_json(out)
        };
        member("repo", &repo)?;
        member("cut", &draft.heads)?;
        member("intent", &draft.intent)?;
        match draft.action {
            Grant(grant) => member("grant", &crate::host::grant_of(grant))?,
            RevokeGrant(grant, reason) => {
                member("revoke_grant", &grant)?;
                member("reason", &reason)?;
            }
            RevokeDevice(device, reason) => {
                member("revoke_device", &device)?;
                member("reason", &reason)?;
            }
        }
        out.write_all(b"}\n")
    });
    new.map_err(StateError::io(path.clone()))?;
    Ok(path)
}

/// The real path of the user's own file, if it holds exactly this text and is durable now. A
/// pipe, or a name such as `/dev/stdin`, holds nothing once it was read.
fn holding(file: &Path, text: &str) -> Option<PathBuf> {
    let path = file.canonicalize().ok()?;
    if ["/dev", "/proc"].iter().any(|at| path.starts_with(at)) {
        return None;
    }
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let (mut file, mut left) = (BufReader::new(file), text.as_bytes());
    loop {
        let read = file.fill_buf().ok()?;
        if read.is_empty() {
            let holds = left.is_empty() && durable(file.get_ref(), &path).is_ok();
            return holds.then_some(path);
        }
        left = left.strip_prefix(read)?;
        let read = read.len();
        file.consume(read);
    }
}

/// Make a file of the user's durable, and the name that it has at this real path.
fn durable(file: &File, path: &Path) -> io::Result<()> {
    let directory = File::open(path.parent().expect("a file is in a directory"))?;
    #[cfg(feature = "testkit")]
    crate::steps::reached("own-file-read");
    file.sync_all()?;
    directory.sync_all()
}

/// Cuts what splices cover out of a text that comes in pieces. They are in order and share no
/// character (S1 §5).
#[derive(Debug)]
pub struct Cutter {
    /// For each splice, where it starts, where it ends, and what it covers.
    cuts: Vec<(u64, u64, String)>,
    /// The first that may still get something.
    next: usize,
    /// How many scalars came.
    at: u64,
}

impl Cutter {
    /// Nothing came yet.
    pub fn new(splices: &[Splice<'_>]) -> Self {
        let cut = |splice: &Splice<'_>| {
            let start = u64::from(splice.pos);
            (start, start + u64::from(splice.len), String::new())
        };
        Self {
            cuts: splices.iter().map(cut).collect(),
            next: 0,
            at: 0,
        }
    }

    /// Take the next piece.
    pub fn piece(&mut self, text: &str) {
        for c in text.chars() {
            while let Some((_, end, _)) = self.cuts.get(self.next)
                && *end <= self.at
            {
                self.next += 1;
            }
            match self.cuts.get_mut(self.next) {
                Some((start, _, covered)) if *start <= self.at => covered.push(c),
                Some(_) => {}
                None => return,
            }
            self.at += 1;
        }
    }

    /// What each splice covers. It is less than its length where the text ended before.
    pub fn end(self) -> Vec<String> {
        self.cuts.into_iter().map(|(.., covered)| covered).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::mpsc, thread, time::Duration};

    fn splice(pos: u32, len: u32) -> Splice<'static> {
        Splice {
            pos,
            len,
            text: "new",
        }
    }

    /// Counted in scalars, and the same however the text is cut into pieces.
    #[test]
    fn a_cutter_gives_what_each_splice_covers() {
        let text = "a🙂bcdé\nf";
        let splices = [
            splice(0, 0),
            splice(0, 1),
            splice(1, 2),
            splice(3, 0),
            splice(3, 0),
            splice(4, 1),
            splice(5, 2),
            splice(7, 9),
            splice(16, 1),
        ];
        let expected = ["", "a", "🙂b", "", "", "d", "é\n", "f", ""];
        let ends: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        for cuts in 0_u32..1 << (ends.len() - 1) {
            let mut cutter = Cutter::new(&splices);
            let mut from = 0;
            for (n, &at) in ends.iter().enumerate().skip(1) {
                if cuts & (1 << (n - 1)) != 0 {
                    cutter.piece(&text[from..at]);
                    from = at;
                }
            }
            cutter.piece(&text[from..]);
            assert_eq!(cutter.end(), expected, "{cuts:b}");
        }
    }

    /// What was not signed is whole in its draft, for each kind of it. It is only its
    /// owner's to read, and it lasts.
    #[cfg(feature = "owner")]
    #[test]
    fn what_was_not_signed_is_kept_whole() {
        crate::test_support::forget_synced();
        use crate::entries::{Draft, GovernanceAction};
        use deve_ledger::store::{codec::Detail, identity::Cut};
        use deve_model::{
            ActorId, ActorKind, AuthorEntry, Caps, Frontier, Grant, IntentId, OpId, ProposalScope,
            RevocationReason, SignerKey, Target,
        };
        use serde_json::{Value, json};
        use std::os::unix::fs::PermissionsExt;

        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let root = StateRoot::open(&base.join("state")).unwrap();
        let heads: Frontier = [OpId([3; 32]), OpId([4; 32])].into_iter().collect();
        let grant = Grant {
            grantee: SignerKey([5; 32]),
            authors: vec![AuthorEntry {
                actor: ActorId([6; 32]),
                kind: ActorKind::Agent,
                label: "a \"b\"".into(),
            }],
            main: false,
            proposals: ProposalScope::None,
            caps: Caps(Caps::TEXT),
            lease_term: 60,
            enrolment: None,
            label: "L".into(),
        };
        let hex = |byte: &str, n| byte.repeat(n);
        let cases = [
            (
                GovernanceAction::Grant(grant),
                json!({"grant": {
                    "grantee": hex("05", 32),
                    "authors": [{"actor": hex("06", 32), "kind": "agent", "label": "a \"b\""}],
                    "main": false,
                    "proposals": "none",
                    "caps": 1,
                    "lease_term": "60",
                    "label": "L",
                }}),
            ),
            (
                GovernanceAction::RevokeGrant(OpId([7; 32]), RevocationReason::Revoked),
                json!({"revoke_grant": hex("07", 32), "reason": "revoked"}),
            ),
            (
                GovernanceAction::RevokeDevice(SignerKey([8; 32]), RevocationReason::LeaseExpired),
                json!({"revoke_device": hex("08", 32), "reason": "lease_expired"}),
            ),
        ];
        for (n, (action, said)) in cases.into_iter().enumerate() {
            let intent = IntentId([n as u8 + 0x10; 16]);
            let draft = Draft {
                cut: Cut::Tip,
                heads: heads.clone(),
                intent,
                action,
                detail: Detail::BaseNotRepresentable {
                    dag: Target::Repository,
                    exact_parent_count: 2,
                    required_bytes: 0,
                    limit: 0,
                },
            };
            let path = unsigned(&root, deve_model::RepoId([1; 32]), draft).unwrap();
            let name = hex(&format!("1{n}"), 16);
            assert_eq!(path, root.path("drafts").join(format!("{name}.json")));
            assert!(crate::test_support::is_durable(&base, &path, true));
            let mode = path.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o7777, 0o600);
            let mut kept: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let mut expected = json!({
                "format": "deve-governance-draft",
                "version": 1,
                "repo": hex("01", 32),
                "cut": [hex("03", 32), hex("04", 32)],
                "intent": name,
            });
            let members = expected.as_object_mut().unwrap();
            members.extend(said.as_object().unwrap().clone());
            if let Some(grant) = kept.get_mut("grant") {
                // As `identity grants` has it, whatever that says beside these.
                let named = said["grant"].as_object().unwrap();
                let grant = grant.as_object_mut().unwrap();
                grant.retain(|name, value| named.contains_key(name) || !value.is_null());
            }
            assert_eq!(kept, expected);
        }
    }

    #[test]
    fn a_users_file_is_the_draft_while_it_holds_the_text() {
        let scratch = tempfile::tempdir().unwrap();
        let base = scratch.path().canonicalize().unwrap();
        let file = base.join("file");
        // Over the buffer of one read.
        let text = "text ".repeat(4000);
        fs::write(&file, &text).unwrap();
        assert_eq!(holding(&file, &text), Some(file.clone()));
        std::os::unix::fs::symlink("file", base.join("link")).unwrap();
        assert_eq!(holding(&base.join("link"), &text), Some(file.clone()));
        fs::write(base.join("empty"), "").unwrap();
        assert_eq!(holding(&base.join("empty"), ""), Some(base.join("empty")));

        for other in [
            &text[1..],
            &text[..text.len() - 1],
            &format!("{text}\n"),
            "",
        ] {
            assert_eq!(holding(&file, other), None);
        }
        assert_eq!(holding(&base, ""), None, "a directory");
        assert_eq!(holding(&base.join("missing"), ""), None);
        assert_eq!(holding(Path::new("/dev/null"), ""), None);
        // Nobody writes to it, and nobody waits for that.
        let pipe = base.join("pipe");
        let name = CString::new(pipe.to_str().unwrap()).unwrap();
        // SAFETY: the path is a string that ends with a zero.
        #[allow(unsafe_code)]
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0);
        let (told, heard) = mpsc::channel();
        thread::spawn(move || told.send(holding(&pipe, "")));
        let limit = Duration::from_secs(60);
        assert_eq!(heard.recv_timeout(limit), Ok(None), "it does not wait");
    }
}
