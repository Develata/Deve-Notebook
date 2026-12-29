//! Only the I/O thread admits calls. Their last owner may be another thread.
use crate::limits::HostLimits;
use deve_model::wire::Method;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicU64, Ordering::Relaxed},
};

/// One host's shared connection and payload budgets.
#[derive(Clone)]
pub struct Admission {
    budget: Arc<Budget>,
}
struct Budget {
    limits: HostLimits,
    slots: AtomicU64,
    payload: AtomicU64,
}

/// Inconsistent injected limits.
#[derive(Debug, thiserror::Error)]
#[error("limits cannot represent a legal assembly or admit a maximum message")]
pub struct InvalidLimits;

fn take(counter: &AtomicU64, amount: u64) -> bool {
    counter
        .fetch_update(Relaxed, Relaxed, |n| n.checked_sub(amount))
        .is_ok()
}

impl Admission {
    /// Reserve [HostLimits::host_bytes] at startup. All connections share one
    /// I/O thread, so the remaining bytes buy equal slots up to the count limit.
    /// A host with more than one I/O thread must reserve that for each.
    pub fn new(limits: HostLimits) -> Result<Self, InvalidLimits> {
        if !limits.valid() {
            return Err(InvalidLimits);
        }
        let remaining = limits
            .connection_bytes
            .checked_sub(limits.host_bytes())
            .ok_or(InvalidLimits)?;
        let slots = (remaining / limits.reservation_bytes()).min(limits.connections.into());
        Ok(Self {
            budget: Arc::new(Budget {
                slots: AtomicU64::new(slots),
                payload: AtomicU64::new(limits.wire.assemblies_bytes),
                limits,
            }),
        })
    }
    /// Fast refusal before upgrade when no client could attach now.
    /// The actual admission decision belongs to reserve_for.
    pub fn full(&self) -> bool {
        self.budget.slots.load(Relaxed) == 0
    }
    /// Take one connection place using the default decoder.
    pub fn reserve(&self) -> Option<Reservation> {
        self.reserve_for(self.budget.limits.whole_text)
    }
    /// Only accept whole-text input if the attached engine supports it.
    /// This does not partition the connection or payload allowances.
    pub fn reserve_for(&self, whole_text: bool) -> Option<Reservation> {
        take(&self.budget.slots, 1).then(|| {
            Reservation(Arc::new(Permit {
                budget: self.budget.clone(),
                whole_text: whole_text && self.budget.limits.whole_text,
            }))
        })
    }
    pub(crate) fn charge(&self, n: u64) -> Option<Charge> {
        Charge::take(&self.budget, n)
    }
    /// Payload bytes still available, including the effect of queued writes.
    pub fn available_payload(&self) -> u64 {
        self.budget.payload.load(Relaxed)
    }
}

struct Permit {
    budget: Arc<Budget>,
    whole_text: bool,
}
impl Drop for Permit {
    fn drop(&mut self) {
        self.budget.slots.fetch_add(1, Relaxed);
    }
}

/// A single-use admission for one session.
pub struct Reservation(Arc<Permit>);
/// Keep beside the WebSocket until its buffers have been destroyed.
pub struct CodecGuard {
    _permit: Arc<Permit>,
}

impl Reservation {
    /// Retain the reservation when the codec outlives the session.
    pub fn codec_guard(&self) -> CodecGuard {
        CodecGuard {
            _permit: self.0.clone(),
        }
    }
    /// Settings shared by the transport and session.
    pub fn limits(&self) -> &HostLimits {
        &self.0.budget.limits
    }
    pub(super) fn whole_text(&self) -> bool {
        self.0.whole_text
    }
    pub(crate) fn charge(&self, n: u64) -> Option<Charge> {
        Charge::take(&self.0.budget, n)
    }
    pub(super) fn owns(&self, t: &Ticket) -> bool {
        Arc::ptr_eq(&self.0, &t.0.permit)
    }
}

pub(crate) struct Charge {
    budget: Arc<Budget>,
    n: u64,
}
impl Charge {
    fn take(budget: &Arc<Budget>, n: u64) -> Option<Self> {
        take(&budget.payload, n).then(|| Self {
            budget: budget.clone(),
            n,
        })
    }
}
impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.payload.fetch_add(self.n, Relaxed);
    }
}

/// Unique call token. While the connection is open, the host must return every
/// admitted ticket in a [Completion](super::Completion). Drop an outstanding
/// ticket only after [Host::closed](super::Host::closed). Dropping it frees
/// its charge but wakes nothing and sends no answer.
pub struct Ticket(Arc<Flight>);
struct Flight {
    permit: Arc<Permit>,
    id: Box<str>,
    bytes: usize,
    method: Option<Method>,
}
impl Ticket {
    pub(super) fn message_limit(&self) -> usize {
        self.0.permit.budget.limits.wire.message_bytes as usize
    }
    /// Validated call ID.
    pub fn id(&self) -> &str {
        &self.0.id
    }
    /// Maximum owned job payload, excluding separately charged assemblies.
    pub fn bytes(&self) -> usize {
        self.0.bytes
    }
    /// None only for envelope refusals handled locally.
    pub fn method(&self) -> Option<Method> {
        self.0.method
    }
}

// Weak slots are bounded by calls. Only the driver inserts, and concurrent
// drops can only make more room. No lock or return channel on the engine.
#[derive(Default)]
pub(super) struct Flights(Vec<Weak<Flight>>);
impl Flights {
    pub fn fits(&self, limits: &HostLimits) -> bool {
        let mut bytes = limits.call_bytes;
        let mut count = limits.calls;
        for f in self.0.iter().filter_map(Weak::upgrade) {
            bytes -= f.bytes as u64;
            count -= 1;
        }
        count > 0 && bytes >= u64::from(limits.wire.message_bytes)
    }
    pub fn contains(&self, id: &str) -> bool {
        self.0
            .iter()
            .filter_map(Weak::upgrade)
            .any(|f| &*f.id == id)
    }
    pub fn issue(
        &mut self,
        connection: &Reservation,
        id: &str,
        bytes: usize,
        method: Option<Method>,
    ) -> Ticket {
        self.0.retain(|f| f.strong_count() > 0);
        let f = Arc::new(Flight {
            permit: connection.0.clone(),
            id: id.into(),
            bytes,
            method,
        });
        self.0.push(Arc::downgrade(&f));
        Ticket(f)
    }
}
