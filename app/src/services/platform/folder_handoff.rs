//! One isolated native request at a time, with bounded caller waiting.
//! A timeout is an unknown outcome, not cancellation or permission to retry.
use std::{
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, TryRecvError},
        Mutex, TryLockError,
    },
    time::Duration,
};

type Completion = Result<(), String>;
type Pending = Mutex<Option<Receiver<Completion>>>;
const PENDING: &str = "A Windows folder request is still pending; no new request was started.";
const TIMED_OUT: &str = "Windows folder opener did not respond within 10 seconds. Outcome unknown; the request was not cancelled and may still open the folder. No automatic retry.";
const DISCONNECTED: &str =
    "Windows folder opener worker ended without a result. Outcome unknown; no automatic retry.";

#[cfg(windows)]
pub(super) fn run(work: impl FnOnce() -> Completion + Send + 'static) -> Completion {
    static SLOT: Pending = Mutex::new(None);
    run_with(&SLOT, Duration::from_secs(10), work)
}

fn run_with(
    slot: &Pending,
    timeout: Duration,
    work: impl FnOnce() -> Completion + Send + 'static,
) -> Completion {
    // Never queue more callers behind a stalled native handler. The worker
    // itself does not acquire this lock; a caller holds it only for a bounded wait.
    let mut pending = match slot.try_lock() {
        Ok(pending) => pending,
        Err(TryLockError::WouldBlock) => return Err(PENDING.into()),
        Err(TryLockError::Poisoned(_)) => {
            return Err(
                "Windows folder opener state is unavailable; no request was started.".into(),
            )
        }
    };
    if let Some(receiver) = pending.as_ref() {
        match receiver.try_recv() {
            Err(TryRecvError::Empty) => return Err(PENDING.into()),
            Err(TryRecvError::Disconnected) => {
                *pending = None;
                return Err(DISCONNECTED.into());
            }
            Ok(result) => {
                *pending = None;
                // Preserve late diagnostics instead of losing them when the
                // original caller times out. This click must not open another
                // folder (possibly a different selection) as an implicit retry.
                return Err(match result {
                    Ok(()) => "The previous Windows folder request was accepted after the caller timed out. No new request was started.".into(),
                    Err(error) => format!("The previous Windows folder request finished after the caller timed out: {error}. No new request was started."),
                });
            }
        }
    }
    let (sender, receiver) = mpsc::sync_channel(1);
    // A fresh native thread, not a reused Tokio blocking thread: COM apartment
    // ownership and cleanup are wholly inside work(), on this one thread.
    // Do not join or terminate it on timeout; native Shell work is not safely
    // cancellable here. The single retained receiver bounds outstanding work.
    let _worker = std::thread::Builder::new()
        .name("windows-folder-handoff".into())
        .spawn(move || {
            let _ = sender.send(work());
        })
        .map_err(|error| format!("Could not start Windows folder opener worker: {error}"))?;
    match receiver.recv_timeout(timeout) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            *pending = Some(receiver);
            Err(TIMED_OUT.into())
        }
        Err(RecvTimeoutError::Disconnected) => Err(DISCONNECTED.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_work_preserves_success_and_real_failure() {
        let slot = Mutex::new(None);
        for result in [Ok(()), Err("native failure 1155, hInstApp=31".into())] {
            let expected = result.clone();
            assert_eq!(
                run_with(&slot, Duration::from_secs(2), move || result),
                expected
            );
        }
        assert!(slot.lock().unwrap().is_none());
    }

    #[test]
    fn timeout_retains_late_error_and_refuses_additional_work() {
        let slot = Mutex::new(None);
        let (release, wait) = mpsc::sync_channel(1);
        let error = "native failure after timeout".to_string();
        let late = error.clone();
        assert_eq!(
            run_with(&slot, Duration::ZERO, move || {
                wait.recv().unwrap();
                Err(late)
            }),
            Err(TIMED_OUT.into())
        );
        assert_eq!(
            run_with(&slot, Duration::ZERO, || panic!("must not start")),
            Err(PENDING.into())
        );
        release.send(()).unwrap();
        // Observe the result retained after the original caller's timeout.
        // No Shell, COM or native programs are used by this test.
        let mut pending = slot.lock().unwrap();
        assert_eq!(
            pending
                .take()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap(),
            Err(error)
        );
    }

    #[test]
    fn late_completions_are_reported_without_a_new_native_request() {
        for result in [Ok(()), Err("Win32=5, hInstApp=5".into())] {
            let (sender, receiver) = mpsc::sync_channel(1);
            sender.send(result.clone()).unwrap();
            let slot = Mutex::new(Some(receiver));
            let message = run_with(&slot, Duration::ZERO, || panic!("must not start")).unwrap_err();
            assert!(message.contains("No new request was started"));
            match result {
                Ok(()) => assert!(message.contains("was accepted")),
                Err(error) => assert!(message.contains(&error)),
            }
            assert!(slot.lock().unwrap().is_none());
        }
    }

    #[test]
    fn busy_or_disconnected_worker_is_not_success_or_automatic_retry() {
        let slot = Mutex::new(None);
        let guard = slot.lock().unwrap();
        assert_eq!(
            run_with(&slot, Duration::ZERO, || panic!("must not start")),
            Err(PENDING.into())
        );
        drop(guard);
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(sender);
        *slot.lock().unwrap() = Some(receiver);
        assert_eq!(
            run_with(&slot, Duration::ZERO, || panic!("must not start")),
            Err(DISCONNECTED.into())
        );
        assert!(slot.lock().unwrap().is_none());
    }
}
