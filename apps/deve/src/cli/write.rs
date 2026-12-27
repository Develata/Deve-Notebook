//! The commands that write (P7, "One write, from start to end"). The steps are the same
//! for all of them, in this order, and what a command changes is in one place: the
//! [`Command`] that is drafted from its arguments and completed with what the host knows.

use super::{
    Found,
    args::{Act, Change, Input, New, Write},
    entry::{self, Notices, Settled},
    error::Failure,
    output::{Answer, End, Outcome, Output},
    prompt, read,
};
use crate::{
    host::WHOLE_TEXT,
    journal::{
        Action, EntryId, Head, Journal, Listed, Patience, Target, TargetKind, Work,
        step::{self, After, Open, Role, Stand},
    },
    session::{
        self, Beside, CallError, Client, Heard, Link, Node, Start, Stopped, Version, Worked, within,
    },
};
use deve_ledger::store::codec::RequestKey;
use deve_local::state::{StateError, StateRoot};
use deve_model::{
    ActorId, BranchId, Frontier, IntentId, NodeId, NodeKind, RepoId,
    json::{Scratch, splices},
    request::{Command, CommandBase, EditInput, FieldError, RequestV1},
    wire::{self, At, Call, Empty, Reply, TreeRoot},
};
use deve_protocol::{
    client::{Response, fingerprint},
    limits::HostLimits,
};
use std::{
    fs::File,
    io::{self, Read},
    path::Path,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::oneshot, time::Instant};

/// How long a command waits in all for entries of its own action (S2 §1.8).
const LOCK_WAIT: Duration = Duration::from_secs(30);

/// Fills the place of a node that only the host can name, so that the other arguments can be
/// checked before one is asked. It says nothing: [`resolve`] writes over it, and until then
/// [`has_target`] knows whether there is one.
const TO_RESOLVE: NodeId = NodeId([0xfe; 32]);

/// Make one write, up to its receipt.
pub async fn write(
    found: &Found,
    link: &mut Link,
    output: &mut Output<'_>,
    write: Write,
) -> Answer {
    let Write { change, new_action } = write;
    let (repo, until) = (found.place.repo, found.until);
    let instance = found.place.instance.clone();

    // 1. What can be known without a host.
    let text = match &change {
        Change::Edit { input, .. } => Some(text_of(input, until).await?),
        _ => None,
    };
    let mut scratch = Scratch::default();
    let input = edited(&change, text.as_deref(), &mut scratch)?;
    let intent = IntentId(random()?);
    let mut command = drafted(&change, input, intent)?;
    command.fields(WHOLE_TEXT).map_err(Failure::field)?;

    // 2. The host. The open requests are told of also where there is none.
    output.notices(Notices::named(open(found)?));
    link.client().await?;
    output.reached(repo, instance.clone());

    // 3. The earlier requests of the same action, as far as the arguments name it.
    let root = StateRoot::open(&found.root)?;
    let action = Action {
        repo,
        instance: instance.0,
        method: command.method().to_owned(),
        target: has_target(&change).then(|| target(&command)).flatten(),
        input: named(&change),
    };
    let mut own = Own::new(&root, found, action, new_action)?;
    own.look(link, output).await?;

    // 4. Everything the user named, at one cut. From here on there are IDs only.
    let client = link.client().await?;
    // Of one host, so that they belong together.
    let creating_key = client.host_key().expect("known since hello");
    let author = match client.author() {
        Some(author) => author,
        None => {
            return Err(within(until, no_author(client)).await?);
        }
    };
    if let (Change::Undo { author: None, .. }, Command::UndoIntent { target_author, .. }) =
        (&change, &mut command)
    {
        *target_author = author;
    }
    within(until, resolve(client, &change, &mut command)).await??;

    // 5. The same action again, now by what it writes to. Another command can have made one
    // since the first look, so this is done also where the target was known then.
    own.action.target = target(&command);
    own.look(link, output).await?;
    if let Command::DocEdit {
        merge: true,
        base,
        doc,
        ..
    } = &command
    {
        let question = format!(
            "Merge into the document {}{} what was written on the version {}? Where others changed the same text since then, both changes are kept.",
            session::spelled(doc),
            match &own.action.input {
                Some(path) => format!(" ({})", entry::pasted(path)),
                None => String::new(),
            },
            version(&base.base)
        );
        if confirmed(vec![question], until).await? != Some(true) {
            return Err(Failure::needs_confirmation(
                "--merge needs a typed yes on a terminal: nothing was sent",
            )
            .into());
        }
    }

    // 6 to 9. The request, its entry, its receipt, and the end of the entry.
    let key = RequestKey {
        creating_key,
        request_id: random()?,
    };
    let limits = link.client().await?.limits().expect("known since hello");
    let limit = limits.request_bytes.min(request_limit());
    let request = encoded(repo, author, command, limit)?;
    let settled = own.commit(link, output, key, request, own_file(&change));
    let rejected = settled.await?;
    concluded(output, rejected)?;
    Ok(None)
}

/// The command's one request has its result, and nothing that comes now changes the exit
/// code.
pub fn concluded(output: &mut Output<'_>, rejected: Option<Failure>) -> Result<(), End> {
    match rejected {
        Some(rejected) => {
            output.concluded(Outcome::Refused);
            Err(rejected.into())
        }
        None => {
            output.concluded(Outcome::Done);
            Ok(())
        }
    }
}

/// The user's own file that a whole text is from. Standard input cannot be read again.
fn own_file(change: &Change) -> Option<&Path> {
    match change {
        Change::Edit {
            input: Input::Whole(file),
            ..
        } if file.as_path() != Path::new("-") => Some(file),
        _ => None,
    }
}

/// Do the whole work on an entry. Its result is given where that is due, and it is told if
/// the end of the entry may not last. `file` is [`own_file`] for the command's own request.
pub async fn settle(
    link: &mut Link,
    output: &mut Output<'_>,
    work: &mut Work<'_>,
    recovered: bool,
    file: Option<&Path>,
) -> Result<Worked, Stopped> {
    let worked = link
        .work(work, file, |work, heard, beside| {
            give(output, work, heard, beside, recovered, false)
        })
        .await?;
    if let Some(error) = work.unsynced() {
        output.unsynced(error, worked.end != step::End::Removed);
    }
    Ok(worked)
}

/// Give a receipt, and say whether it was written and flushed. What the host answered
/// otherwise is no receipt, and has nothing to flush. `stays`: its entry is not removed.
pub fn give(
    output: &mut Output<'_>,
    work: &Work<'_>,
    heard: &Heard,
    beside: &Beside,
    recovered: bool,
    stays: bool,
) -> bool {
    let Heard::Receipt(receipt, next_base) = heard else {
        return true;
    };
    let settled = Settled {
        entry: work.entry().expect("it was asked about"),
        receipt,
        next_base: next_base.as_ref(),
        record: work.record(),
        beside,
        recovered,
        stays,
    };
    output.settled(settled.object(), &settled.lines())
}

/// A rejected receipt as the command's failure.
pub fn rejected(heard: &Heard) -> Option<Failure> {
    match heard {
        Heard::Receipt(receipt, _) => match &receipt.state {
            wire::ReceiptState::Rejected(rejection) => Some(Failure::rejected(rejection.code)),
            wire::ReceiptState::Committed => None,
        },
        _ => None,
    }
}

/// The requests of a command's own action: the earlier ones, and the one it makes.
pub struct Own<'r> {
    /// The command's one journal, which has the lock of one entry at a time.
    pub journal: Journal<'r>,
    found: &'r Found,
    /// The action.
    pub action: Action,
    /// How it takes those that stay.
    pub stand: Stand,
    waited: Duration,
    /// Those that the user knows of by now.
    handled: Vec<EntryId>,
    /// Those whose result this command gave, of the ones it found.
    given: Vec<EntryId>,
    /// Those that had their three reconnections, and what to say of each.
    unanswered: Vec<(EntryId, End)>,
}

impl<'r> Own<'r> {
    /// Nothing is looked for yet.
    pub fn new(
        root: &'r StateRoot,
        found: &'r Found,
        action: Action,
        new_action: bool,
    ) -> Result<Self, StateError> {
        Ok(Self {
            journal: Journal::open(root)?,
            found,
            action,
            stand: match new_action {
                true => Stand::NewAction,
                false => Stand::Asks,
            },
            waited: Duration::ZERO,
            handled: Vec::new(),
            given: Vec::new(),
            unanswered: Vec::new(),
        })
    }

    /// The place of the first of these that is in the journal still.
    #[cfg(feature = "owner")]
    pub fn first_of(&self, ids: &[EntryId]) -> Result<Option<usize>, StateError> {
        let look = self.journal.look()?.entries;
        let is_there = |id: &EntryId| look.iter().any(|listed| listed.id == *id);
        Ok(ids.iter().position(is_there))
    }

    /// Whether this command gave the result of an entry.
    #[cfg(feature = "owner")]
    pub fn gave(&self, id: EntryId) -> bool {
        self.given.contains(&id)
    }

    /// How long the next lock is waited for.
    fn patience(&self) -> Patience {
        match self.found.until {
            Some(until) => Patience::Until(until.into_std()),
            None => Patience::For(LOCK_WAIT.saturating_sub(self.waited)),
        }
    }

    /// Publish a request of this action, send it, give its receipt, and take the entry out of
    /// the journal. An error leaves it there, if it came so far. `Some`: the host rejected it
    /// for good. `file` is [`own_file`].
    pub async fn commit(
        &mut self,
        link: &mut Link,
        output: &mut Output<'_>,
        key: RequestKey,
        request: Vec<u8>,
        file: Option<&Path>,
    ) -> Result<Option<Failure>, End> {
        let created = SystemTime::now().duration_since(UNIX_EPOCH);
        let created = created.ok().map(|since| since.as_secs());
        let mut work = self.journal.publish(&self.action, key, created, request)?;
        let made = entry::request(work.entry().expect("just made"));
        // It has no name yet. From the next step on it has, and is sent some day.
        self.found.in_time()?;
        let ran = work.run().map(drop);
        // Its name can be there although a step after that failed.
        if work.is_published() {
            output.made(made);
            output.unsettled(true);
        }
        ran?;
        let worked = settle(link, output, &mut work, false, file).await?;
        drop(work);
        self.ended(output, EntryId(key), &worked)
    }

    /// The same for a request of this action that is in the journal already. One that nobody
    /// answered for when this command looked is not asked about again.
    #[cfg(feature = "owner")]
    pub async fn again(
        &mut self,
        link: &mut Link,
        output: &mut Output<'_>,
        id: EntryId,
    ) -> Result<Option<Failure>, End> {
        output.unsettled(true);
        if let Some(at) = self.unanswered.iter().position(|(of, _)| *of == id) {
            return Err(self.unanswered.swap_remove(at).1);
        }
        let mut work = self.journal.work(id, Role::Same, self.patience());
        let worked = settle(link, output, &mut work, true, None).await;
        self.waited += work.waited();
        drop(work);
        let worked = worked?;
        self.ended(output, id, &worked)
    }

    /// The end of a request of this command's own. Its result was given if it has one.
    fn ended(
        &mut self,
        output: &mut Output<'_>,
        id: EntryId,
        worked: &Worked,
    ) -> Result<Option<Failure>, End> {
        if let step::End::Dequeued(_) = worked.end {
            self.given.push(id);
        }
        ended(output, id, worked)
    }

    /// Settle those that are not handled yet, and stop unless the command may go on (S2
    /// §1.8, "Before a write").
    pub async fn look(&mut self, link: &mut Link, output: &mut Output<'_>) -> Result<(), End> {
        let role = |listed: &Listed| {
            let role = self.action.role(listed.head.as_ref()?)?;
            (!self.handled.contains(&listed.id)).then_some((listed.id, role))
        };
        let look = self.journal.look()?;
        let own: Vec<(EntryId, Role)> = look.entries.iter().filter_map(role).collect();
        let except: Vec<_> = own.iter().map(|&(id, _)| id).collect();
        let others = orphaned(&self.journal, self.found, &except)?;
        output.notices(Notices::named(others));
        if own.is_empty() {
            return Ok(());
        }
        let (mut ends, mut left) = (Vec::new(), Vec::new());
        let mut may_settle = false;
        // What ends the look before every entry was worked on.
        let mut stopped = None;
        for (id, role) in own {
            let mut work = self.journal.work(id, role, self.patience());
            let worked = settle(link, output, &mut work, true, None).await;
            self.waited += work.waited();
            let worked = match worked {
                Ok(worked) => worked,
                Err(why) => {
                    stopped = Some((id, why));
                    break;
                }
            };
            match worked.end {
                step::End::Open(Open::NotGiven) => return Err(output.not_given()),
                step::End::Open(open) => {
                    if open == Open::Unanswered {
                        let end = ended(output, id, &worked).err();
                        self.unanswered.extend(end.map(|end| (id, end)));
                    }
                    may_settle |= Failure::may_settle(open, &worked);
                    left.push((id, Failure::open(open, &worked).text));
                }
                step::End::InFlight => left.push((id, "another command works on it".to_owned())),
                // A `grant` to what is revoked. It stays for its own action.
                step::End::Settled(_) => {
                    let heard = worked.heard.as_ref().expect("it has a receipt");
                    if !give(output, &work, heard, &Beside::default(), true, true) {
                        return Err(output.not_given());
                    }
                }
                step::End::Dequeued(_) => self.given.push(id),
                step::End::Gone | step::End::Removed => {}
            }
            self.handled.push(id);
            ends.push(worked.end);
        }
        // A result that was given is what the user has to know first, whatever came after.
        let recovered = After::all(ends.iter().copied(), self.stand) == After::Recovered;
        let mut cause = None;
        if let Some((id, why)) = stopped {
            if !recovered {
                return Err(why.into());
            }
            let why = self.found.why(why);
            left.push((id, why.text.clone()));
            cause = Some(why);
        }
        // What stays is one more thing that the user should know of.
        match orphaned(&self.journal, self.found, &[]) {
            Ok(others) => output.notices(Notices::named(others)),
            Err(error) if !recovered => return Err(error.into()),
            Err(_) => {}
        }
        let left = || {
            let left = left.iter().map(|(id, why)| format!("{id}: {why}"));
            left.collect::<Vec<_>>().join("; ")
        };
        match After::all(ends, self.stand) {
            After::GoOn => Ok(()),
            After::Recovered => {
                let recovered = Failure::recovered(&left());
                Err(match cause {
                    Some(cause) => recovered.instead_of(cause),
                    None => recovered,
                }
                .into())
            }
            After::InFlight => Err(Failure::in_flight(&left()).into()),
            After::NotGiven => Err(output.not_given()),
            After::Confirm => {
                let open = format!(
                    "An earlier request of this action is not settled, so running it again can repeat its effect ({})",
                    left()
                );
                let answer = match output.is_json() {
                    true => None,
                    false => {
                        let question = vec![format!("{open}. Run it all the same?")];
                        confirmed(question, self.found.until).await?
                    }
                };
                match answer {
                    Some(true) => Ok(()),
                    _ => {
                        let resend = match may_settle {
                            true => "`deve request resend` settles it, and ",
                            false => "",
                        };
                        Err(Failure::needs_confirmation(&format!(
                            "{open}. {resend}--new-action runs the command all the same"
                        ))
                        .into())
                    }
                }
            }
        }
    }
}

/// What a command is told of the end of its own request, which has the lock no more.
fn ended(output: &mut Output<'_>, id: EntryId, worked: &Worked) -> Result<Option<Failure>, End> {
    match worked.end {
        step::End::Dequeued(_) => {
            output.unsettled(false);
            Ok(worked.heard.as_ref().and_then(rejected))
        }
        // Another command finished it. The host knows how.
        step::End::Gone => {
            output.unsettled(false);
            Ok(None)
        }
        step::End::InFlight => Err(Failure::in_flight(&id.to_string()).into()),
        step::End::Open(Open::NotGiven) => Err(output.not_given()),
        step::End::Open(open) => {
            let mut failure = Failure::open(open, worked);
            failure.text.push_str(&match Failure::may_settle(open, worked) {
                true => format!(
                    ". The request is in the journal: the same command again settles it, or `deve request resend {id}`"
                ),
                false => format!(". The request is in the journal as {id}"),
            });
            Err(failure.into())
        }
        end => unreachable!("the work on a request of its own came to {end:?}"),
    }
}

/// The entries of this store that nobody works on, for a command that did not look at the
/// journal yet. It makes none.
pub fn open(found: &Found) -> Result<Vec<Listed>, StateError> {
    let root = StateRoot::find(&found.root)?;
    match root.as_ref().map(Journal::find).transpose()?.flatten() {
        Some(journal) => orphaned(&journal, found, &[]),
        None => Ok(Vec::new()),
    }
}

/// The entries of this store that nobody works on, but for `except`. One whose head cannot
/// be read may be of any store.
fn orphaned(
    journal: &Journal<'_>,
    found: &Found,
    except: &[EntryId],
) -> Result<Vec<Listed>, StateError> {
    let mut orphaned = Vec::new();
    for listed in journal.look()?.entries {
        if found.has(listed.head.as_ref())
            && !except.contains(&listed.id)
            && journal.in_flight(listed.id)? == Some(false)
        {
            orphaned.push(listed);
        }
    }
    Ok(orphaned)
}

impl Found {
    /// Whether an entry with this head is of this store, as far as that can be read.
    pub fn has(&self, head: Option<&Head>) -> bool {
        head.is_none_or(|head| {
            head.repo == self.place.repo && head.instance == self.place.instance.0
        })
    }
}

/// Ask on the terminal, under these lines. `None` without one. Nobody can end a wait for a
/// person, so it has a thread of its own, which ends with the process.
pub async fn confirmed(
    question: Vec<String>,
    until: Option<Instant>,
) -> Result<Option<bool>, session::Stopped> {
    let answer = within(until, aside(move || prompt::confirmed(&question))).await?;
    // A terminal that fails gives no answer.
    Ok(answer.unwrap_or(None))
}

async fn aside<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, answer) = oneshot::channel();
    thread::spawn(move || {
        let _ = done.send(job());
    });
    answer.await.expect("the thread sends what it has")
}

/// A new branch. All zeros is the main one's, which nobody draws again.
fn new_branch(mut draw: impl FnMut() -> Result<[u8; 16], Failure>) -> Result<BranchId, Failure> {
    loop {
        let branch = BranchId(draw()?);
        if branch != BranchId::MAIN {
            return Ok(branch);
        }
    }
}

/// The most bytes of a request that this program makes.
pub fn request_limit() -> u32 {
    HostLimits::default().wire.request_bytes
}

pub fn random<const N: usize>() -> Result<[u8; N], Failure> {
    let mut bytes = [0; N];
    getrandom::getrandom(&mut bytes).map_err(Failure::random)?;
    Ok(bytes)
}

/// The text of an input file, or of standard input for `-`. It may be a pipe, which can
/// take for ever.
async fn text_of(input: &Input, until: Option<Instant>) -> Result<String, End> {
    let (Input::Whole(file) | Input::Splices(file)) = input;
    let limit = request_limit();
    let from = file.clone();
    let read = move || -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let from: Box<dyn Read> = match from.as_path() == Path::new("-") {
            true => Box::new(io::stdin()),
            false => Box::new(File::open(from)?),
        };
        from.take(u64::from(limit) + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = within(until, aside(read))
        .await
        .map_err(|_| Failure::deadline())?
        .map_err(|error| Failure::input(file, error.to_string()))?;
    if bytes.len() > limit as usize {
        return Err(Failure::too_large(limit).into());
    }
    let text = String::from_utf8(bytes).map_err(|_| Failure::input(file, "it is not UTF-8"))?;
    Ok(text)
}

/// What an edit sends of its input. It borrows the text, or `scratch`.
fn edited<'a>(
    change: &Change,
    text: Option<&'a str>,
    scratch: &'a mut Scratch,
) -> Result<Option<EditInput<'a>>, Failure> {
    let (Change::Edit { input, .. }, Some(text)) = (change, text) else {
        return Ok(None);
    };
    Ok(Some(match input {
        Input::Whole(_) => EditInput::Whole(text),
        Input::Splices(file) => {
            let read =
                splices(text, scratch).ok_or_else(|| Failure::input(file, "it is no JSON"))?;
            read.map_err(|error| match error {
                // They are splices, and break the rule of their order (S1 §5).
                wire::Error::SplicesOutOfOrder(at) => {
                    Failure::field(FieldError::SplicesOutOfOrder(at.index as usize))
                }
                error => Failure::input(file, spliced(&error)),
            })?
        }
    }))
}

/// The canonical request, within what the host takes of one: it could never be sent
/// otherwise, and would stay.
fn encoded(
    repo: RepoId,
    author: ActorId,
    command: Command<'_>,
    limit: u32,
) -> Result<Vec<u8>, Failure> {
    let request = RequestV1::command(repo, author, command).ok();
    let fits = |request: &RequestV1<'_>| request.encoded_len() <= u64::from(limit);
    match request.filter(fits) {
        Some(request) => Ok(request.encode()),
        None => Err(Failure::too_large(limit)),
    }
}

/// Why a JSON value is no array of splices.
fn spliced(error: &wire::Error<'_>) -> String {
    match error {
        wire::Error::InvalidParams(detail) => {
            format!("{} is wrong: {:?}", detail.field, detail.rule)
        }
        error => error.to_string(),
    }
}

/// The ID that a user gave, or that a path has by definition. `None`: only the host knows.
fn known(node: &Node) -> Option<NodeId> {
    match node {
        Node::Id(id) => Some(*id),
        Node::Path(root, names) if names.is_empty() => Some(read::top(root)),
        Node::Path(..) => None,
    }
}

/// The directory of a create, as far as its arguments say it.
fn known_parent(place: &New) -> Option<NodeId> {
    match place {
        New::Path(names) if names.len() == 1 => Some(NodeId::ROOT),
        New::Path(_) => None,
        New::In(parent, _) => Some(*parent),
    }
}

/// Whether the arguments alone say what the command writes to.
fn has_target(change: &Change) -> bool {
    match change {
        Change::Create { place, .. } => known_parent(place).is_some(),
        Change::Edit { node, .. } | Change::Tree { node, .. } => known(node).is_some(),
        _ => true,
    }
}

/// The command as far as its arguments say it. The rest is completed by [`resolve`].
fn drafted<'a>(
    change: &'a Change,
    input: Option<EditInput<'a>>,
    intent: IntentId,
) -> Result<Command<'a>, Failure> {
    let base = CommandBase {
        branch: BranchId::MAIN,
        base: Frontier::root(),
        intent,
    };
    Ok(match change {
        Change::Create { kind, place, .. } => {
            let parent = known_parent(place).unwrap_or(TO_RESOLVE);
            let name = match place {
                New::Path(names) => names.last().expect("at least one name"),
                New::In(_, name) => name,
            };
            match kind {
                NodeKind::Doc => Command::DocCreate { parent, base, name },
                NodeKind::Dir => Command::DirCreate { parent, base, name },
            }
        }
        Change::Edit { node, merge, .. } => Command::DocEdit {
            doc: known(node).unwrap_or(TO_RESOLVE),
            base,
            merge: *merge,
            input: input.expect("an edit has one"),
        },
        Change::Tree { node, act, .. } => {
            let node = known(node).unwrap_or(TO_RESOLVE);
            match act {
                Act::Rename(name) => Command::TreeRename { node, base, name },
                Act::Move(to) => Command::TreeMove {
                    node,
                    base,
                    dst: known(to).unwrap_or(TO_RESOLVE),
                },
                Act::Delete => Command::TreeDelete { node, base },
                Act::Restore(to) => Command::TreeRestore {
                    node,
                    base,
                    dst: known(to).unwrap_or(TO_RESOLVE),
                },
            }
        }
        Change::Anchor { name, message, .. } => Command::AnchorCreate {
            base,
            name,
            message,
        },
        Change::Undo { intent, author, .. } => Command::UndoIntent {
            base,
            // Without one it is the session's, which is not known yet.
            target_author: author.unwrap_or(ActorId([0; 32])),
            target_intent: *intent,
        },
        Change::Redo { ops, .. } => Command::RedoOps {
            base,
            targets: ops.clone(),
        },
        Change::Point { name, expected, to } => Command::BranchAliasPut {
            name,
            expected: *expected,
            to: match to {
                Some(to) => *to,
                None => new_branch(random)?,
            },
            intent,
        },
        Change::Unpoint { name, expected } => Command::BranchAliasRemove {
            name,
            expected: *expected,
            intent,
        },
    })
}

/// What a command writes to.
fn target(command: &Command<'_>) -> Option<Target> {
    let (kind, node) = match command {
        Command::DocCreate { parent, .. } | Command::DirCreate { parent, .. } => {
            (TargetKind::Parent, parent)
        }
        Command::DocEdit { doc, .. } => (TargetKind::Document, doc),
        Command::TreeRename { node, .. }
        | Command::TreeMove { node, .. }
        | Command::TreeDelete { node, .. }
        | Command::TreeRestore { node, .. } => (TargetKind::Node, node),
        Command::BranchAliasPut { name, .. } | Command::BranchAliasRemove { name, .. } => {
            return Some(Target {
                kind: TargetKind::Alias,
                id: name.as_bytes().to_vec(),
            });
        }
        Command::AnchorCreate { .. } | Command::UndoIntent { .. } | Command::RedoOps { .. } => {
            return None;
        }
    };
    Some(Target {
        kind,
        id: node.0.to_vec(),
    })
}

/// How the user named what the command writes to, or the argument that names the action
/// (O7).
fn named(change: &Change) -> Option<String> {
    let path = |node: &Node| match node {
        Node::Path(root, names) => Some(entry::spelling(*root == TreeRoot::Trash, names)),
        Node::Id(_) => None,
    };
    match change {
        Change::Create {
            place: New::Path(names),
            ..
        } => Some(entry::spelling(false, names)),
        Change::Edit { node, .. } | Change::Tree { node, .. } => path(node),
        Change::Anchor { name, .. } => Some(name.clone()),
        Change::Undo { intent, .. } => Some(session::spelled(intent)),
        Change::Redo { ops, .. } => {
            let ops: Vec<_> = ops.iter().map(|op| session::spelled(op)).collect();
            Some(ops.join(","))
        }
        Change::Create { .. } | Change::Point { .. } | Change::Unpoint { .. } => None,
    }
}

/// Complete the command with what only the host knows: the branch, the IDs of what was
/// named by a path, and the base (P7, "The bases").
async fn resolve(
    client: &mut Client,
    change: &Change,
    command: &mut Command<'_>,
) -> Result<(), End> {
    match (change, command) {
        (
            Change::Create { branch, place, .. },
            Command::DocCreate { parent, base, .. } | Command::DirCreate { parent, base, .. },
        ) => {
            base.branch = session::branch(client, branch).await?;
            let directory = match place {
                New::Path(names) => Node::Path(TreeRoot::Root, names[..names.len() - 1].to_vec()),
                New::In(parent, _) => Node::Id(*parent),
            };
            let mut tip = At::Tip.into();
            let (id, version) = directory_at(client, base.branch, &mut tip, &directory).await?;
            *parent = id;
            base.base = session::heads(client, &version).await?;
        }
        (
            Change::Edit {
                branch,
                node,
                base: at,
                ..
            },
            Command::DocEdit { doc, base, .. },
        ) => {
            base.branch = session::branch(client, branch).await?;
            let start = Start::of(client, at).await?;
            let (id, mut start) = read::document(client, base.branch, start, node).await?;
            *doc = id;
            base.base = match (at, start.fixed.take()) {
                (Version::Heads(heads), _) => heads.clone(),
                (_, Some(version)) => session::heads(client, &version).await?,
                (_, None) => {
                    let version = read::text_version(client, base.branch, &mut start, id).await?;
                    session::heads(client, &version).await?
                }
            };
        }
        (
            Change::Tree {
                branch,
                node,
                base: at,
                act,
            },
            command,
        ) => {
            let branch = session::branch(client, branch).await?;
            let mut start = Start::of(client, at.as_ref().unwrap_or(&Version::Tip)).await?;
            let (id, _, version) = session::node(client, branch, &mut start, node).await?;
            let to = match act {
                Act::Move(to) | Act::Restore(to) => Some(match known(to) {
                    Some(id) => id,
                    // At the source's cut (S2 §7), also where something is newer by now.
                    None => {
                        let mut same = session::again(&version).into();
                        directory_at(client, branch, &mut same, to).await?.0
                    }
                }),
                Act::Rename(_) | Act::Delete => None,
            };
            let heads = match at {
                Some(Version::Heads(heads)) => heads.clone(),
                _ => session::heads(client, &version).await?,
            };
            let (at, base) = match command {
                Command::TreeRename { node, base, .. } | Command::TreeDelete { node, base } => {
                    (node, base)
                }
                Command::TreeMove { node, base, dst }
                | Command::TreeRestore { node, base, dst } => {
                    *dst = to.expect("it has a destination");
                    (node, base)
                }
                other => unreachable!("{} is not of the tree", other.method()),
            };
            *at = id;
            base.branch = branch;
            base.base = heads;
        }
        (
            Change::Anchor {
                branch, base: at, ..
            }
            | Change::Undo {
                branch, base: at, ..
            }
            | Change::Redo {
                branch, base: at, ..
            },
            Command::AnchorCreate { base, .. }
            | Command::UndoIntent { base, .. }
            | Command::RedoOps { base, .. },
        ) => {
            base.branch = session::branch(client, branch).await?;
            base.base = match at {
                Some(Version::Heads(heads)) => heads.clone(),
                at => {
                    let mut start = Start::of(client, at.as_ref().unwrap_or(&Version::Tip)).await?;
                    let all = &wire::Scope::Repository;
                    let version = read::whole(client, base.branch, &mut start, all).await?;
                    session::heads(client, &version).await?
                }
            };
        }
        // An alias is a name on this host: it has no branch and no base.
        (Change::Point { .. } | Change::Unpoint { .. }, _) => {}
        (_, command) => unreachable!("{} was drafted from another change", command.method()),
    }
    Ok(())
}

/// A directory, and the version at which it was looked up.
async fn directory_at(
    client: &mut Client,
    branch: BranchId,
    start: &mut Start<'_>,
    node: &Node,
) -> Result<(NodeId, wire::Version), End> {
    let (id, kind, version) = session::node(client, branch, start, node).await?;
    match kind {
        Some(NodeKind::Doc) => Err(Failure::not_a_directory().into()),
        _ => Ok((id, version)),
    }
}

/// Why this session can make no command.
async fn no_author(client: &mut Client) -> End {
    match client.call(&Call::RepoStatus(Empty {})).await {
        Ok(Response::Result(Reply::RepoStatus(status))) => match status.state {
            wire::RepoState::Uninitialized => Failure::not_initialized().into(),
            wire::RepoState::Initialized => Failure::no_author().into(),
        },
        Ok(other) => session::unexpected(other).into(),
        Err(failure) => CallError::from(failure).into(),
    }
}

/// A version for a question: its fingerprint, which no other has, and the first of its
/// heads.
pub(super) fn version(heads: &Frontier) -> String {
    const SHOWN: usize = 4;
    let shown: Vec<_> = heads
        .iter()
        .take(SHOWN)
        .map(|op| session::spelled(op))
        .collect();
    let more = match heads.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    let fingerprint = fingerprint(heads.len() as u32, heads.iter());
    format!(
        "{} (heads:{}{more})",
        entry::hex(&fingerprint),
        shown.join(",")
    )
}

/// A restored copy can have a different instance name. Look at every
/// entry of the pinned repository, even one being settled elsewhere.
/// No request is claimed or acknowledged here.
pub(super) fn folder_requests(found: &Found) -> Result<Vec<EntryId>, StateError> {
    let root = StateRoot::find(&found.root)?;
    let Some(journal) = root.as_ref().map(Journal::find).transpose()?.flatten() else {
        return Ok(vec![]);
    };
    Ok(journal
        .look()?
        .entries
        .into_iter()
        .filter(|entry| {
            entry
                .head
                .as_ref()
                .is_none_or(|head| head.repo == found.place.repo)
        })
        .map(|entry| entry.id)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_model::OpId;

    /// What is known of a node is apart from its ID: every ID is a user's to give.
    #[test]
    fn an_id_is_known_whatever_it_is_and_a_path_is_not() {
        assert!(!TO_RESOLVE.is_reserved(), "it breaks no bound");
        let path = |names: &[&str]| {
            let names = names.iter().map(|&name| name.to_owned()).collect();
            Node::Path(TreeRoot::Root, names)
        };
        assert_eq!(known(&path(&["a"])), None);
        assert_eq!(known(&path(&[])), Some(NodeId::ROOT));
        assert_eq!(known(&Node::Id(TO_RESOLVE)), Some(TO_RESOLVE));
        let edits = |node| Change::Tree {
            branch: session::Branch::Id(BranchId::MAIN),
            node,
            base: None,
            act: Act::Delete,
        };
        assert!(has_target(&edits(Node::Id(TO_RESOLVE))));
        assert!(!has_target(&edits(path(&["a"]))));
    }

    /// Two versions with the same first heads are told apart, and the text stays short.
    #[test]
    fn a_question_names_one_version_and_no_other() {
        let of = |last: u8| version(&[1, 2, 3, 4, last].map(|n| OpId([n; 32])).into());
        assert_ne!(of(5), of(6));
        for text in [of(5), of(6)] {
            assert!(text.contains(&"01".repeat(32)), "{text}");
            assert!(!text.contains(&"05".repeat(32)) && !text.contains(&"06".repeat(32)));
            assert!(text.contains("1 more"), "{text}");
        }
    }

    #[test]
    fn a_new_branch_is_never_the_main_one() {
        let mut drawn = [[0; 16], [0; 16], [7; 16], [8; 16]].into_iter();
        let branch = new_branch(|| Ok(drawn.next().unwrap())).unwrap();
        assert_eq!(branch, BranchId([7; 16]));
        assert_eq!(drawn.len(), 1, "one draw is enough");
    }
}
