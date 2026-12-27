//! The work on one entry as a transition function (S2 §1.8), and what a command does
//! after it.
//!
//! [`State::next`] is the only place that says what comes after what. `Work` does the
//! steps on files, its caller asks the host and prints, and neither decides anything.
//! The tests run the same function against a model of the directory, the lock and the
//! host, with a kill, a lost connection, a restore or a power loss between any two steps.

/// At most three reconnections for one entry (S2 §1.8, "After a transport failure").
const RECONNECTIONS: u8 = 3;

/// Who works on an entry, and so what may become of it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Role {
    /// The command that makes it. It holds the lock before the entry has its name.
    Maker,
    /// A later command of the same action.
    Same,
    /// A later command of the same action that only wants to know: it never sends.
    SameAsks,
    /// `revoke device(K)` at a `grant` to K, whose result is not its own.
    Revocation,
    /// `request resend`.
    Resend,
    /// `request list --status`, and the final check of a revocation.
    List,
    /// `request abandon`.
    Abandon,
}

impl Role {
    /// Whether it waits for the lock. Everybody else only tries it.
    fn waits(self) -> bool {
        matches!(self, Self::Same | Self::SameAsks | Self::Revocation)
    }

    /// Whether it sends the entry when the host has no result yet.
    fn sends(self) -> bool {
        matches!(
            self,
            Self::Maker | Self::Same | Self::Revocation | Self::Resend
        )
    }

    /// Whether it is the entry's own action, which alone may take its result.
    fn own(self) -> bool {
        matches!(
            self,
            Self::Maker | Self::Same | Self::SameAsks | Self::Abandon
        )
    }
}

/// What the host said about the request.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Answer {
    /// It has no record of it.
    Unknown,
    /// It has no record of it either, and takes it from no session: a command that was
    /// made under a key which is not the host's now.
    Stranded,
    /// The same, for a command under the host's key whose author is not the author of the
    /// host's session now (D128). What was sent before can still take effect.
    Unbound,
    /// It holds a claim, and the request waits for a dependency.
    Waiting,
    /// A terminal receipt: committed.
    Committed,
    /// A terminal receipt: rejected.
    Rejected,
    /// Another request has this ID (S2 §1.5, row 4b).
    Conflict,
    /// It refused the request, and recorded nothing.
    Refused,
}

/// Why an entry cannot be sent from here.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Unsendable {
    /// `JournalCorrupt`: it fails its own checks.
    Corrupt,
    /// `JournalInstanceMismatch`: the host serves another repository or store.
    Instance,
    /// `JournalKeyUnavailable`: no session can be bound to its creating key.
    Key,
}

/// One step. Each does one thing that a kill can fall before or after.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Step {
    /// Give the written and locked file the entry's name.
    Link,
    /// Open the entry's file by its name.
    Open,
    /// Take the lock, if it is free.
    TryLock,
    /// Take the lock, waiting for it until the deadline.
    WaitLock,
    /// See whether the name still leads to the locked file.
    CheckName,
    /// fsync `journal/`, before anything is done on the strength of the entry.
    Sync,
    /// Check the entry's integrity.
    Check,
    /// Ask for the request's status, in a session at its instance with its key.
    Ask,
    /// Send the entry's bytes in such a session.
    Send,
    /// Write the rejected record, with the whole detail, and give it its name.
    Record(Answer),
    /// fsync `rejected/`.
    SyncRecords(Answer),
    /// Make the draft of a rejected one, give the result, and flush it.
    Give(Answer),
    /// Remove the entry's name, after its result was given or because it is abandoned.
    Unlink(Option<Answer>),
    /// fsync `journal/`, so that the entry stays gone.
    SyncGone(Option<Answer>),
    /// Release the lock. There is nothing more to do.
    End(End),
}

/// What a step came to.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Event {
    /// It was done.
    Done,
    /// There is no such name, or it leads to another file.
    Absent,
    /// Another process has the lock.
    Held,
    /// The host answered.
    Host(Answer),
    /// The connection was lost before an answer. The next question needs a new one.
    Lost,
    /// The entry can never be sent from here.
    Unsendable(Unsendable),
    /// The result could not be given, since its reader is gone.
    NotGiven,
}

/// What became of the entry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum End {
    /// There was none, or its own action finished it meanwhile.
    Gone,
    /// Another process works on it.
    InFlight,
    /// Its result was given to its own action, and it is removed.
    Dequeued(Answer),
    /// It was abandoned without a result, and is removed.
    Removed,
    /// Its result is known, and it stays for its own action.
    Settled(Answer),
    /// It stays.
    Open(Open),
}

/// Why an entry stays without a result.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Open {
    /// The host's answer was no result.
    Host(Answer),
    /// There was no answer after three reconnections.
    Unanswered,
    /// It cannot be sent.
    Unsendable(Unsendable),
    /// There is a result, but it could not be given.
    NotGiven,
}

/// Where the work on an entry is.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct State {
    role: Role,
    step: Step,
    reconnections: u8,
}

impl State {
    /// The start of the work in this role.
    pub fn new(role: Role) -> Self {
        Self {
            role,
            step: match role {
                Role::Maker => Step::Link,
                _ => Step::Open,
            },
            reconnections: RECONNECTIONS,
        }
    }

    /// Who works on it.
    pub fn role(self) -> Role {
        self.role
    }

    /// The step to do now.
    pub fn step(self) -> Step {
        self.step
    }

    /// The state after the present step came to `event`.
    ///
    /// # Panics
    /// If the step cannot come to that, which is a fault of the caller.
    #[must_use]
    pub fn next(self, event: Event) -> Self {
        use Event::{Absent, Done, Held, Host, Lost, NotGiven};
        let role = self.role;
        let step = match (self.step, event) {
            (Step::Link, Done) => Step::Sync,

            (Step::Open, Absent) | (Step::CheckName, Absent) => Step::End(End::Gone),
            (Step::Open, Done) if role.waits() => Step::WaitLock,
            (Step::Open, Done) => Step::TryLock,
            (Step::TryLock | Step::WaitLock, Held) => Step::End(End::InFlight),
            (Step::TryLock | Step::WaitLock, Done) => Step::CheckName,
            (Step::CheckName, Done) => Step::Sync,

            (Step::Sync, Done) if role == Role::Maker => Step::Send,
            (Step::Sync, Done) => Step::Check,
            (Step::Check, Done) => Step::Ask,
            // At `Open` it is no file at all, which nobody can lock.
            (Step::Open | Step::Check | Step::Ask | Step::Send, Event::Unsendable(why)) => {
                match role {
                    Role::Abandon => Step::Unlink(None),
                    _ => Step::End(End::Open(Open::Unsendable(why))),
                }
            }

            (
                Step::Ask,
                Host(Answer::Unknown | Answer::Stranded | Answer::Unbound | Answer::Waiting),
            ) if role.sends() => Step::Send,
            (Step::Ask, Host(Answer::Stranded | Answer::Unbound | Answer::Waiting))
                if role == Role::Abandon =>
            {
                Step::Unlink(None)
            }
            (Step::Ask, Host(Answer::Conflict)) if role == Role::Abandon => {
                Step::Record(Answer::Conflict)
            }
            (Step::Ask | Step::Send, Host(result @ (Answer::Committed | Answer::Rejected))) => {
                match result {
                    _ if !role.own() => Step::End(End::Settled(result)),
                    Answer::Rejected => Step::Record(result),
                    _ => Step::Give(result),
                }
            }
            // A page that is refused leaves no whole record, so the entry stays.
            (Step::Ask | Step::Send, Host(answer))
            | (Step::Record(_), Host(answer @ Answer::Refused)) => {
                Step::End(End::Open(Open::Host(answer)))
            }
            (Step::Ask | Step::Send | Step::Record(_), Lost) => match self.reconnections {
                0 => Step::End(End::Open(Open::Unanswered)),
                _ => Step::Ask,
            },

            (Step::Record(result), Done) => Step::SyncRecords(result),
            (Step::SyncRecords(result), Done) => Step::Give(result),
            (Step::Give(result), Done) => Step::Unlink(Some(result)),
            (Step::Give(_), NotGiven) => Step::End(End::Open(Open::NotGiven)),
            (Step::Unlink(result), Done) => Step::SyncGone(result),
            (Step::SyncGone(Some(result)), Done) => Step::End(End::Dequeued(result)),
            (Step::SyncGone(None), Done) => Step::End(End::Removed),

            (step, event) => panic!("the step {step:?} cannot come to {event:?}"),
        };
        Self {
            role,
            step,
            reconnections: match event {
                Lost => self.reconnections.saturating_sub(1),
                _ => self.reconnections,
            },
        }
    }
}

/// What a command does after it worked on its entries, before its write.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum After {
    /// It goes on.
    GoOn,
    /// It asks its user, or stops with `NeedsConfirmation`: the entry stays, and may be
    /// the same user action (the re-run guard).
    Confirm,
    /// It stops with `RequestInFlight`.
    InFlight,
    /// It stops with `RecoveredPending`: the user was given a result, and decides anew.
    Recovered,
    /// It stops: a result could not be given.
    NotGiven,
}

/// How a command takes entries of its own action that stay.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stand {
    /// It asks.
    Asks,
    /// `--new-action`, or the user's yes.
    NewAction,
    /// A `--batch` run at its recorded cut, which goes on whatever became of them
    /// (S2 §6.2).
    Resumed,
}

impl After {
    /// What the command does after these. Each entry counts under the command's stand, and
    /// the greatest decides.
    pub fn all(ends: impl IntoIterator<Item = End>, stand: Stand) -> Self {
        let each = ends.into_iter().map(|end| Self::of(end).under(stand));
        each.max().unwrap_or(Self::GoOn)
    }

    /// What one entry alone means for a command that asks.
    fn of(end: End) -> Self {
        match end {
            End::Gone | End::Settled(_) | End::Removed => Self::GoOn,
            End::InFlight => Self::InFlight,
            End::Dequeued(_) => Self::Recovered,
            End::Open(Open::NotGiven) => Self::NotGiven,
            End::Open(_) => Self::Confirm,
        }
    }

    fn under(self, stand: Stand) -> Self {
        match (self, stand) {
            (Self::Confirm, Stand::NewAction | Stand::Resumed)
            | (Self::Recovered, Stand::Resumed) => Self::GoOn,
            _ => self,
        }
    }
}

#[cfg(test)]
impl State {
    /// Fewer reconnections, so that the exhaustive tests have fewer states.
    pub(super) fn with_reconnections(self, reconnections: u8) -> Self {
        Self {
            reconnections,
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_the_look() {
        use Answer::*;
        let after = |ends: &[End], stand| After::all(ends.iter().copied(), stand);
        let stays = [
            Open::Host(Unknown),
            Open::Host(Stranded),
            Open::Host(Unbound),
            Open::Host(Waiting),
            Open::Host(Conflict),
            Open::Host(Refused),
            Open::Unanswered,
            Open::Unsendable(Unsendable::Corrupt),
            Open::Unsendable(Unsendable::Instance),
            Open::Unsendable(Unsendable::Key),
        ];
        for stand in [Stand::Asks, Stand::NewAction, Stand::Resumed] {
            assert_eq!(after(&[], stand), After::GoOn);
            assert_eq!(
                after(&[End::Gone, End::Settled(Committed)], stand),
                After::GoOn,
                "a grant that is settled does not stop its revocation"
            );
            // Neither a held entry nor a result that was not given can be waved through.
            assert_eq!(after(&[End::InFlight], stand), After::InFlight);
            let held = after(&[End::Dequeued(Committed), End::InFlight], stand);
            match stand {
                Stand::Resumed => assert_eq!(held, After::InFlight, "though it goes on"),
                _ => assert_eq!(held, After::Recovered),
            }
            let not_given = [End::Dequeued(Committed), End::Open(Open::NotGiven)];
            assert_eq!(after(&not_given, stand), After::NotGiven);
        }
        for why in stays {
            let open = End::Open(why);
            assert_eq!(after(&[open], Stand::Asks), After::Confirm);
            assert_eq!(after(&[open], Stand::NewAction), After::GoOn);
            assert_eq!(after(&[open], Stand::Resumed), After::GoOn);
            // One that was dequeued stops the command, whatever became of the others.
            for ends in [
                [End::Dequeued(Rejected), open],
                [open, End::Dequeued(Rejected)],
            ] {
                assert_eq!(after(&ends, Stand::Asks), After::Recovered);
                assert_eq!(after(&ends, Stand::NewAction), After::Recovered);
                assert_eq!(after(&ends, Stand::Resumed), After::GoOn);
            }
        }
    }

    #[test]
    fn three_reconnections_and_no_more() {
        for (role, first) in [(Role::Maker, Step::Send), (Role::Same, Step::Ask)] {
            let mut state = State::new(role);
            while state.step() != first {
                state = state.next(Event::Done);
            }
            for _ in 0..3 {
                state = state.next(Event::Lost);
                assert_eq!(state.step(), Step::Ask, "the status comes before a resend");
            }
            let end = state.next(Event::Lost).step();
            assert_eq!(end, Step::End(End::Open(Open::Unanswered)));
        }
    }

    #[test]
    #[should_panic(expected = "cannot come to")]
    fn a_reply_to_no_question_is_a_fault() {
        let _ = State::new(Role::Maker).next(Event::Host(Answer::Committed));
    }
}
