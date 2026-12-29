//! A quiet session may release its store. Once a difference has been
//! observed, even restoring the old tip cannot cancel the wake.
use deve_ledger::store::DeliveryPosition;

pub(super) fn can_park(quiet: bool, complete: bool, gap: bool) -> bool {
    quiet && complete && !gap
}

#[derive(Clone, Copy, Debug)]
pub(in crate::host) struct Parked(Option<DeliveryPosition>);

impl Parked {
    pub fn at(confirmed: DeliveryPosition) -> Self {
        Self(Some(confirmed))
    }

    pub fn wake(&mut self, tip: DeliveryPosition) -> bool {
        if self.0 != Some(tip) {
            self.0 = None;
        }
        self.0.is_none()
    }
}

#[test]
fn quiet_is_not_enough_and_wake_is_sticky() {
    for bits in 0..8 {
        assert_eq!(
            can_park(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0),
            bits == 3
        );
    }
    let p = DeliveryPosition {
        generation: [0; 16],
        number: 1,
        fingerprint: [0; 32],
    };
    for q in [
        DeliveryPosition {
            generation: [1; 16],
            ..p
        },
        DeliveryPosition { number: 2, ..p },
        DeliveryPosition {
            fingerprint: [1; 32],
            ..p
        },
    ] {
        let mut peer = Parked::at(p);
        assert!(!peer.wake(p));
        assert!(peer.wake(q));
        assert!(peer.wake(p));
    }
}
