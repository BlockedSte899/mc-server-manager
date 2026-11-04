//! Build-script-only stack policy, shared with its regression tests.

pub const BUILD_STACK_SIZE: usize = 16 * 1024 * 1024;

/// Keep the whole Slint build off the small Windows/MSVC main-thread stack.
/// Construct compiler configuration inside `build`, not on the calling thread.
/// This runs on every host so ordinary Linux checks exercise the same path.
pub fn run_build(build: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    let worker = std::thread::Builder::new()
        .name("slint-build".into())
        .stack_size(BUILD_STACK_SIZE)
        .spawn(build)?;

    // Never report success before generated files/directives are complete, and
    // preserve the original compiler panic rather than swallowing its failure.
    match worker.join() {
        Ok(()) => Ok(()),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
