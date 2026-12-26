//! A stalled shell keeps every queued version. Its stream gives up its
//! window after the crossing event and resumes from that event's cursor.
use crate::identity::Point;
use deve_editor::{EditId, HostEvent, NameRun, StepId};
use deve_model::OpId;
use std::{collections::VecDeque, sync::Arc};

const LIMIT: usize = 8 << 20;

pub(crate) struct Message {
    pub event: HostEvent,
    pub point: Option<Arc<Point>>,
    pub undo: Option<(StepId, OpId)>,
    bytes: usize,
}

impl Message {
    pub fn new(event: HostEvent, point: Option<Arc<Point>>, payload: usize) -> Self {
        let names = match &event {
            HostEvent::Snapshot { answer, .. } | HostEvent::Changed { answer, .. } => answer
                .as_ref()
                .map_or(0, |a| a.names.capacity() * size_of::<NameRun>()),
            _ => 0,
        };
        // Include fixed overhead even on empty commits and an allowance
        // for both the heads and any names returned with the answer.
        let bytes = 1024
            + payload
            + names
            + point
                .as_ref()
                .map_or(0, |p| p.heads.len() * size_of::<OpId>());
        Self {
            event,
            point,
            undo: None,
            bytes,
        }
    }

    pub(super) fn answered(&self) -> bool {
        matches!(
            self.event,
            HostEvent::Changed {
                answer: Some(_),
                ..
            } | HostEvent::Snapshot {
                answer: Some(_),
                ..
            } | HostEvent::Refused { .. }
                | HostEvent::Unknown { .. }
        )
    }

    /// Abandon never removes a change. It removes only the answer to
    /// an edit for which the editor no longer waits.
    pub(super) fn for_edit(mut self, current: Option<EditId>) -> Option<Self> {
        match &mut self.event {
            HostEvent::Changed { answer, .. } | HostEvent::Snapshot { answer, .. }
                if answer.as_ref().is_some_and(|a| Some(a.edit) != current) =>
            {
                *answer = None;
                self.undo = None;
            }
            HostEvent::Refused { edit, .. } | HostEvent::Unknown { edit, .. }
                if Some(*edit) != current =>
            {
                return None;
            }
            _ => {}
        }
        Some(self)
    }
}

#[derive(Default)]
pub(super) struct Queue {
    events: VecDeque<Message>,
    bytes: usize,
}

impl Queue {
    pub fn full(&self) -> bool {
        self.bytes > LIMIT
    }

    pub fn push(&mut self, msg: Message) {
        assert!(
            !self.full(),
            "suspend the subscription at the crossing event"
        );
        self.bytes += msg.bytes;
        self.events.push_back(msg);
    }

    pub fn pop(&mut self) -> Option<Message> {
        let msg = self.events.pop_front()?;
        self.bytes -= msg.bytes;
        Some(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deve_editor::{Answer, Changes, Revision};
    use deve_model::wire::Bytes;

    fn change(id: u64, payload: usize) -> Message {
        let point =
            Point::after(None, vec![OpId([1; 32])], [2; 32], Bytes(vec![id as u8]), 1).unwrap();
        let mut m = Message::new(
            HostEvent::Changed {
                from: Revision(0),
                to: Revision(1),
                changes: Changes::identity(1),
                answer: Some(Answer {
                    edit: EditId(id),
                    names: Vec::new(),
                    place: None,
                }),
            },
            Some(point),
            payload,
        );
        m.undo = Some((StepId(3), OpId([4; 32])));
        m
    }

    #[test]
    fn charge_the_crossing_event_and_resume_only_after_room() {
        let mut q = Queue::default();
        let fixed = 1024 + 32;
        q.push(change(1, 0));
        q.push(change(2, (8 << 20) - 2 * fixed));
        assert_eq!(q.bytes, 8 << 20);
        assert!(!q.full());
        q.push(change(3, 1));
        assert!(q.full());
        assert_eq!(q.pop().unwrap().point.unwrap().cursor.0, [1]);
        assert!(q.full());
        assert_eq!(q.pop().unwrap().point.unwrap().cursor.0, [2]);
        assert!(!q.full());
        assert_eq!(q.pop().unwrap().point.unwrap().cursor.0, [3]);
        assert_eq!(q.bytes, 0);
    }

    #[test]
    fn only_an_answer_is_late_never_its_change() {
        let current = Some(EditId(2));
        let m = change(1, 0).for_edit(current).unwrap();
        assert!(!m.answered());
        assert!(m.undo.is_none());
        let m = change(2, 0).for_edit(current).unwrap();
        assert!(m.answered());
        assert!(m.undo.is_some());
        let unknown = |i| {
            Message::new(
                HostEvent::Unknown {
                    edit: EditId(i),
                    code: "key".into(),
                },
                None,
                0,
            )
        };
        assert!(unknown(1).for_edit(current).is_none());
        assert!(unknown(2).for_edit(current).unwrap().answered());
    }
}
