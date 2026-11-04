//! Cooperative worker ownership. Never abort a future with an installer or a
//! spawn_blocking transaction inside it: cancel, then wait for its guard.
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
pub async fn cancelled(cancel: &AtomicBool) {
    while !cancel.load(Ordering::Acquire) {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
#[derive(Clone)]
pub struct Jobs {
    inner: Arc<Mutex<HashMap<uuid::Uuid, Arc<AtomicBool>>>>,
    quitting: Arc<AtomicBool>,
}
impl Jobs {
    pub fn new(quitting: Arc<AtomicBool>) -> Self {
        Self {
            inner: Default::default(),
            quitting,
        }
    }
    pub fn register(&self, cancel: Arc<AtomicBool>) -> Result<Guard, String> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.quitting.load(Ordering::Acquire) {
            cancel.store(true, Ordering::Release);
            return Err("Application is shutting down".into());
        }
        let id = uuid::Uuid::new_v4();
        inner.insert(id, cancel);
        Ok(Guard {
            jobs: self.clone(),
            id,
        })
    }
    pub fn cancel_all(&self) {
        for c in self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
        {
            c.store(true, Ordering::Release);
        }
    }
    pub fn is_empty(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }
}
pub struct Guard {
    jobs: Jobs,
    id: uuid::Uuid,
}
impl Drop for Guard {
    fn drop(&mut self) {
        self.jobs
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.id);
    }
}
