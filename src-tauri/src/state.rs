use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const BUSY_ERR: &str = "Already working, wait for it to finish.";

/// RAII guard that resets an atomic busy flag when dropped.
pub(crate) struct BusyGuard(Arc<AtomicBool>);

impl BusyGuard {
    pub(crate) fn try_acquire(flag: &Arc<AtomicBool>) -> Result<Self, String> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self(Arc::clone(flag)))
            .map_err(|_| BUSY_ERR.to_string())
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}
