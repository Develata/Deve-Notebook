//! The CLI's request journal (S2 §1.8; D101). The only code that reads or writes
//! `journal/` and `rejected/`.
//!
//! An entry is one file, there from before its request is first sent until its result was
//! given. [`Work`] is the work on one entry. It does the steps on files, and hands its
//! caller every question to the host and every result to print. [`step`] says which step
//! follows which.

pub mod cut;
mod files;
mod format;
pub mod step;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod tests;

use files::Opened;
pub use files::Patience;
pub(crate) use files::Publication;
pub use format::{Entry, EntryId, Form, Head, Rejection, Target, TargetKind};

#[cfg(test)]
use crate::test_support::checkpoint;
use deve_local::{
    key_file::Directory,
    state::{StateError, StateRoot},
};

use deve_ledger::store::codec::{DETAIL_PAGE_BYTES, RequestKey};
use deve_model::{RepoId, request::request_digest};
use format::{CONFLICT, Fields, Hashed, Name, ReadError};
use std::{
    cell::OnceCell,
    ffi::{CStr, CString},
    fs::File,
    io::{self, BufReader, BufWriter, Seek, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use step::{Answer, End, Event, Role, State, Step, Unsendable};

const JOURNAL: &str = "journal";
const REJECTED: &str = "rejected";

/// The directories of the state root that have to survive the store.
pub const DIRECTORIES: [&str; 2] = [JOURNAL, REJECTED];

/// The method of a grant's entry.
pub const GRANT: &str = "grant";
/// The method of a device revocation's entry.
pub const REVOKE_DEVICE: &str = "revoke device";

/// What a command is about to do, as far as it recognizes its earlier entries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
    /// The repository.
    pub repo: RepoId,
    /// The store's path.
    pub instance: Vec<u8>,
    /// The command's method.
    pub method: String,
    /// What it writes to.
    pub target: Option<Target>,
    /// How its user named that, or the argument that names the action.
    pub input: Option<String>,
}

impl Action {
    /// The command's role at this entry before its write, or `None` for an entry that it
    /// leaves alone.
    pub fn role(&self, head: &Head) -> Option<Role> {
        fn equal<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            a.is_some() && a == b
        }
        if head.repo != self.repo {
            return None;
        }
        if head.instance == self.instance
            && head.method == self.method
            && (equal(&head.target, &self.target) || equal(&head.input, &self.input))
        {
            return Some(Role::Same);
        }
        // Whatever could still add to the thing it revokes, made at any store path.
        let revoked = self.target.as_ref().map(|target| Target {
            kind: TargetKind::Grantee,
            id: target.id.clone(),
        });
        let revokes_its_grantee =
            self.method == REVOKE_DEVICE && head.method == GRANT && equal(&head.target, &revoked);
        revokes_its_grantee.then_some(Role::Revocation)
    }
}

/// An entry as seen by a command that does not work on it. Nothing here was checked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    /// The entry's ID, from its file name.
    pub id: EntryId,
    /// Its head, or `None` if that cannot be read: the entry is `JournalCorrupt`.
    pub head: Option<Head>,
}

/// What is in `journal/`.
#[derive(Debug, Default)]
pub struct Look {
    /// The entries in creation order, those without a head last.
    pub entries: Vec<Listed>,
    /// The names that are none of the journal's.
    pub unknown: Vec<CString>,
}

/// An open directory of the journal, and where it lies.
#[derive(Debug)]
struct Folder {
    path: PathBuf,
    directory: Directory,
}

impl Folder {
    fn at(&self, name: &Name) -> PathBuf {
        self.path.join(name.to_string())
    }

    /// An error at one of its files.
    fn failed(&self, name: &Name) -> impl FnOnce(io::Error) -> StateError + use<> {
        StateError::io(self.at(name))
    }

    /// An error at one that was to be opened and read.
    fn unread(&self, name: &Name, source: io::Error) -> StateError {
        StateError::opening(&self.at(name), source)
    }

    fn names(&self) -> Result<Vec<CString>, StateError> {
        let failed = StateError::io(self.path.clone());
        self.directory.names().map_err(failed)
    }

    fn sync(&self) -> Result<(), StateError> {
        let failed = StateError::io(self.path.clone());
        self.directory.sync().map_err(failed)
    }

    fn again(&self) -> Result<Self, StateError> {
        let directory = self.directory.again();
        Ok(Self {
            path: self.path.clone(),
            directory: directory.map_err(StateError::io(self.path.clone()))?,
        })
    }
}

/// The open journal.
///
/// Work on an entry borrows it mutably, so through one of these a process has the lock of one
/// entry at a time. A second one would have its own: a command has one, and so never waits
/// for a lock while it holds another (S2 §1.8, "The lock").
#[derive(Debug)]
pub struct Journal<'r> {
    root: &'r StateRoot,
    entries: Folder,
    rejected: OnceCell<Folder>,
}

impl<'r> Journal<'r> {
    /// Open it, creating it if it is missing.
    pub fn open(root: &'r StateRoot) -> Result<Self, StateError> {
        Ok(Self::new(root, root.directory(JOURNAL)?))
    }

    /// Open it for a command that writes nothing, which does not create it.
    pub fn find(root: &'r StateRoot) -> Result<Option<Self>, StateError> {
        let entries = root.find_directory(JOURNAL)?;
        Ok(entries.map(|entries| Self::new(root, entries)))
    }

    fn new(root: &'r StateRoot, directory: Directory) -> Self {
        Self {
            root,
            entries: Folder {
                path: root.path(JOURNAL),
                directory,
            },
            rejected: OnceCell::new(),
        }
    }

    /// `rejected/`, created and durable in the state root from its first use on.
    fn rejected(&self) -> Result<&Folder, StateError> {
        if self.rejected.get().is_none() {
            let _ = self.rejected.set(Folder {
                path: self.root.path(REJECTED),
                directory: self.root.directory(REJECTED)?,
            });
        }
        Ok(self.rejected.get().expect("just set"))
    }

    /// Read every entry's head. A file that is gone meanwhile is left out.
    pub fn look(&self) -> Result<Look, StateError> {
        let mut look = Look::default();
        for file in self.entries.names()? {
            match Name::parse(&file) {
                Some(Name::Entry(id)) => {
                    let head = match read_head(&self.entries.directory, &file) {
                        Ok(None) => continue,
                        Ok(head) => head,
                        // A damaged one does not keep other commands from their work.
                        Err(ReadError::Corrupt) => None,
                        // It may be an entry of the same action, so nobody can go on.
                        Err(ReadError::Io(error)) => {
                            return Err(self.entries.unread(&Name::Entry(id), error));
                        }
                    };
                    look.entries.push(Listed { id, head });
                }
                Some(Name::Cut(_) | Name::Batch(..)) => {}
                Some(Name::Record(..)) | None => {
                    if !crate::key_file::is_temp_name(file.to_bytes(), b".") {
                        look.unknown.push(file);
                    }
                }
            }
        }
        // The names are lowercase hex, so their order is that of the bytes.
        look.entries.sort_by_key(|Listed { id, head }| {
            let seq = head.as_ref().map(|head| head.seq);
            (seq.is_none(), seq, id.0.creating_key, id.0.request_id)
        });
        Ok(look)
    }

    /// Whether another process works on this entry, or `None` if there is none.
    pub fn in_flight(&self, id: EntryId) -> Result<Option<bool>, StateError> {
        let name = Name::Entry(id);
        let directory = &self.entries.directory;
        let file = match files::open_to_lock(directory, &name.file()) {
            Ok(Some(file)) => file,
            Ok(None) => return Ok(None),
            // Nobody works on what is no file.
            Err(ReadError::Corrupt) => return Ok(Some(false)),
            Err(ReadError::Io(error)) => return Err(self.entries.unread(&name, error)),
        };
        let found = match files::try_lock(&file) {
            Ok(false) => Ok(Some(true)),
            Ok(true) => {
                files::leads_to(directory, &name.file(), &file).map(|there| there.then_some(false))
            }
            Err(error) => Err(error),
        };
        found.map_err(self.entries.failed(&name))
    }

    /// Write a new entry for this action and lock it. It has no name yet: that is the
    /// first step of the work.
    ///
    /// # Panics
    /// If `request` is not a canonical request to the action's repository, or a field is
    /// over its bound. The entry would be `JournalCorrupt` for ever.
    pub fn publish(
        &mut self,
        action: &Action,
        key: RequestKey,
        created: Option<u64>,
        request: Vec<u8>,
    ) -> Result<Work<'_>, StateError> {
        let look = self.look()?;
        let last = look
            .entries
            .iter()
            .filter_map(|entry| Some(entry.head.as_ref()?.seq))
            .max();
        let entry = Entry {
            head: Head {
                seq: last.unwrap_or(0).saturating_add(1),
                repo: action.repo,
                instance: action.instance.clone(),
                method: action.method.clone(),
                target: action.target.clone(),
                input: action.input.clone(),
                key,
                digest: request_digest(&request),
                created,
            },
            request,
        };
        assert!(entry.holds_its_request(), "not this repository's request");
        assert!(entry.within_bounds(), "no command line is that long");
        let id = EntryId(key);
        let name = Name::Entry(id);
        let write = || -> io::Result<_> {
            let out = BufWriter::new(Publication::create(&self.entries.directory)?);
            let mut publication = entry.write(out)?.into_inner()?;
            publication.sync()?;
            Ok(publication)
        };
        let publication = write().map_err(self.entries.failed(&name))?;
        Ok(Work {
            publication: Some(publication),
            entry: Some(entry),
            // It holds its lock already.
            ..Work::new(self, id, Role::Maker, Patience::For(Duration::ZERO))
        })
    }

    /// Make what a look found durable, the names that others removed included (D103).
    pub fn sync(&self) -> Result<(), StateError> {
        self.entries.sync()
    }

    /// Work on an entry. `patience` is for its lock, in a role that waits.
    pub fn work(&mut self, id: EntryId, role: Role, patience: Patience) -> Work<'_> {
        Work::new(self, id, role, patience)
    }
}

/// The names in `rejected/` that are none of a record's. The directory can be there without
/// a journal.
pub fn unknown_records(root: &StateRoot) -> Result<Vec<CString>, StateError> {
    let Some(rejected) = root.find_directory(REJECTED)? else {
        return Ok(Vec::new());
    };
    let failed = StateError::io(root.path(REJECTED));
    let mut names = rejected.names().map_err(failed)?;
    names.retain(|name| {
        !matches!(Name::parse(name), Some(Name::Record(..)))
            && !crate::key_file::is_temp_name(name.to_bytes(), b".")
    });
    Ok(names)
}

fn read_head(directory: &Directory, name: &CStr) -> Result<Option<Head>, ReadError> {
    let Some(file) = files::open(directory, name)? else {
        return Ok(None);
    };
    let length = file.metadata()?.len();
    let mut fields = Fields::new(BufReader::new(&*file), length);
    Head::read(&mut fields).map(Some)
}

/// What the work needs from its caller.
#[derive(Debug)]
pub enum Want<'a> {
    /// Ask for the status of this request, in a session at the entry's instance, bound to
    /// its creating key. Reply with [`Reply::Status`], `Lost` or `Unsendable`.
    Status(&'a Entry),
    /// Send it, in such a session. The replies are the same.
    Send(&'a Entry),
    /// Ask for this page of a rejection's detail. Reply with [`Reply::Page`] or `Lost`.
    Page {
        /// The entry.
        entry: &'a Entry,
        /// The rejection. That the page is of the receipt with this fingerprint is the
        /// host's to keep. Here only its length is checked.
        rejection: &'a Rejection,
        /// The page's number, from 0.
        number: u64,
    },
    /// For a rejected one, make its draft first (S2 §2.7). Give the result that the host
    /// answered last, and flush it. Reply with [`Reply::Given`] or `NotGiven`.
    Give(Answer),
    /// Nothing more. The lock is held until the work is dropped.
    End(End),
}

/// The host's answer about a request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    /// It has no record of it.
    Unknown,
    /// The same, for a command that was made under a key which is not the host's now. Only
    /// a session under the host's key sends one (S2 §1.3), so this one goes nowhere.
    Stranded,
    /// The same, for a command under the host's key whose author is not the author of the
    /// host's session now. No session that is opened now sends it, but what was sent before
    /// may still be on its way to the host.
    Unbound,
    /// It waits for a dependency.
    Waiting,
    /// A committed receipt.
    Committed,
    /// A rejected receipt.
    Rejected(Rejection),
    /// Another request has this ID.
    Conflict,
    /// An error that the host does not record.
    Refused,
}

/// What came of what the work wanted.
#[derive(Debug)]
pub enum Reply {
    /// The host's answer.
    Status(Status),
    /// A page's bytes.
    Page(Vec<u8>),
    /// The connection was lost before the answer. The caller opens a new one for the
    /// next question.
    Lost,
    /// No session can be opened for this entry.
    Unsendable(Unsendable),
    /// The result was given and flushed.
    Given,
    /// It could not be given.
    NotGiven,
}

/// The work on one entry.
#[derive(Debug)]
pub struct Work<'j> {
    journal: &'j Journal<'j>,
    id: EntryId,
    state: State,
    patience: Patience,
    /// How long it waited for the lock.
    waited: Duration,
    /// A new entry, before it has its name.
    publication: Option<Publication<'j>>,
    /// The entry's file, and with it the lock once that is taken.
    file: Option<Opened>,
    /// What the file holds, once that was checked.
    entry: Option<Entry>,
    rejection: Option<Rejection>,
    record: Option<Record<'j>>,
    /// The rejected record, once it has its name.
    recorded: Option<PathBuf>,
    /// Why the end of the entry may not be durable.
    unsynced: Option<StateError>,
}

/// A rejected record that is being written.
#[derive(Debug)]
struct Record<'j> {
    out: Hashed<BufWriter<Publication<'j>>>,
    /// How much of the detail is still to come, and in which page.
    left: u64,
    page: u64,
}

impl<'j> Work<'j> {
    fn new(journal: &'j Journal<'j>, id: EntryId, role: Role, patience: Patience) -> Self {
        Self {
            journal,
            id,
            state: State::new(role),
            patience,
            waited: Duration::ZERO,
            publication: None,
            file: None,
            entry: None,
            rejection: None,
            record: None,
            recorded: None,
            unsynced: None,
        }
    }

    /// The role in which it is done.
    pub fn role(&self) -> Role {
        self.state.role()
    }

    /// The entry, once it was checked, or as it was made.
    pub fn entry(&self) -> Option<&Entry> {
        self.entry.as_ref()
    }

    /// Whether the entry that this work makes has its name. From then on another process
    /// can have sent it, or finished it, whatever became of this work.
    pub fn is_published(&self) -> bool {
        self.file.is_some()
    }

    /// The state root that the journal is in.
    pub fn root(&self) -> &'j StateRoot {
        self.journal.root
    }

    /// Where the rejected record is that this work published.
    pub fn record(&self) -> Option<&Path> {
        self.recorded.as_deref()
    }

    /// How long it has waited for the entry's lock.
    pub fn waited(&self) -> Duration {
        self.waited
    }

    /// Why a power loss may bring an entry back that this work removed.
    pub fn unsynced(&self) -> Option<&StateError> {
        self.unsynced.as_ref()
    }

    /// Do the steps on files up to the next one that needs the caller.
    ///
    /// An error is a file's or a directory's. The work stops as a kill would stop it: the
    /// entry stays, or is finished, and the next process starts again. After an error the
    /// work can only be dropped.
    pub fn run(&mut self) -> Result<Want<'_>, StateError> {
        let step = loop {
            let step = self.state.step();
            match self.do_step(step)? {
                Some(event) => self.advance(event),
                None => break step,
            }
        };
        let entry = self.entry.as_ref();
        Ok(match step {
            Step::Ask => Want::Status(entry.expect("checked")),
            Step::Send => Want::Send(entry.expect("checked")),
            Step::Record(_) => Want::Page {
                entry: entry.expect("checked"),
                rejection: self.rejection.as_ref().expect("with the receipt"),
                number: self.record.as_ref().expect("begun").page,
            },
            Step::Give(answer) => Want::Give(answer),
            Step::End(end) => Want::End(end),
            step => unreachable!("{step:?} is a step on files"),
        })
    }

    /// Take the caller's reply to what [`run`](Self::run) wanted.
    ///
    /// # Panics
    /// If the reply is to another want.
    pub fn reply(&mut self, reply: Reply) -> Result<(), StateError> {
        let event = match reply {
            Reply::Status(status) => Event::Host(match status {
                Status::Unknown => Answer::Unknown,
                Status::Stranded => Answer::Stranded,
                Status::Unbound => Answer::Unbound,
                Status::Waiting => Answer::Waiting,
                Status::Committed => Answer::Committed,
                Status::Conflict => Answer::Conflict,
                Status::Refused => Answer::Refused,
                Status::Rejected(rejection) => {
                    self.rejection = Some(rejection);
                    Answer::Rejected
                }
            }),
            Reply::Page(page) => match self.take_page(&page)? {
                true => return Ok(()),
                false => Event::Lost,
            },
            Reply::Lost => Event::Lost,
            Reply::Unsendable(why) => Event::Unsendable(why),
            Reply::Given => Event::Done,
            Reply::NotGiven => Event::NotGiven,
        };
        if event == Event::Lost {
            self.record = None;
        }
        self.advance(event);
        Ok(())
    }

    fn advance(&mut self, event: Event) {
        #[cfg(test)]
        checkpoint(&format!("{:?}", self.state.step()));
        #[cfg(feature = "testkit")]
        crate::steps::reached(&format!("{:?}", self.state.step()));
        self.state = self.state.next(event);
    }

    /// Do one step on files, or `None` for one that needs the caller.
    fn do_step(&mut self, step: Step) -> Result<Option<Event>, StateError> {
        let journal = self.journal;
        let name = Name::Entry(self.id);
        let (directory, failed) = (&journal.entries.directory, journal.entries.failed(&name));
        let taken = |taken| if taken { Event::Done } else { Event::Held };
        let event = match step {
            Step::Link => {
                let publication = self.publication.take().expect("a new entry");
                self.file = Some(publication.link(&name.file()).map_err(failed)?);
                Event::Done
            }
            Step::Open => match files::open_to_lock(directory, &name.file()) {
                Ok(Some(file)) => {
                    self.file = Some(file);
                    Event::Done
                }
                Ok(None) => Event::Absent,
                // It is no file, so there is nothing to lock or to read.
                Err(ReadError::Corrupt) => Event::Unsendable(Unsendable::Corrupt),
                Err(ReadError::Io(error)) => return Err(journal.entries.unread(&name, error)),
            },
            Step::TryLock => taken(files::try_lock(self.file()).map_err(failed)?),
            Step::WaitLock => {
                let (began, end) = self.patience.starts();
                let locked = files::wait_lock(self.file(), end).map_err(failed)?;
                self.waited = began.elapsed();
                taken(locked)
            }
            Step::CheckName => match files::leads_to(directory, &name.file(), self.file()) {
                Ok(true) => Event::Done,
                Ok(false) => Event::Absent,
                Err(error) => return Err(failed(error)),
            },
            Step::Sync => {
                journal.entries.sync()?;
                Event::Done
            }
            // Its name is gone and its result was given. So this error is one to tell, and
            // not the end of the work (D116).
            Step::SyncGone(_) => {
                self.unsynced = journal.entries.sync().err();
                Event::Done
            }
            Step::Check => match read_entry(self.file(), self.id.0) {
                Ok(entry) => {
                    self.entry = Some(entry);
                    Event::Done
                }
                Err(ReadError::Corrupt) => Event::Unsendable(Unsendable::Corrupt),
                Err(ReadError::Io(error)) => return Err(failed(error)),
            },
            Step::Record(answer) => {
                if self.record.is_none() {
                    self.record = Some(self.begin_record(answer)?);
                }
                match self.record.take_if(|record| record.left == 0) {
                    Some(record) => {
                        self.recorded = Some(self.publish_record(record)?);
                        Event::Done
                    }
                    None => return Ok(None),
                }
            }
            Step::SyncRecords(_) => {
                journal.rejected()?.sync()?;
                Event::Done
            }
            Step::Unlink(_) => {
                files::unlink(directory, &name.file()).map_err(failed)?;
                Event::Done
            }
            Step::Ask | Step::Send | Step::Give(_) | Step::End(_) => return Ok(None),
        };
        Ok(Some(event))
    }

    fn file(&self) -> &File {
        self.file.as_ref().expect("opened before")
    }

    /// Write a rejected record up to its detail, and the detail too if it is there.
    fn begin_record(&self, answer: Answer) -> Result<Record<'j>, StateError> {
        let rejected = self.journal.rejected()?;
        let begin = || -> io::Result<_> {
            let publication = Publication::create(&rejected.directory)?;
            let mut out = Hashed::new(BufWriter::new(publication));
            out.version()?;
            // The entry as it was when it was checked, or made. Its encoding is the only
            // one, so these are the file's bytes, but for damage that came later.
            let entry = self.entry.as_ref().expect("checked");
            out.length(entry.length()?)?;
            entry.write(&mut out)?;
            let mut left = 0;
            if answer == Answer::Conflict {
                out.write_all(&CONFLICT)?;
            } else {
                let rejection = self.rejection.as_ref().expect("with the receipt");
                rejection.write(&mut out)?;
                left = rejection.detail_bytes;
                // An inline detail of another length is not the receipt's: ask for it.
                if let Some(detail) = &rejection.detail
                    && detail.len() as u64 == left
                {
                    out.write_all(detail)?;
                    left = 0;
                }
            }
            Ok(Record { out, left, page: 0 })
        };
        begin().map_err(StateError::io(rejected.path.clone()))
    }

    /// Take one page of the detail. `false`: it is not the page that was asked for.
    fn take_page(&mut self, page: &[u8]) -> Result<bool, StateError> {
        let record = self.record.as_mut().expect("no page was wanted");
        let length = page.len() as u64;
        if length != record.left.min(DETAIL_PAGE_BYTES as u64) {
            return Ok(false);
        }
        let failed = StateError::io(self.journal.rejected()?.path.clone());
        record.out.write_all(page).map_err(failed)?;
        record.left -= length;
        record.page += 1;
        Ok(true)
    }

    fn publish_record(&self, record: Record<'_>) -> Result<PathBuf, StateError> {
        let rejected = self.journal.rejected()?;
        let publish = || -> io::Result<_> {
            let (out, checksum) = record.out.finish()?;
            let mut publication = out.into_inner()?;
            publication.sync()?;
            let name = Name::Record(self.id, checksum);
            publication.rename(&name.file())?;
            Ok(rejected.at(&name))
        };
        publish().map_err(StateError::io(rejected.path.clone()))
    }
}

fn read_entry(mut file: &File, key: RequestKey) -> Result<Entry, ReadError> {
    let length = file.metadata()?.len();
    file.rewind()?;
    Entry::read(BufReader::new(file), length, key)
}
