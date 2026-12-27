use super::{CommitInfo, DeliveryPosition, DeliveryState, ReadRows, Result, TAG};
use sha2::{Digest, Sha256};

impl CommitInfo {
    /// Check the complete ordered admission list before any version filtering.
    pub fn follows(&self, previous: DeliveryPosition) -> bool {
        let mut hash = Sha256::new();
        hash.update(TAG);
        hash.update(previous.fingerprint);
        hash.update(self.number.to_be_bytes());
        hash.update((self.admissions.len() as u64).to_be_bytes());
        for admission in &self.admissions {
            hash.update(admission.id.0);
        }
        self.generation == previous.generation
            && previous.number.checked_add(1) == Some(self.number)
            && !self.admissions.is_empty()
            && self.fingerprint == <[u8; 32]>::from(hash.finalize())
    }
}

pub(in crate::store) fn tip(rows: &ReadRows) -> Result<DeliveryPosition> {
    let state = DeliveryState::read(rows)?;
    Ok(DeliveryPosition {
        generation: state.generation,
        number: state.tip,
        fingerprint: state.fingerprint(rows, state.tip)?,
    })
}
