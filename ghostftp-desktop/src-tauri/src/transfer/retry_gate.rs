// Ghost FTP by Brendigo
use std::collections::HashMap;
use std::sync::{Arc, Weak};
use tokio::sync::{Mutex, OwnedMutexGuard};

/// Transfer-scoped admission gates. The registry lock is never held while
/// waiting for an individual transfer or performing I/O. Weak entries avoid
/// retaining a mutex for every historical transfer ID.
#[derive(Default)]
pub(super) struct RetryGates {
    entries: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl RetryGates {
    async fn gate(&self, id: &str) -> Arc<Mutex<()>> {
        let mut entries = self.entries.lock().await;
        entries.retain(|_, gate| gate.strong_count() > 0);
        if let Some(gate) = entries.get(id).and_then(Weak::upgrade) {
            return gate;
        }
        let gate = Arc::new(Mutex::new(()));
        entries.insert(id.to_owned(), Arc::downgrade(&gate));
        gate
    }

    pub(super) async fn lock(&self, id: &str) -> OwnedMutexGuard<()> {
        self.gate(id).await.lock_owned().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn retry_and_cancel_gate_serializes_same_id_not_unrelated_ids() {
        let gates = RetryGates::default();
        let held = gates.lock("transfer-a").await;
        let same = gates.gate("transfer-a").await;
        assert!(Arc::clone(&same).try_lock_owned().is_err());
        let other = gates.gate("transfer-b").await;
        assert!(!Arc::ptr_eq(&same, &other));
        assert!(other.try_lock_owned().is_ok());
        drop(held);
        assert!(same.try_lock_owned().is_ok());
    }

    #[tokio::test]
    async fn retired_transfer_gates_are_collected_without_replacing_live_gates() {
        let gates = RetryGates::default();
        let live = gates.gate("live").await;
        for i in 0..64 {
            let id = format!("retired-{i}");
            drop(gates.lock(&id).await);
        }
        let again = gates.gate("live").await;
        assert!(Arc::ptr_eq(&live, &again));
        assert_eq!(gates.entries.lock().await.len(), 1);
    }
}
