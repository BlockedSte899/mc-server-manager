//! Explicit tray visibility, NOT service admission or process ownership.
//! Even generations are visible; every transition retires all old UI work,
//! including the visible -> hidden -> visible ABA case.
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct Visibility(AtomicU64);

impl Visibility {
    /// Called only on the UI thread after successful native show/hide.
    pub fn set(&self, visible: bool) {
        let old = self.0.load(Ordering::Acquire);
        if (old & 1 == 0) != visible {
            self.0.fetch_add(1, Ordering::AcqRel);
        }
    }
    pub fn ticket(&self) -> Option<u64> {
        let generation = self.0.load(Ordering::Acquire);
        (generation & 1 == 0).then_some(generation)
    }
    pub fn current(&self, ticket: u64) -> bool {
        self.ticket() == Some(ticket)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_visibility_is_noop_but_quick_restore_retires_old_work() {
        let visibility = Visibility::default();
        let before = visibility.ticket().unwrap();
        visibility.set(true);
        assert!(visibility.current(before));
        visibility.set(false);
        assert_eq!(visibility.ticket(), None);
        assert!(!visibility.current(before));
        visibility.set(false);
        visibility.set(true);
        let after = visibility.ticket().unwrap();
        assert_ne!(before, after);
        assert!(!visibility.current(before));
        visibility.set(true);
        assert!(visibility.current(after));
    }
}
