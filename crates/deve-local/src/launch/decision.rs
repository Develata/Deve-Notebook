use super::{Child, Decision, Observation, Poll, State, TimeoutReason};
use deve_model::{code::Code, wire::PipeEvent};

/// Apply the first matching P6 start rule. An exit and the required poll
/// *after* it are separate observations, even when a poll raced the exit.
pub fn step(mut state: State, observation: Observation) -> (State, Decision) {
    let decision = decide(&mut state, observation);
    (state, decision)
}

fn decide(state: &mut State, observation: Observation) -> Decision {
    let Observation {
        poll,
        child,
        deadline,
        backoff_running,
    } = observation;
    if let Some(result) = poll {
        state.last_poll_full = result == Poll::ConnectionLimit;
        match result {
            Poll::HelloByDeadline => return Decision::Done,
            Poll::Final(error) => return Decision::Final(error),
            Poll::ConnectionLimit => state.unexpected = 0,
            _ => {}
        }
    }

    let report = match &child {
        Child::Alive(event) | Child::Reaped(_, event) => event.as_ref(),
        Child::None => None,
    };
    let mut locked_this_attempt = false;
    match report {
        Some(PipeEvent::Failed(error)) if error.code == Code::DeviceLocked => {
            locked_this_attempt = true;
            state.locked = true;
            state.unexpected = 0;
        }
        Some(PipeEvent::Failed(error)) => return Decision::Failed(error.clone()),
        Some(PipeEvent::Opening) => state.last = TimeoutReason::Opening,
        Some(PipeEvent::Ready) => state.last = TimeoutReason::Ready,
        None => {}
    }
    if let Child::Reaped(status, _) = child {
        state.last = TimeoutReason::Exit(status);
    }

    if deadline {
        return if state.last_poll_full {
            Decision::HostStartTimeout(TimeoutReason::ConnectionLimit)
        } else if state.locked {
            Decision::DeviceLocked
        } else {
            Decision::HostStartTimeout(state.last)
        };
    }

    match child {
        Child::Alive(_) => return Decision::Poll,
        Child::Reaped(_, _) if locked_this_attempt => return Decision::StartBackoff,
        Child::Reaped(status, _) => {
            state.unexpected = state.unexpected.saturating_add(1);
            state.awaiting_poll = Some(status);
            return Decision::Poll;
        }
        Child::None => {}
    }

    let Some(result) = poll else {
        return Decision::Poll;
    };
    let after_exit = state.awaiting_poll.take();
    if let Some(status) = after_exit
        && state.unexpected >= 2
    {
        return Decision::HostDied(status);
    }
    if backoff_running {
        return Decision::Poll;
    }
    if result == Poll::ConnectionLimit || after_exit.is_some() {
        return Decision::StartBackoff;
    }
    Decision::Spawn
}
