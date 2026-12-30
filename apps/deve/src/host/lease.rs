//! Only the I/O thread issues a lease. Its last copy returns exactly one
//! count, even for work that outlives the requesting connection.
use std::{path::Path, sync::Arc};
use tokio::sync::mpsc;

pub(super) type Key = Arc<Path>;

#[derive(Clone)]
pub(super) struct Lease(Arc<Return>);

struct Return {
    key: Key,
    tx: mpsc::UnboundedSender<Key>,
}

impl Lease {
    pub fn new(key: Key, tx: mpsc::UnboundedSender<Key>) -> Self {
        Self(Arc::new(Return { key, tx }))
    }

    pub fn key(&self) -> &Key {
        &self.0.key
    }

    #[cfg(test)]
    pub fn isolated() -> Self {
        Self::new(Arc::from(Path::new("/")), mpsc::unbounded_channel().0)
    }

    #[cfg(test)]
    pub fn alone(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

impl Drop for Return {
    fn drop(&mut self) {
        // The device may have ended. No transaction depends on this signal.
        let _ = self.tx.send(self.key.clone());
    }
}
