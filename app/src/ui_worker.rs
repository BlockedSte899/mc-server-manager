//! One worker + one replaceable pending job. No per-keystroke/per-row task fanout.
use std::sync::{Arc, Condvar, Mutex};

struct State<J> {
    pending: Option<(u64, J)>,
    serial: u64,
    stopped: bool,
}
struct Shared<J> {
    state: Mutex<State<J>>,
    wake: Condvar,
}
struct Owner<J>(Arc<Shared<J>>);
impl<J> Drop for Owner<J> {
    fn drop(&mut self) {
        let mut s = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.stopped = true;
        s.pending = None;
        self.0.wake.notify_one();
    }
}
pub(crate) struct LatestWorker<J>(Arc<Owner<J>>);
impl<J> Clone for LatestWorker<J> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
pub(crate) struct Context<J>(Arc<Shared<J>>);
impl<J> Clone for Context<J> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}
impl<J: Send + 'static> Context<J> {
    pub fn current(&self, serial: u64) -> bool {
        let s = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        !s.stopped && s.serial == serial
    }
    pub fn stopped(&self) -> bool {
        self.0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stopped
    }
    /// At most one UI delivery waits in the event queue. Never wait on UI.
    pub fn deliver(&self, serial: u64, apply: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let ctx = self.clone();
        if slint::invoke_from_event_loop(move || {
            if ctx.current(serial) {
                apply();
            }
            let _ = tx.send(());
        })
        .is_err()
        {
            return;
        }
        loop {
            match rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) if self.stopped() => break,
                _ => {}
            }
        }
    }
}

impl<J: Send + 'static> LatestWorker<J> {
    pub fn new(
        name: &str,
        work: impl Fn(u64, J, &Context<J>) + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                pending: None,
                serial: 0,
                stopped: false,
            }),
            wake: Condvar::new(),
        });
        let context = Context(shared.clone());
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || loop {
                let job = {
                    let mut s = context
                        .0
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    while !s.stopped && s.pending.is_none() {
                        s = context
                            .0
                            .wake
                            .wait(s)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    if s.stopped {
                        return;
                    }
                    s.pending.take()
                };
                if let Some((serial, job)) = job {
                    work(serial, job, &context);
                }
            })?;
        Ok(Self(Arc::new(Owner(shared))))
    }
    pub fn submit(&self, job: J) -> u64 {
        let mut s = self
            .0
             .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.serial = s.serial.wrapping_add(1);
        let serial = s.serial;
        s.pending = Some((serial, job));
        self.0 .0.wake.notify_one();
        serial
    }
    pub fn cancel(&self) {
        let mut s = self
            .0
             .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.serial = s.serial.wrapping_add(1);
        s.pending = None;
    }
    pub fn shutdown(&self) {
        let mut s = self
            .0
             .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        s.stopped = true;
        s.pending = None;
        self.0 .0.wake.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_pending_work_and_invalidates_old_results() {
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let wait = gate.clone();
        let worker = LatestWorker::new("latest-worker-test", move |serial, n: u32, ctx| {
            started_tx.send(n).unwrap();
            if n == 1 {
                let mut open = wait.0.lock().unwrap();
                while !*open {
                    open = wait.1.wait(open).unwrap();
                }
            }
            if ctx.current(serial) {
                done_tx.send(n).unwrap();
            }
        })
        .unwrap();
        worker.submit(1);
        assert_eq!(
            started_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
            1
        );
        worker.submit(2);
        worker.submit(3);
        *gate.0.lock().unwrap() = true;
        gate.1.notify_one();
        assert_eq!(
            started_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
            3
        );
        assert_eq!(
            done_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap(),
            3
        );
        worker.cancel();
        drop(worker);
    }
}
