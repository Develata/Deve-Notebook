//! The transition function of the journal, in every order of steps (S2 §1.11; D101).
//!
//! The function is the product's own, [`State::next`], and so is what a command does
//! after its look ([`After`]) and which entries it looks at ([`Action::role`]). Here are
//! only their surroundings: the names in the two directories, the lock, the host, and
//! what the user was told. Every order of steps of up to four processes at one request is
//! tried, with, between any two steps:
//!
//! - a kill of any process;
//! - a lost connection, and a message that is handled after its sender lost it or died;
//! - each judgment of the host, a refusal that it does not record included;
//! - a reader who is gone;
//! - a restore of the store to before the request, to its claim, or to its effect before a
//!   revocation. It stops the host, so that no message survives it;
//! - a power loss, after which each name has any value it had since the directory's last
//!   fsync. A file is whole once it was fsynced before its name;
//! - a damaged file;
//! - a move of the store to another path, and back;
//! - another device key of the host, and the old one again. It stops the host. The request is
//!   then a command, which only a session under the host's own key can send;
//! - another author of the host's sessions than the request's, and the old one again. It stops
//!   nothing, and a session keeps the author it was opened with. So a message that was sent
//!   before is judged after it as any other.
//!
//! In every state:
//!
//! - `repeat`: no re-run makes a second request although the first has, or can still get,
//!   an effect in this history that the user was not told of;
//! - `late`: the first does not take effect after a second was made, unless the user knew;
//! - `lost`: a request that was sent has its entry until its result was given;
//! - `material`: a rejection or a conflict is told only when no power loss can take its
//!   own record any more, also if the store was restored since. A rejection after a restore
//!   is another judgment, whose record has a name of its own. Nothing here removes a
//!   record, so it is there from then on;
//! - `wrong`: what is told is what the host has;
//! - `dropped`: a request that was given up because the host did not know it, and had another
//!   key, never takes effect, also when its key comes back. Where only the author was another
//!   one, it still can (D145): that is excuse 2;
//! - `escaped`: a device gets no rights from a grant whose entry was there when a
//!   revocation of the device said that nothing was left.
//!
//! And from every state at rest, undisturbed commands remove the entry and tell the truth.
//!
//! What is excused, each because no order of steps could do better:
//!
//! 1. At rest, the truth about a damaged entry: it can only be abandoned.
//! 2. An abandoned request counts as told in `repeat` and `late`: abandoning withdraws
//!    nothing, and says so.
//! 3. `wrong`, when the store was restored after the command had this answer. Only the
//!    truth of the answer: the record of it is still asked for, and so is the entry.
//! 4. `escaped`, when the store was restored since: it can take back the revocation too.
//! 5. A re-run at another store path finds nothing there, as S2 §1.8 has it ("The limits").
//! 6. `material`, when the record was damaged after it was made.
//!
//! It is exhaustive for these processes and budgets, and says nothing of others.
//!
//! What produces the events of [`State::next`] is no part of this: that a file is read, sent
//! and written as the event says is for the tests of the work, and what two commands do that
//! look at the journal in the same moment is a limit (S2 §1.8).
use super::super::{
    Action, GRANT, Head, REVOKE_DEVICE, TargetKind,
    fixtures::{entry, signed, target},
    step::{After, Answer, End, Event, Role, Stand, State, Step, Unsendable},
};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// What a command does after its work on the entry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Then {
    /// Nothing more.
    Ends,
    /// If it goes on, it makes a request of its own, with the same effect.
    Writes,
    /// If it goes on, it revokes what is granted at its cut. Then its final check asks
    /// about the entry again, and reads what is live. This order is S2 §6.2's, and by
    /// hand: the command that does it is part 6 of P7.
    Revokes(StandTag),
}

/// [`Stand`], for a hash.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum StandTag {
    Asks,
    NewAction,
    Resumed,
}

type Kind = (Role, Then);
const MAKER: Kind = (Role::Maker, Then::Ends);
const RERUN: Kind = (Role::Same, Then::Writes);
/// The seam's `status` (P7, "The pieces").
const ASKS: Kind = (Role::SameAsks, Then::Ends);
const RESEND: Kind = (Role::Resend, Then::Ends);
const LIST: Kind = (Role::List, Then::Ends);
const ABANDON: Kind = (Role::Abandon, Then::Ends);
const REVOKE: Kind = (Role::Revocation, Then::Revokes(StandTag::Asks));
/// The same with `--new-action`.
const FORCE: Kind = (Role::Revocation, Then::Revokes(StandTag::NewAction));
/// A `--batch` run at a cut that is older than the grant.
const RESUME: Kind = (Role::Revocation, Then::Revokes(StandTag::Resumed));

/// An entry's own action (S2 §1.8). A result counts as told when one of these gave it.
const OWN: [Role; 4] = [Role::Maker, Role::Same, Role::SameAsks, Role::Abandon];

/// What the host has of the request.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Host {
    Nothing,
    Claim,
    Committed { revoked: bool },
    Rejected,
    Conflict,
}

const LIVE: Host = Host::Committed { revoked: false };

impl Host {
    fn answer(self) -> Answer {
        match self {
            Self::Nothing => Answer::Unknown,
            Self::Claim => Answer::Waiting,
            Self::Committed { .. } => Answer::Committed,
            Self::Rejected => Answer::Rejected,
            Self::Conflict => Answer::Conflict,
        }
    }

    /// Every judgment of a request that arrives. `refused`: it is a command, and the session
    /// that brings it has not its key or not its author.
    fn judgments(self, refused: bool) -> &'static [Self] {
        match self {
            Self::Nothing if refused => &[Self::Nothing],
            // The last is a refusal that is not recorded.
            Self::Nothing => &[LIVE, Self::Rejected, Self::Claim, Self::Nothing],
            Self::Claim => &[LIVE, Self::Rejected, Self::Claim],
            Self::Committed { revoked: false } => &[LIVE],
            Self::Committed { revoked: true } => &[Self::Committed { revoked: true }],
            Self::Rejected => &[Self::Rejected],
            Self::Conflict => &[Self::Conflict],
        }
    }

    fn committed(self) -> bool {
        matches!(self, Self::Committed { .. })
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Told {
    Nothing,
    Result(Answer),
    Abandoned,
    /// Given up without an effect, and for good: the host did not know it, and had another
    /// key.
    Dropped,
}

/// What a name leads to.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum File {
    Absent,
    Whole,
    Damaged,
}

/// A name now, and all that a power loss could make of it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Name {
    now: File,
    may: [bool; 3],
}

impl Name {
    fn durable(now: File) -> Self {
        let mut may = [false; 3];
        may[now as usize] = true;
        Self { now, may }
    }

    fn set(&mut self, now: File) {
        self.now = now;
        self.may[now as usize] = true;
    }

    fn sync(&mut self) {
        *self = Self::durable(self.now);
    }

    fn after_power_loss(self) -> impl Iterator<Item = File> {
        let files = [File::Absent, File::Whole, File::Damaged];
        files
            .into_iter()
            .filter(move |&file| self.may[file as usize])
    }

    fn damage(&mut self) {
        self.now = File::Damaged;
        self.may = [self.may[0], false, true];
    }
}

/// The entry in `journal/`, and the records in `rejected/`: of a conflict, and of a
/// rejection in each history of the store. A history is known by the restores that are left
/// in it.
const ENTRY: usize = 0;
const CONFLICT: usize = 1;
const REJECTION: usize = 2;
const NAMES: usize = REJECTION + 3;

/// The record that this answer needs, if the host gave it in this history.
fn record(answer: Answer, history: u8) -> Option<usize> {
    match answer {
        Answer::Rejected => Some(REJECTION + usize::from(history)),
        Answer::Conflict => Some(CONFLICT),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum At {
    /// The place is empty, or its process ended or was killed.
    Gone,
    /// In the work on the entry.
    Work {
        state: State,
        /// It has the entry's lock.
        locks: bool,
        /// It sent the entry, and waits for the answer.
        waits: bool,
        /// The history of the store in which it had its answer. 0 if it has none.
        history: u8,
        /// It gives up what the host said it does not know.
        unknown: bool,
        /// In the final check: whether there had been an entry when that began.
        check: Option<bool>,
    },
    Cut,
    /// Its cut holds the grant.
    Commit(bool),
    Read {
        existed: bool,
        named: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Process {
    kind: Kind,
    at: At,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Budget {
    restores: u8,
    losses: u8,
    damages: u8,
    moves: u8,
    keys: u8,
    authors: u8,
}

/// Whose the host's sessions are.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Author {
    /// The request's, and never anybody else's.
    Own,
    /// Not the request's. There can be a session from before.
    Other,
    /// The request's again. There can be a session from between.
    OwnAgain,
}

const fn budget(restores: u8, losses: u8, damages: u8) -> Budget {
    Budget {
        restores,
        losses,
        damages,
        moves: 0,
        keys: 0,
        authors: 0,
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct World {
    host: Host,
    /// It had a claim at some time, so a backup can have it.
    claimed: bool,
    /// The entry had its name at some time, and its bytes were sent.
    made: bool,
    sent: bool,
    told: Told,
    /// Another request with the same effect was made in this history.
    second: bool,
    /// A revocation said that nothing of the device is left.
    clean: bool,
    names: [Name; NAMES],
    hurt: bool,
    /// The store is at another path than the entry's.
    away: bool,
    /// The host has another key than the one the request was made under.
    foreign: bool,
    /// The author that a session gets which is opened now.
    author: Author,
    budget: Budget,
    /// The messages of each process that are under way.
    net: [u8; 4],
    processes: [Process; 4],
}

type Skip = fn(State) -> bool;

/// What a command does wrong that is no step left out of [`State::next`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Wrong {
    Nothing,
    /// The final check of a revocation takes a missing entry for one that stays away,
    /// without an fsync of `journal/`.
    TrustsAbsence,
    /// The record of an answer from before a restore is not fsynced any more.
    ForgetsTheOld,
    /// Any record of a rejection is taken for its own.
    TakesAnyRecord,
    /// What the host does not know is given up whatever key the host has.
    DropsTheUnknown,
    /// Or it is never given up, as before D116.
    KeepsTheStranded,
    /// A request that was given up because of its author is said never to take effect.
    PromisesTheUnbound,
    /// Or it is never given up, as before D128.
    KeepsTheUnbound,
}

/// The first state found from which a step breaks this promise.
type Broken = HashMap<&'static str, World>;

/// The commands' looks, by the product's own rule, and the steps to leave out.
struct Model {
    heads: [Head; 2],
    skip: Skip,
    wrong: Wrong,
}

impl Model {
    fn new(skip: Skip) -> Self {
        let grant = |instance: &[u8]| Head {
            method: GRANT.to_owned(),
            target: Some(target(TargetKind::Grantee, 8)),
            input: None,
            instance: instance.to_vec(),
            ..entry(1, signed()).head
        };
        Self {
            heads: [grant(b"/store"), grant(b"/moved")],
            skip,
            wrong: Wrong::Nothing,
        }
    }

    /// The role that a command has at the entry when its store is at this path.
    fn role(&self, kind: Kind, away: bool) -> Option<Role> {
        let here = &self.heads[usize::from(away)];
        let mut action = Action {
            repo: here.repo,
            instance: here.instance.clone(),
            method: here.method.clone(),
            target: here.target.clone(),
            input: None,
        };
        match kind.1 {
            Then::Ends => return Some(kind.0),
            Then::Writes => {}
            Then::Revokes(_) => {
                action.method = REVOKE_DEVICE.to_owned();
                action.target = Some(target(TargetKind::Device, 8));
            }
        }
        let role = action.role(&self.heads[0]);
        assert!(role.is_none() || role == Some(kind.0));
        role
    }

    /// The product's transition, but for the steps that a wrong variant leaves out.
    fn next(&self, mut state: State, event: Event) -> State {
        state = state.next(event);
        while (self.skip)(state) {
            state = state.next(Event::Done);
        }
        state
    }

    fn start(&self, kind: Kind) -> Process {
        Process {
            kind,
            at: At::Work {
                state: State::new(kind.0).with_reconnections(1),
                locks: kind.0 == Role::Maker,
                waits: false,
                history: 0,
                unknown: false,
                check: None,
            },
        }
    }
}

fn explore(model: &Model, kinds: &[Kind], host: Host, budget: Budget) -> Explored {
    let gone = Process {
        kind: MAKER,
        at: At::Gone,
    };
    let mut first = World {
        host,
        claimed: false,
        made: false,
        sent: false,
        told: Told::Nothing,
        second: false,
        clean: false,
        names: [Name::durable(File::Absent); NAMES],
        hurt: false,
        away: false,
        foreign: false,
        author: Author::Own,
        budget,
        net: [0; 4],
        processes: [gone; 4],
    };
    for (place, &kind) in first.processes.iter_mut().zip(kinds) {
        *place = model.start(kind);
    }
    let mut explored = Explored::default();
    let (mut seen, mut todo) = (HashSet::from([first]), VecDeque::from([first]));
    while let Some(world) = todo.pop_front() {
        for next in world.successors(model, &mut explored.broken) {
            if seen.insert(next) {
                todo.push_back(next);
            }
        }
        // It ends by itself, since the states are finite. This only bounds a mistake.
        assert!(seen.len() < 3_000_000, "too many states: {kinds:?}");
    }
    explored.states = seen.len();
    let rests: HashSet<_> = seen.iter().filter_map(World::at_rest).collect();
    for rest in rests {
        explored.rests += 1;
        // Every session is a new one then.
        let refused = rest.foreign || rest.author == Author::Other;
        for &judgment in rest.host.judgments(refused) {
            if (judgment != Host::Nothing || refused)
                && let Err(end) = rest.settles(model, kinds, judgment)
            {
                explored.broken.entry("stuck").or_insert(end);
            }
        }
    }
    explored
}

#[derive(Default)]
struct Explored {
    states: usize,
    rests: usize,
    broken: Broken,
}

impl Explored {
    fn broken(&self) -> BTreeSet<&'static str> {
        self.broken.keys().copied().collect()
    }
}

impl World {
    fn successors(&self, model: &Model, broken: &mut Broken) -> Vec<World> {
        let mut out = Vec::new();
        self.surroundings(model, broken, &mut out);
        for i in 0..4 {
            if self.net[i] > 0 {
                // Whatever the author is now: the message may be of a session from before.
                for &judgment in self.host.judgments(self.foreign) {
                    self.arrives(model, i, judgment, broken, &mut out);
                }
            }
            if self.processes[i].at != At::Gone {
                let mut killed = *self;
                killed.processes[i].at = At::Gone;
                out.push(killed);
                self.acts(model, i, broken, &mut out);
            }
        }
        for next in &out {
            for promise in self.breaks(next) {
                broken.entry(promise).or_insert(*self);
            }
        }
        out
    }

    /// The promises that the step from here to `next` breaks.
    fn breaks(&self, next: &World) -> impl Iterator<Item = &'static str> {
        let knew = matches!(next.told, Told::Result(Answer::Committed) | Told::Abandoned);
        let dropped = next.told == Told::Dropped;
        let gone = next.names[ENTRY].now == File::Absent;
        let takes_effect = next.host.committed() && !self.host.committed();
        [
            ("late", takes_effect && next.second && !knew),
            ("dropped", takes_effect && dropped),
            ("lost", gone && next.sent && next.told == Told::Nothing),
            (
                "escaped",
                next.host == LIVE && self.host != LIVE && next.clean,
            ),
        ]
        .into_iter()
        .filter_map(|(promise, broken)| broken.then_some(promise))
    }

    /// A restore, a power loss, a damaged file, a move of the store.
    fn surroundings(&self, model: &Model, broken: &mut Broken, out: &mut Vec<World>) {
        if self.budget.restores > 0 && self.sent {
            let mut next = *self;
            next.budget.restores -= 1;
            (next.second, next.clean, next.net) = (false, false, [0; 4]);
            for i in 0..4 {
                next.loses_the_connection(model, i, broken);
            }
            // Whether it had a claim matters only to the next restore.
            next.claimed &= next.budget.restores > 0;
            next.host = Host::Nothing;
            out.push(next);
            if self.host.committed() {
                next.host = LIVE;
                out.push(next);
            }
            if self.claimed {
                next.host = Host::Claim;
                out.push(next);
            }
        }
        if self.budget.losses > 0 {
            let mut next = *self;
            next.budget.losses -= 1;
            next.net = [0; 4];
            next.stop_all();
            let mut left = vec![next];
            for (n, name) in self.names.iter().enumerate() {
                let with = |file| {
                    left.iter().map(move |world| {
                        let mut world = *world;
                        world.names[n] = Name::durable(file);
                        world
                    })
                };
                left = name.after_power_loss().flat_map(with).collect();
            }
            out.extend(left);
        }
        if self.budget.damages > 0 {
            for name in 0..NAMES {
                if self.names[name].now == File::Whole {
                    let mut next = *self;
                    next.budget.damages -= 1;
                    next.names[name].damage();
                    next.hurt |= name == ENTRY;
                    out.push(next);
                }
            }
        }
        if self.budget.moves > 0 {
            let mut next = *self;
            next.budget.moves -= 1;
            next.away = !self.away;
            next.net = [0; 4];
            next.stop_all();
            out.push(next);
        }
        if self.budget.keys > 0 {
            let mut next = *self;
            next.budget.keys -= 1;
            next.foreign = !self.foreign;
            next.net = [0; 4];
            for i in 0..4 {
                next.loses_the_connection(model, i, broken);
            }
            out.push(next);
        }
        if self.budget.authors > 0 {
            let mut next = *self;
            next.budget.authors -= 1;
            next.author = match self.author {
                Author::Own | Author::OwnAgain => Author::Other,
                Author::Other => Author::OwnAgain,
            };
            out.push(next);
        }
    }

    /// What the host says of the request when it is asked, in a session that is opened now
    /// and then in one that may be there from before.
    fn answers(&self, model: &Model) -> Vec<Answer> {
        let answer = self.host.answer();
        if answer != Answer::Unknown {
            return vec![answer];
        }
        let stranded = match model.wrong {
            Wrong::DropsTheUnknown => true,
            Wrong::KeepsTheStranded => false,
            _ => self.foreign,
        };
        if stranded {
            return vec![Answer::Stranded];
        }
        let unbound = match model.wrong {
            Wrong::KeepsTheUnbound => Answer::Unknown,
            _ => Answer::Unbound,
        };
        match self.author {
            Author::Own => vec![Answer::Unknown],
            Author::Other => vec![unbound, Answer::Unknown],
            Author::OwnAgain => vec![Answer::Unknown, unbound],
        }
    }

    /// End every process but those that did nothing yet, which may as well start later.
    fn stop_all(&mut self) {
        for process in &mut self.processes {
            let begun = !matches!(process.at, At::Work { state, check: None, .. }
                if matches!(state.step(), Step::Link | Step::Open));
            if begun {
                process.at = At::Gone;
            }
        }
    }

    /// A message of process `i` arrives. The first successor is the undisturbed one.
    fn arrives(
        &self,
        model: &Model,
        i: usize,
        judgment: Host,
        broken: &mut Broken,
        out: &mut Vec<World>,
    ) {
        let mut next = *self;
        next.net[i] -= 1;
        next.host = judgment;
        next.claimed |= judgment == Host::Claim && self.budget.restores > 0;
        if let At::Work {
            waits: true, locks, ..
        } = next.processes[i].at
        {
            let answer = match judgment {
                Host::Nothing => Answer::Refused,
                _ => judgment.answer(),
            };
            let mut answered = next;
            answered.moves_on(model, i, Event::Host(answer), locks, broken);
            out.push(answered);
            next.moves_on(model, i, Event::Lost, locks, broken);
        }
        out.push(next);
    }

    /// What process `i` can do now. The first successor is the undisturbed one.
    fn acts(&self, model: &Model, i: usize, broken: &mut Broken, out: &mut Vec<World>) {
        let mut next = *self;
        let process = self.processes[i];
        match process.at {
            At::Gone => {}
            At::Work {
                state,
                locks,
                waits,
                history,
                unknown,
                check,
            } => {
                let old = history != self.budget.restores;
                if let Step::Give(answer) = state.step() {
                    if answer != self.host.answer() && !old {
                        broken.entry("wrong").or_insert(*self);
                    }
                    let lasts = |name: usize| !self.names[name].may[File::Absent as usize];
                    if !record(answer, history).is_none_or(lasts) {
                        broken.entry("material").or_insert(*self);
                    }
                }
                let mut to = |next: &World, event, locks| {
                    let mut next = *next;
                    next.moves_on(model, i, event, locks, broken);
                    out.push(next);
                };
                let entry = self.names[ENTRY].now;
                let held =
                    self.processes.iter().enumerate().any(|(j, other)| {
                        j != i && matches!(other.at, At::Work { locks: true, .. })
                    });
                match state.step() {
                    // The message may still be on its way when the connection is lost.
                    _ if waits => to(&next, Event::Lost, locks),
                    // The entry is one of the store's first path.
                    Step::Link if self.away => {}
                    Step::Link => {
                        next.names[ENTRY].set(File::Whole);
                        next.made = true;
                        to(&next, Event::Done, locks);
                    }
                    Step::Open => match model.role(process.kind, self.away) {
                        None => {
                            next.processes[i].at = match process.kind.1 {
                                Then::Revokes(_) => At::Cut,
                                // Excuse 5.
                                _ => At::Gone,
                            };
                            out.push(next);
                        }
                        Some(_) if entry == File::Absent => to(&next, Event::Absent, locks),
                        Some(_) => {
                            to(&next, Event::Done, locks);
                            // Or something else than a file has the name.
                            if entry == File::Damaged && !held {
                                to(&next, Event::Unsendable(Unsendable::Corrupt), locks);
                            }
                        }
                    },
                    // Whoever waits is refused only when its time is up.
                    Step::TryLock | Step::WaitLock if held => to(&next, Event::Held, false),
                    Step::TryLock | Step::WaitLock => to(&next, Event::Done, true),
                    Step::CheckName if entry == File::Absent => to(&next, Event::Absent, locks),
                    Step::CheckName => to(&next, Event::Done, locks),
                    Step::Sync | Step::SyncGone(_) => {
                        next.names[ENTRY].sync();
                        // Said only now: until then a power loss could bring it back.
                        if unknown {
                            next.told = Told::Dropped;
                        }
                        to(&next, Event::Done, locks);
                    }
                    Step::Check if entry == File::Damaged => {
                        to(&next, Event::Unsendable(Unsendable::Corrupt), locks);
                    }
                    Step::Check => to(&next, Event::Done, locks),
                    Step::Ask if self.away => {
                        to(&next, Event::Unsendable(Unsendable::Instance), locks);
                    }
                    Step::Ask => {
                        for answer in self.answers(model) {
                            to(&next, Event::Host(answer), locks);
                        }
                        to(&next, Event::Lost, locks);
                    }
                    Step::Send => {
                        next.sent = true;
                        next.net[i] += 1;
                        next.processes[i].at = At::Work {
                            state,
                            locks,
                            waits: true,
                            history,
                            unknown,
                            check,
                        };
                        out.push(next);
                    }
                    Step::Record(answer) => {
                        let mut published = next;
                        let there = self.names[REJECTION..]
                            .iter()
                            .any(|name| name.now != File::Absent);
                        if !(model.wrong == Wrong::TakesAnyRecord && there) {
                            let record = record(answer, history).expect("it has a record");
                            published.names[record].set(File::Whole);
                        }
                        to(&published, Event::Done, locks);
                        to(&next, Event::Lost, locks);
                        // One of its pages is refused.
                        to(&next, Event::Host(Answer::Refused), locks);
                    }
                    Step::SyncRecords(_) => {
                        if !(model.wrong == Wrong::ForgetsTheOld && old) {
                            next.names[CONFLICT..].iter_mut().for_each(Name::sync);
                        }
                        to(&next, Event::Done, locks);
                    }
                    Step::Give(answer) => {
                        let mut told = next;
                        // Whoever else reads it, the entry's own action still waits for it.
                        if OWN.contains(&process.kind.0) {
                            told.told = Told::Result(answer);
                        }
                        to(&told, Event::Done, locks);
                        to(&next, Event::NotGiven, locks);
                    }
                    Step::Unlink(result) => {
                        next.names[ENTRY].set(File::Absent);
                        if result.is_none() {
                            next.told = Told::Abandoned;
                        }
                        to(&next, Event::Done, locks);
                    }
                    Step::End(end) => unreachable!("{end:?} is no step"),
                }
            }
            At::Cut => {
                let old = process.kind == RESUME;
                next.processes[i].at = At::Commit(self.host == LIVE && !old);
                out.push(next);
            }
            At::Commit(true) if !self.host.committed() => {
                // Restored since the cut: the revocation waits for its grant.
                next.processes[i].at = At::Gone;
                out.push(next);
            }
            At::Commit(covers) => {
                if covers {
                    next.host = Host::Committed { revoked: true };
                }
                next.processes[i].begins_its_check(model, self.made, self.away);
                out.push(next);
            }
            At::Read { existed, named } => {
                // An entry of later is a concurrent grant's, and none of this command's.
                next.clean |= existed && !named && self.host != LIVE;
                next.processes[i].at = At::Gone;
                out.push(next);
            }
        }
    }

    /// The step of process `i` came to `event`. If the work ends with that, the process
    /// goes on at once: what it found is what it found then.
    fn moves_on(
        &mut self,
        model: &Model,
        i: usize,
        event: Event,
        locks: bool,
        broken: &mut Broken,
    ) {
        let Process {
            kind,
            at:
                At::Work {
                    state,
                    history,
                    unknown,
                    check,
                    ..
                },
        } = self.processes[i]
        else {
            unreachable!()
        };
        let history = match event {
            Event::Host(_) => self.budget.restores,
            _ => history,
        };
        let unknown = match event {
            // Whatever the step makes of it: a request that the host does not know can still
            // arrive.
            Event::Host(Answer::Unknown | Answer::Stranded) => true,
            Event::Host(Answer::Unbound) => model.wrong == Wrong::PromisesTheUnbound,
            Event::Host(_) => false,
            _ => unknown,
        };
        let state = model.next(state, event);
        let trusts = model.wrong == Wrong::TrustsAbsence;
        if state.step() == Step::End(End::Gone) && check.is_some() && !trusts {
            // An unlink that is not durable is no absence: after a power loss the entry
            // is back.
            self.names[ENTRY].sync();
        }
        self.processes[i].at = match (state.step(), kind.1, check) {
            (Step::End(end), Then::Revokes(_), Some(existed)) => At::Read {
                existed,
                named: !matches!(end, End::Gone | End::Settled(_)),
            },
            (Step::End(end), then, _) => self.goes_on(then, end, broken),
            _ => At::Work {
                state,
                locks,
                waits: false,
                history: match state.step() {
                    Step::Record(_) | Step::SyncRecords(_) | Step::Give(_) => history,
                    _ => 0,
                },
                unknown: unknown
                    && matches!(state.step(), Step::Unlink(None) | Step::SyncGone(None)),
                check,
            },
        };
    }

    /// What a command does after its look.
    fn goes_on(&mut self, then: Then, end: End, broken: &mut Broken) -> At {
        let stand = match then {
            Then::Revokes(StandTag::NewAction) => Stand::NewAction,
            Then::Revokes(StandTag::Resumed) => Stand::Resumed,
            _ => Stand::Asks,
        };
        match (then, After::all([end], stand)) {
            (Then::Revokes(_), After::GoOn) => At::Cut,
            (Then::Writes, After::GoOn) => {
                let untold = match self.told {
                    Told::Nothing => self.sent || self.host.committed(),
                    Told::Result(answer) => answer != Answer::Committed && self.host.committed(),
                    Told::Abandoned => false,
                    Told::Dropped => self.host.committed(),
                };
                if untold {
                    broken.entry("repeat").or_insert(*self);
                }
                // If the first was never sent, this is no second one. Its own entry is
                // durable before it is sent, and with it the end of the first's.
                self.second = self.sent;
                self.names[ENTRY].sync();
                At::Gone
            }
            _ => At::Gone,
        }
    }

    /// The host stopped. A question is asked again, and a final check starts again.
    fn loses_the_connection(&mut self, model: &Model, i: usize, broken: &mut Broken) {
        match self.processes[i].at {
            At::Read { .. } | At::Work { check: Some(_), .. } => {
                self.processes[i].begins_its_check(model, self.made, self.away);
            }
            At::Work { state, locks, .. } if state.step() == Step::Send => {
                self.moves_on(model, i, Event::Lost, locks, broken);
            }
            _ => {}
        }
    }

    /// The same state without its past, if nobody does anything and the entry is there.
    fn at_rest(&self) -> Option<World> {
        let rest = self.net == [0; 4]
            && self.processes.iter().all(|process| process.at == At::Gone)
            && self.names[ENTRY].now != File::Absent
            && !self.away;
        rest.then(|| World {
            budget: budget(0, 0, 0),
            claimed: false,
            processes: [Process {
                kind: MAKER,
                at: At::Gone,
            }; 4],
            ..*self
        })
    }

    /// Undisturbed, one command after the other clears the entry, whatever the host says.
    fn settles(mut self, model: &Model, kinds: &[Kind], judgment: Host) -> Result<(), World> {
        let revokes = kinds.iter().any(|(role, _)| *role == Role::Revocation);
        let mut commands = vec![RERUN, ABANDON];
        if revokes {
            commands.insert(0, REVOKE);
        }
        for kind in commands {
            if self.names[ENTRY].now == File::Absent {
                break;
            }
            self.processes[0] = model.start(kind);
            for _ in 0..100 {
                if self.processes[0].at == At::Gone {
                    break;
                }
                let mut next = Vec::new();
                match self.net[0] {
                    0 => self.acts(model, 0, &mut Broken::new(), &mut next),
                    _ => self.arrives(model, 0, judgment, &mut Broken::new(), &mut next),
                }
                self = next[0];
            }
        }
        let truth = match self.told {
            Told::Result(answer) => answer == self.host.answer(),
            Told::Abandoned => match self.host {
                Host::Nothing => self.author == Author::Other,
                host => host == Host::Claim,
            },
            Told::Dropped => self.host == Host::Nothing && self.foreign,
            Told::Nothing => false,
        };
        let cleared = self.processes[0].at == At::Gone && self.names[ENTRY].now == File::Absent;
        let live = revokes && self.host == LIVE;
        if cleared && !live && (truth || self.hurt) {
            Ok(())
        } else {
            Err(self)
        }
    }
}

impl Process {
    fn begins_its_check(&mut self, model: &Model, made: bool, away: bool) {
        if model.role(self.kind, away).is_none() {
            // It does not know of the entry.
            self.at = At::Read {
                existed: made,
                named: false,
            };
            return;
        }
        let At::Work {
            state,
            locks,
            waits,
            history,
            unknown,
            ..
        } = model.start(LIST).at
        else {
            unreachable!()
        };
        self.at = At::Work {
            state,
            locks,
            waits,
            history,
            unknown,
            check: Some(made),
        };
    }
}

fn holds(kinds: &[Kind], host: Host, budget: Budget) {
    let explored = explore(&Model::new(|_| false), kinds, host, budget);
    println!(
        "{kinds:?} {budget:?}: {} states, {} at rest",
        explored.states, explored.rests
    );
    assert!(explored.broken.is_empty(), "{:?}", explored.broken);
    assert!(explored.rests > 0);
}

#[test]
fn one_request() {
    let new = Host::Nothing;
    holds(&[MAKER, RERUN], new, budget(2, 2, 1));
    holds(&[MAKER, ABANDON], new, budget(2, 2, 1));
    holds(&[MAKER, RESEND, RERUN], new, budget(1, 1, 1));
    holds(&[MAKER, RESEND, ABANDON], new, budget(1, 1, 1));
    holds(&[MAKER, RERUN, RERUN], new, budget(1, 1, 1));
    holds(&[MAKER, RERUN, ABANDON], new, budget(1, 1, 1));
    holds(&[MAKER, ASKS, RERUN], new, budget(1, 1, 1));
    holds(&[MAKER, LIST, RERUN], new, budget(1, 1, 0));
    let conflict = Host::Conflict;
    holds(&[MAKER, RESEND, ABANDON], conflict, budget(1, 1, 1));
    holds(&[MAKER, RERUN, ABANDON], conflict, budget(1, 1, 1));
}

#[test]
fn four_processes_at_one_request() {
    let new = Host::Nothing;
    holds(&[MAKER, RESEND, RERUN, RERUN], new, budget(1, 1, 0));
    holds(&[MAKER, RESEND, RERUN, ABANDON], new, budget(1, 1, 0));
}

#[test]
fn a_grant_and_the_revocation_of_its_device() {
    let new = Host::Nothing;
    holds(&[MAKER, REVOKE, RERUN], new, budget(1, 1, 0));
    holds(&[MAKER, REVOKE, RESEND], new, budget(1, 1, 0));
    holds(&[MAKER, FORCE, RESEND], new, budget(1, 1, 0));
    holds(&[MAKER, RESUME, RESEND], new, budget(1, 1, 0));
    holds(&[MAKER, REVOKE, RERUN, RESEND], new, budget(1, 0, 0));
    let moves = Budget {
        moves: 2,
        ..budget(1, 0, 0)
    };
    for revocation in [REVOKE, FORCE, RESUME] {
        holds(&[MAKER, revocation, RESEND], new, moves);
        holds(&[MAKER, revocation, RERUN], new, moves);
    }
}

/// The host has another key for a while, or for good (D116).
#[test]
fn a_command_and_the_key_of_the_host() {
    let new = Host::Nothing;
    let keys = Budget {
        keys: 2,
        ..budget(1, 0, 0)
    };
    holds(&[MAKER, ABANDON, RERUN], new, keys);
    holds(&[MAKER, RESEND, ABANDON], new, keys);
    let power = Budget {
        losses: 1,
        restores: 0,
        ..keys
    };
    holds(&[MAKER, ABANDON, RERUN], new, power);
    holds(
        &[MAKER, RESEND, RERUN, ABANDON],
        new,
        Budget {
            restores: 0,
            ..keys
        },
    );

    let kinds = [MAKER, ABANDON];
    for (wrong, promise) in [
        // The send that was lost arrives after it.
        (Wrong::DropsTheUnknown, "dropped"),
        // Nothing clears the entry.
        (Wrong::KeepsTheStranded, "stuck"),
    ] {
        let mut model = Model::new(|_| false);
        model.wrong = wrong;
        let broken = explore(&model, &kinds, new, keys).broken();
        assert!(broken.contains(promise), "{wrong:?}: {broken:?}");
    }
}

/// The host's sessions have another author for a while, or for good (D128). The host goes on,
/// and with it whatever was sent to it before (D145).
#[test]
fn a_command_and_the_author_of_the_session() {
    let new = Host::Nothing;
    let authors = Budget {
        authors: 2,
        ..budget(1, 0, 0)
    };
    holds(&[MAKER, ABANDON, RERUN], new, authors);
    holds(&[MAKER, RESEND, ABANDON], new, authors);
    let power = Budget {
        losses: 1,
        restores: 0,
        ..authors
    };
    holds(&[MAKER, ABANDON, RERUN], new, power);
    holds(
        &[MAKER, RESEND, RERUN, ABANDON],
        new,
        Budget {
            restores: 0,
            ..authors
        },
    );

    // One change is enough for both, and nothing else has to happen.
    let once = Budget {
        authors: 1,
        ..budget(0, 0, 0)
    };
    for (wrong, promise) in [
        // The reason that D128 gave: the send that was lost arrives after it all the same.
        (Wrong::PromisesTheUnbound, "dropped"),
        // Nothing clears the entry.
        (Wrong::KeepsTheUnbound, "stuck"),
    ] {
        let mut model = Model::new(|_| false);
        model.wrong = wrong;
        let broken = explore(&model, &[MAKER, ABANDON], new, once).broken();
        assert!(broken.contains(promise), "{wrong:?}: {broken:?}");
    }
}

/// S2 §6.2 does not name this fsync, so it is here as a finding for part 6 of P7. A
/// grant's result was given and its entry unlinked, but not yet durably; a restore takes
/// the grant back; the revocation finds neither; and a power loss brings the entry back.
#[test]
fn a_final_check_that_trusts_an_unlink_that_is_not_durable() {
    let mut model = Model::new(|_| false);
    model.wrong = Wrong::TrustsAbsence;
    let kinds = [MAKER, REVOKE, RERUN];
    let explored = explore(&model, &kinds, Host::Nothing, budget(1, 1, 0));
    assert_eq!(explored.broken(), BTreeSet::from(["escaped"]));
}

/// A restore between a rejection and its telling takes nothing from what the user needs: the
/// record of that judgment, and not of another one.
#[test]
fn an_answer_from_before_a_restore_needs_its_own_record() {
    for (wrong, kinds) in [
        (Wrong::ForgetsTheOld, &[MAKER][..]),
        (Wrong::TakesAnyRecord, &[MAKER, RERUN]),
    ] {
        let mut model = Model::new(|_| false);
        model.wrong = wrong;
        let explored = explore(&model, kinds, Host::Nothing, budget(1, 0, 0));
        assert_eq!(explored.broken(), BTreeSet::from(["material"]), "{wrong:?}");
        // Neither shows without a restore.
        let explored = explore(&model, kinds, Host::Nothing, budget(0, 1, 0));
        assert!(explored.broken.is_empty(), "{wrong:?}");
    }
}

/// Each step that is left out breaks a promise. (The last fsync of `journal/` is none of
/// them: without it, a result is given once more after a power loss.)
#[test]
fn every_step_is_needed() {
    let cases: [(&str, Skip, &[Kind], Budget, &str); 9] = [
        (
            "the maker's fsync before its send",
            |state| state.step() == Step::Sync && state.role() == Role::Maker,
            &[MAKER, RERUN],
            budget(0, 1, 0),
            "repeat",
        ),
        (
            "the fsync by whoever found the entry",
            |state| state.step() == Step::Sync && state.role() != Role::Maker,
            &[MAKER, RESEND, RERUN],
            budget(0, 1, 0),
            "repeat",
        ),
        (
            "the lock",
            |state| matches!(state.step(), Step::TryLock | Step::WaitLock),
            &[MAKER, RESEND, RERUN],
            budget(1, 0, 0),
            "repeat",
        ),
        (
            "the check of the name",
            |state| state.step() == Step::CheckName,
            &[MAKER, RESEND, RERUN, RERUN],
            budget(1, 0, 0),
            "late",
        ),
        (
            "the record",
            |state| matches!(state.step(), Step::Record(_)),
            &[MAKER, RERUN],
            budget(0, 0, 0),
            "material",
        ),
        (
            "the record of a conflict",
            |state| matches!(state.step(), Step::Record(Answer::Conflict)),
            &[MAKER, ABANDON],
            budget(0, 0, 0),
            "material",
        ),
        (
            "the fsync of the record",
            |state| matches!(state.step(), Step::SyncRecords(_)),
            &[MAKER, RERUN],
            // Without any power loss: that one could take it is enough.
            budget(0, 0, 0),
            "material",
        ),
        (
            "the result",
            |state| matches!(state.step(), Step::Give(_)),
            &[MAKER, RERUN],
            budget(0, 0, 0),
            "lost",
        ),
        (
            "the unlink",
            |state| matches!(state.step(), Step::Unlink(_)),
            &[MAKER, RERUN],
            budget(0, 0, 0),
            "stuck",
        ),
    ];
    for (what, skip, kinds, budget, promise) in cases {
        let host = match what {
            "the record of a conflict" => Host::Conflict,
            _ => Host::Nothing,
        };
        let explored = explore(&Model::new(skip), kinds, host, budget);
        println!("without {what}: {:?}", explored.broken());
        assert!(explored.broken.contains_key(promise), "without {what}");
    }
}
