//! Exercise the actual build-script worker without Slint, a display or OS APIs.
#[path = "../build_support.rs"]
mod build_support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

#[test]
fn build_runs_once_on_named_worker_and_finishes_before_return() -> std::io::Result<()> {
    // This is the same constant passed to Builder::stack_size by the helper.
    assert_eq!(build_support::BUILD_STACK_SIZE, 16 * 1024 * 1024);
    let caller = thread::current().id();
    let completed = Arc::new(AtomicUsize::new(0));
    let worker_completed = Arc::clone(&completed);
    build_support::run_build(move || {
        assert_ne!(thread::current().id(), caller);
        assert_eq!(thread::current().name(), Some("slint-build"));
        worker_completed.fetch_add(1, Ordering::Release);
    })?;
    assert_eq!(completed.load(Ordering::Acquire), 1);
    Ok(())
}

#[test]
fn worker_panic_propagates_with_original_payload() {
    #[derive(Debug, PartialEq)]
    struct CompilerFailure(u32);

    let result = std::panic::catch_unwind(|| {
        build_support::run_build(|| std::panic::panic_any(CompilerFailure(42)))
    });
    let payload = result.expect_err("worker panic must not become build success or an I/O error");
    assert_eq!(
        payload.downcast_ref::<CompilerFailure>(),
        Some(&CompilerFailure(42))
    );
}

#[test]
fn small_stack_caller_can_run_the_larger_stack_build_worker() -> std::io::Result<()> {
    // No deliberate overflow or platform-specific stack probing: exercise a
    // genuinely small caller and the production helper's explicit stack policy.
    let caller = thread::Builder::new()
        .name("small-build-caller".into())
        .stack_size(128 * 1024)
        .spawn(|| {
            let caller_id = thread::current().id();
            build_support::run_build(move || {
                assert_ne!(thread::current().id(), caller_id);
                assert_eq!(thread::current().name(), Some("slint-build"));
            })
        })?;
    match caller.join() {
        Ok(result) => result,
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
