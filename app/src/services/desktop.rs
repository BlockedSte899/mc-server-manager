//! Pure desktop lifecycle decisions. No Slint or OS dependency.
#[derive(Debug, Default)]
pub struct Lifecycle {
    pub enabled: bool,
    pub ready: bool,
    pub generation: u64,
    pub quitting: bool,
}
impl Lifecycle {
    pub fn reconfigure(&mut self, enabled: bool) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.enabled = enabled;
        self.ready = false;
        self.generation
    }
    pub fn acknowledge(&mut self, generation: u64, ready: bool) -> bool {
        if self.quitting || !self.enabled || generation != self.generation {
            return false;
        }
        self.ready = ready;
        true
    }
    pub fn close_hides(&self) -> bool {
        self.enabled && self.ready && !self.quitting
    }
    pub fn begin_quit(&mut self) -> bool {
        if self.quitting {
            return false;
        }
        self.quitting = true;
        self.ready = false;
        self.generation = self.generation.wrapping_add(1);
        true
    }
    pub fn accepts(&self, generation: u64) -> bool {
        !self.quitting && self.enabled && self.generation == generation
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_never_hides_without_confirmed_current_host() {
        let mut s = Lifecycle::default();
        assert!(!s.close_hides());
        let old = s.reconfigure(true);
        assert!(!s.close_hides());
        assert!(s.acknowledge(old, true));
        assert!(s.close_hides());
        s.reconfigure(false);
        assert!(!s.acknowledge(old, true));
        assert!(!s.accepts(old));
        assert!(!s.close_hides());
        let new = s.reconfigure(true);
        assert!(!s.acknowledge(old, true));
        assert!(s.acknowledge(new, true));
        assert!(s.acknowledge(new, false));
        assert!(!s.close_hides());
        assert!(s.begin_quit());
        assert!(!s.begin_quit());
        assert!(!s.acknowledge(new, true));
    }
}
