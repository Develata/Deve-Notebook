//! The seven P6 start rules and a history-based reference table.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use deve_local::launch::{
    Child, Decision as D, FinalError, Observation, Poll, State, TimeoutReason as T, step,
};
use deve_model::code::Code;
use deve_model::wire::{PipeEvent, StartDetail, StartFailure};

fn failure(code: Code) -> StartFailure {
    StartFailure {
        code,
        detail: StartDetail {
            found: (code == Code::SchemaUnsupported).then_some(17),
            path: None,
            reason: None,
            errno: None,
        },
    }
}

fn locked() -> PipeEvent {
    PipeEvent::Failed(failure(Code::DeviceLocked))
}

fn status(n: i32) -> ExitStatus {
    ExitStatus::from_raw(n << 8)
}

fn poll(result: Poll) -> Observation {
    Observation {
        poll: Some(result),
        ..Observation::default()
    }
}

fn alive(event: Option<PipeEvent>) -> Observation {
    Observation {
        child: Child::Alive(event),
        ..Observation::default()
    }
}

fn exit(n: i32, event: Option<PipeEvent>) -> Observation {
    Observation {
        child: Child::Reaped(status(n), event),
        ..Observation::default()
    }
}

fn deadline(mut observation: Observation) -> Observation {
    observation.deadline = true;
    observation
}

fn sequence(cases: impl IntoIterator<Item = (Observation, D)>) {
    let mut state = State::default();
    for (index, (input, expected)) in cases.into_iter().enumerate() {
        let (next, decision) = step(state, input.clone());
        assert_eq!(decision, expected, "step {index}: {input:?}");
        state = next;
    }
}

#[test]
fn hello_beats_failed_and_deadline() {
    sequence([(
        deadline(Observation {
            poll: Some(Poll::HelloByDeadline),
            ..exit(1, Some(PipeEvent::Failed(failure(Code::StoreIo))))
        }),
        D::Done,
    )]);
}

#[test]
fn final_beats_deadline_and_keeps_detail() {
    for error in [
        FinalError::Peer,
        FinalError::Version,
        FinalError::Capability,
        FinalError::Repository,
    ] {
        sequence([(deadline(poll(Poll::Final(error))), D::Final(error))]);
    }
    let error = failure(Code::SchemaUnsupported);
    for child in [
        alive(Some(PipeEvent::Failed(error.clone()))),
        exit(2, Some(PipeEvent::Failed(error.clone()))),
    ] {
        sequence([(deadline(child), D::Failed(error.clone()))]);
    }
}

#[test]
fn deadline_beats_all_child_actions_and_first_spawn() {
    for (input, reason) in [
        (poll(Poll::Missing), T::NoProgress),
        (alive(Some(PipeEvent::Ready)), T::Ready),
        (alive(Some(PipeEvent::Opening)), T::Opening),
        (exit(5, Some(PipeEvent::Ready)), T::Exit(status(5))),
    ] {
        sequence([(deadline(input), D::HostStartTimeout(reason))]);
    }
    sequence([(deadline(exit(1, Some(locked()))), D::DeviceLocked)]);
    sequence([
        (exit(5, None), D::Poll),
        (
            deadline(poll(Poll::Missing)),
            D::HostStartTimeout(T::Exit(status(5))),
        ),
    ]);
}

#[test]
fn alive_even_at_eof_beats_replacement() {
    for event in [
        None,
        Some(PipeEvent::Opening),
        Some(PipeEvent::Ready),
        Some(locked()),
    ] {
        sequence([(
            Observation {
                poll: Some(Poll::Refused),
                ..alive(event)
            },
            D::Poll,
        )]);
    }
}

#[test]
fn reaped_lock_beats_unexpected_exit_and_survives_opening() {
    sequence([
        (exit(1, None), D::Poll),
        (poll(Poll::Missing), D::StartBackoff),
        (poll(Poll::Missing), D::Spawn),
        (
            Observation {
                poll: Some(Poll::Missing),
                ..exit(2, Some(locked()))
            },
            D::StartBackoff,
        ),
        (poll(Poll::Disconnected), D::Spawn),
        (exit(3, None), D::Poll),
        (poll(Poll::Refused), D::StartBackoff),
        (poll(Poll::Missing), D::Spawn),
        (deadline(alive(Some(PipeEvent::Opening))), D::DeviceLocked),
    ]);
}

#[test]
fn last_503_overrides_lock_until_another_poll() {
    for (last, decision) in [
        (
            Observation::default(),
            D::HostStartTimeout(T::ConnectionLimit),
        ),
        (
            poll(Poll::ConnectionLimit),
            D::HostStartTimeout(T::ConnectionLimit),
        ),
        (poll(Poll::Refused), D::DeviceLocked),
    ] {
        sequence([
            (exit(1, Some(locked())), D::StartBackoff),
            (poll(Poll::ConnectionLimit), D::StartBackoff),
            (deadline(last), decision),
        ]);
    }
}

#[test]
fn unexpected_exit_requires_a_fresh_poll_even_on_second_death() {
    for event in [None, Some(PipeEvent::Opening), Some(PipeEvent::Ready)] {
        for (last, decision) in [
            (poll(Poll::Disconnected), D::HostDied(status(2))),
            (poll(Poll::HelloByDeadline), D::Done),
            (
                poll(Poll::Final(FinalError::Peer)),
                D::Final(FinalError::Peer),
            ),
            (
                deadline(poll(Poll::Missing)),
                D::HostStartTimeout(T::Exit(status(2))),
            ),
            (poll(Poll::ConnectionLimit), D::StartBackoff),
        ] {
            sequence([
                (poll(Poll::Missing), D::Spawn),
                (exit(1, event.clone()), D::Poll),
                (poll(Poll::Refused), D::StartBackoff),
                (poll(Poll::Missing), D::Spawn),
                (
                    Observation {
                        poll: Some(Poll::Missing),
                        ..exit(2, event.clone())
                    },
                    D::Poll,
                ),
                (Observation::default(), D::Poll),
                (last, decision),
            ]);
        }
    }
}

#[test]
fn answer_clears_exit_count() {
    sequence([
        (exit(1, None), D::Poll),
        (poll(Poll::ConnectionLimit), D::StartBackoff),
        (poll(Poll::Refused), D::Spawn),
        (exit(2, Some(PipeEvent::Ready)), D::Poll),
        (poll(Poll::Missing), D::StartBackoff),
    ]);
}

#[test]
fn only_step_three_failures_without_backoff_spawn() {
    for result in [Poll::Missing, Poll::Refused, Poll::Disconnected] {
        sequence([
            (Observation::default(), D::Poll),
            (poll(Poll::ConnectionLimit), D::StartBackoff),
            (
                Observation {
                    backoff_running: true,
                    ..poll(Poll::ConnectionLimit)
                },
                D::Poll,
            ),
            (
                Observation {
                    backoff_running: true,
                    ..poll(result)
                },
                D::Poll,
            ),
            (poll(result), D::Spawn),
        ]);
    }
}

// Re-read the entire history for each answer. No incremental counters,
// remembered flags or pending-poll state from the implementation.
fn report(input: &Observation) -> Option<&PipeEvent> {
    match &input.child {
        Child::None => None,
        Child::Alive(event) | Child::Reaped(_, event) => event.as_ref(),
    }
}

fn reference(history: &[Observation]) -> D {
    let (now, earlier) = history.split_last().unwrap();
    if now.poll == Some(Poll::HelloByDeadline) {
        return D::Done;
    }
    if let Some(Poll::Final(error)) = now.poll {
        return D::Final(error);
    }
    if let Some(PipeEvent::Failed(error)) = report(now)
        && error.code != Code::DeviceLocked
    {
        return D::Failed(error.clone());
    }
    if now.deadline {
        if history.iter().rev().find_map(|x| x.poll) == Some(Poll::ConnectionLimit) {
            return D::HostStartTimeout(T::ConnectionLimit);
        }
        if history.iter().any(|x| report(x) == Some(&locked())) {
            return D::DeviceLocked;
        }
        for x in history.iter().rev() {
            if let Child::Reaped(status, _) = x.child {
                return D::HostStartTimeout(T::Exit(status));
            }
            match report(x) {
                Some(PipeEvent::Ready) => return D::HostStartTimeout(T::Ready),
                Some(PipeEvent::Opening) => return D::HostStartTimeout(T::Opening),
                _ => {}
            }
        }
        return D::HostStartTimeout(T::NoProgress);
    }
    if matches!(now.child, Child::Alive(_)) {
        return D::Poll;
    }
    if matches!(now.child, Child::Reaped(_, _)) {
        return if report(now) == Some(&locked()) {
            D::StartBackoff
        } else {
            D::Poll
        };
    }
    let missed = matches!(
        now.poll,
        Some(Poll::Missing | Poll::Refused | Poll::Disconnected)
    );
    let previous = earlier
        .iter()
        .rev()
        .find(|x| x.poll.is_some() || matches!(x.child, Child::Reaped(_, _)));
    if missed
        && let Some(Observation {
            child: Child::Reaped(status, _),
            ..
        }) = previous
    {
        let mut deaths = Vec::new();
        for x in earlier.iter().rev() {
            if report(x) == Some(&locked()) {
                break;
            }
            if let Child::Reaped(code, _) = x.child {
                deaths.push(code);
            }
            if x.poll == Some(Poll::ConnectionLimit) {
                break;
            }
        }
        if deaths.len() >= 2 {
            return D::HostDied(*status);
        }
        if deaths.len() == 1 && !now.backoff_running {
            return D::StartBackoff;
        }
    }
    if now.backoff_running {
        return D::Poll;
    }
    if now.poll == Some(Poll::ConnectionLimit) {
        return D::StartBackoff;
    }
    if missed {
        return D::Spawn;
    }
    D::Poll
}

#[test]
fn ten_thousand_seeded_histories() {
    let mut seed = 0x2b9f_199d_ee4a_a671_u64;
    let mut draw = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for trial in 0..10_000 {
        let mut history = Vec::new();
        let mut state = State::default();
        let mut running = false;
        let mut backoff = false;
        let mut latest = None;
        for i in 0..48 {
            let poll = match draw(24) {
                0 => Some(Poll::HelloByDeadline),
                1 => Some(Poll::Final(FinalError::Version)),
                2..=5 => Some(Poll::ConnectionLimit),
                6..=9 => None,
                10..=14 => Some(Poll::Refused),
                15..=19 => Some(Poll::Missing),
                _ => Some(Poll::Disconnected),
            };
            let child = if running {
                if !matches!(latest, Some(PipeEvent::Failed(_))) {
                    latest = match draw(12) {
                        0 => Some(PipeEvent::Failed(failure(Code::StoreCorrupt))),
                        1..=2 => Some(locked()),
                        3..=4 => Some(PipeEvent::Ready),
                        5..=7 if latest.is_none() => Some(PipeEvent::Opening),
                        _ => latest,
                    };
                }
                if draw(2) == 0 {
                    running = false;
                    Child::Reaped(status(draw(128) as i32), latest.take())
                } else {
                    Child::Alive(latest.clone())
                }
            } else {
                Child::None
            };
            backoff &= draw(2) == 0;
            let input = Observation {
                poll,
                child,
                deadline: i == 47 || draw(24) == 0,
                backoff_running: backoff,
            };
            history.push(input.clone());
            let expected = reference(&history);
            let (next, actual) = step(state, input);
            assert_eq!(actual, expected, "trial {trial}: {history:?}");
            state = next;
            match expected {
                D::Spawn => running = true,
                D::StartBackoff => backoff = true,
                D::Poll => {}
                _ => break,
            }
        }
    }
}
