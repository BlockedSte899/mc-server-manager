//! Experimental TEST-ONLY intent/ownership prototype. NO native process adapter.
//!
//! Scope is an opaque capability, NOT directory/auth validation. Future ingress
//! must issue it only after existing origin/root/epoch/reservation checks.
//! Ready means "owned here", NOT RunningMap publication or Minecraft readiness.
//! No existing ProcessManager, GUI, CLI, automation or shutdown path uses this.
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{mpsc, Arc, Mutex, MutexGuard},
    time::Duration,
};

#[derive(Clone, Debug)]
pub(super) struct Scope(Arc<()>);
impl Scope {
    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Accepted launch-intent generation, NOT the native child/session identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Generation(u64);

#[derive(Clone, Debug)]
pub(super) struct Ticket {
    scope: Scope,
    generation: Generation,
}

/// Non-clone, one-use snapshot for a NEW user request, issued only after the
/// caller's current validation. This prototype does not implement authorization.
/// It expires on any newer accepted generation or scope, even after Idle ABA.
#[derive(Debug)]
pub(super) struct UserInterruptPermit {
    scope: Scope,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Idle,
    Queued,
    Preparing,
    Spawning,
    Owned,
    Ready,
    Reaping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Interrupt {
    Stop,
    Kill,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Stale,
    Busy,
    Quitting,
    Exhausted,
    Cancelled,
    Backend(String),
    Worker(String),
}

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub phase: Phase,
    pub generation: Option<Generation>,
    pub revoked: bool,
    /// Bookkeeping only. Stop and Kill use identical fake cleanup for now.
    pub kill_recorded: bool,
    pub quitting: bool,
    pub cleanup_error: Option<String>,
}

struct Active {
    ticket: Ticket,
    revoked: bool,
    kill_recorded: bool,
}

struct Model {
    scope: Scope,
    sequence: u64,
    active: Option<Active>,
    phase: Phase,
    quitting: bool,
    cleanup_error: Option<String>,
    wake: Option<mpsc::SyncSender<()>>,
}
impl Model {
    fn matches(&self, ticket: &Ticket) -> bool {
        self.scope.matches(&ticket.scope)
            && self.active.as_ref().is_some_and(|a| {
                a.ticket.generation == ticket.generation && a.ticket.scope.matches(&ticket.scope)
            })
    }
    fn live(&self, ticket: &Ticket) -> bool {
        self.matches(ticket) && !self.quitting && self.active.as_ref().is_some_and(|a| !a.revoked)
    }
    fn revoke(&mut self, interrupt: Interrupt) {
        if let Some(active) = &mut self.active {
            active.revoked = true;
            active.kill_recorded |= interrupt == Interrupt::Kill;
        }
        if self.phase == Phase::Queued {
            // No worker/resource exists yet. An independent future event can
            // be accepted; old queued tickets cannot remint their generation.
            self.active = None;
            self.phase = Phase::Idle;
        }
        if let Some(wake) = &self.wake {
            // A full one-slot channel already contains the required wakeup.
            let _ = wake.try_send(());
        }
    }
}

struct Shared(Mutex<Model>);
impl Shared {
    fn lock(&self) -> MutexGuard<'_, Model> {
        match self.0.lock() {
            Ok(model) => model,
            Err(poisoned) => {
                let mut model = poisoned.into_inner();
                model.quitting = true;
                model.revoke(Interrupt::Kill);
                model.cleanup_error = Some("intent lock poisoned".into());
                model
            }
        }
    }
    fn phase(&self, ticket: &Ticket, phase: Phase) {
        let mut model = self.lock();
        if model.matches(ticket) {
            model.phase = phase;
        }
    }
    fn live(&self, ticket: &Ticket) -> bool {
        self.lock().live(ticket)
    }
    fn finish(&self, ticket: &Ticket) {
        let mut model = self.lock();
        if model.matches(ticket) {
            model.active = None;
            model.phase = Phase::Idle;
            model.wake = None;
        }
    }
}

/// Backend must capture every created child immediately through `capture`.
/// Never hide a child/probe in prepare, an error, or an unwinding closure.
/// Cleanup methods borrow, never consume the child. `true` means REAPED.
/// Calls run off the caller thread and outside the intent mutex.
pub(super) trait Backend: Send + Sync + 'static {
    type Prepared: Send;
    type Child: Send;
    fn prepare(&self) -> Result<Self::Prepared, String>;
    fn spawn(&self, plan: Self::Prepared, slot: &mut ChildSlot<Self::Child>) -> Result<(), String>;
    fn setup(&self, child: &mut Self::Child) -> Result<(), String>;
    fn kill(&self, child: &mut Self::Child) -> Result<(), String>;
    fn try_reap(&self, child: &mut Self::Child) -> Result<bool, String>;
}

/// No extraction API: even spawn/setup failure or unwind leaves ownership here.
pub(super) struct ChildSlot<C>(Option<C>);
impl<C> ChildSlot<C> {
    pub fn capture(&mut self, spawn: impl FnOnce() -> Result<C, String>) -> Result<(), String> {
        if self.0.is_some() {
            return Err("child slot already occupied".into());
        }
        self.0 = Some(spawn()?);
        Ok(())
    }
}

pub(super) struct Waiters {
    pub ready: mpsc::Receiver<Result<Generation, Error>>,
    /// Sent only after reap (if any), guard drop and terminal model transition.
    pub drained: mpsc::Receiver<()>,
}

/// Test-only experiment, not a production manager or authorization boundary.
/// A future native coordinator MUST be rooted in, and drained by, CoreState.
/// Dropping either response receiver cannot cancel its private worker.
pub(super) struct Coordinator<B: Backend> {
    shared: Arc<Shared>,
    backend: Arc<B>,
}
impl<B: Backend> Coordinator<B> {
    pub fn new(backend: Arc<B>) -> Self {
        Self {
            backend,
            shared: Arc::new(Shared(Mutex::new(Model {
                scope: Scope(Arc::new(())),
                sequence: 0,
                active: None,
                phase: Phase::Idle,
                quitting: false,
                cleanup_error: None,
                wake: None,
            }))),
        }
    }
    pub fn scope(&self) -> Scope {
        self.shared.lock().scope.clone()
    }
    pub fn snapshot(&self) -> Snapshot {
        let model = self.shared.lock();
        Snapshot {
            phase: model.phase,
            generation: model.active.as_ref().map(|a| a.ticket.generation),
            revoked: model.active.as_ref().is_some_and(|a| a.revoked),
            kill_recorded: model.active.as_ref().is_some_and(|a| a.kill_recorded),
            quitting: model.quitting,
            cleanup_error: model.cleanup_error.clone(),
        }
    }
    pub fn accept(&self, scope: &Scope) -> Result<Ticket, Error> {
        let mut model = self.shared.lock();
        if !model.scope.matches(scope) {
            return Err(Error::Stale);
        }
        if model.quitting {
            return Err(Error::Quitting);
        }
        if model.phase != Phase::Idle {
            return Err(Error::Busy);
        }
        let sequence = model.sequence.checked_add(1).ok_or(Error::Exhausted)?;
        let ticket = Ticket {
            scope: scope.clone(),
            generation: Generation(sequence),
        };
        model.sequence = sequence;
        model.active = Some(Active {
            ticket: ticket.clone(),
            revoked: false,
            kill_recorded: false,
        });
        model.phase = Phase::Queued;
        model.cleanup_error = None;
        Ok(ticket)
    }
    /// Deferred/async actions MUST retain their original ticket. They must not
    /// turn an old action into a new user command by fetching the current scope.
    pub fn interrupt_ticket(&self, ticket: &Ticket, interrupt: Interrupt) -> Result<(), Error> {
        let mut model = self.shared.lock();
        if !model.matches(ticket) {
            return Err(Error::Stale);
        }
        model.revoke(interrupt);
        Ok(())
    }
    /// Explicit fresh admission for a NEW user Stop/Kill. Upstream current
    /// authorization/root/origin validation is outside this test prototype.
    /// An async continuation carries this permit, never refreshes it on failure.
    pub fn authorize_user_interrupt(&self, scope: &Scope) -> Result<UserInterruptPermit, Error> {
        let model = self.shared.lock();
        if !model.scope.matches(scope) {
            return Err(Error::Stale);
        }
        if model.quitting {
            return Err(Error::Quitting);
        }
        Ok(UserInterruptPermit {
            scope: scope.clone(),
            sequence: model.sequence,
        })
    }
    pub fn interrupt_user(
        &self,
        permit: UserInterruptPermit,
        interrupt: Interrupt,
    ) -> Result<(), Error> {
        let mut model = self.shared.lock();
        if !model.scope.matches(&permit.scope) || model.sequence != permit.sequence {
            return Err(Error::Stale);
        }
        if model.quitting {
            return Err(Error::Quitting);
        }
        model.revoke(interrupt);
        Ok(())
    }
    pub fn shutdown(&self) {
        let mut model = self.shared.lock();
        model.quitting = true;
        model.revoke(Interrupt::Kill);
    }
    /// Supersede a validation scope without reusing its identity (even A→B→A).
    /// Active worker/child ownership must drain first; no guard is bypassed.
    pub fn rebind(&self) -> Result<Scope, Error> {
        let mut model = self.shared.lock();
        if model.quitting {
            return Err(Error::Quitting);
        }
        if !matches!(model.phase, Phase::Idle | Phase::Queued) {
            return Err(Error::Busy);
        }
        model.revoke(Interrupt::Kill);
        model.scope = Scope(Arc::new(()));
        Ok(model.scope.clone())
    }
    pub fn start_owned<G: Send + 'static>(
        &self,
        ticket: Ticket,
        guard: G,
    ) -> Result<Waiters, Error> {
        self.start_with(ticket, guard, |work| {
            std::thread::Builder::new()
                .name("pending-launch".into())
                .spawn(work)
                .map(drop)
        })
    }
    fn start_with<G: Send + 'static>(
        &self,
        ticket: Ticket,
        guard: G,
        launch: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> Result<Waiters, Error> {
        // Launcher contract: Err means the closure never ran. The native
        // thread builder supplies this; tests can inject creation failure.
        let (wake, receive) = mpsc::sync_channel(1);
        {
            let mut model = self.shared.lock();
            if !model.live(&ticket) || model.phase != Phase::Queued {
                return Err(Error::Stale);
            }
            model.phase = Phase::Preparing;
            model.wake = Some(wake);
        }
        let (reply, ready) = mpsc::channel();
        let (done, drained) = mpsc::channel();
        let shared = self.shared.clone();
        let backend = self.backend.clone();
        let owned_ticket = ticket.clone();
        // The handle is never exposed for cancellation. Guard and child remain
        // worker-owned through every retry; no UI/global lock spans backend IO.
        match launch(Box::new(move || {
            run_owned(shared, backend, owned_ticket, guard, receive, reply, done);
        })) {
            Ok(()) => Ok(Waiters { ready, drained }),
            Err(error) => {
                // The unstarted closure has dropped its guard; no backend ran.
                self.shared.finish(&ticket);
                Err(Error::Worker(error.to_string()))
            }
        }
    }
}
impl<B: Backend> Drop for Coordinator<B> {
    fn drop(&mut self) {
        // The worker holds Shared, not Coordinator: last controller drop wakes
        // cleanup, rather than dropping a live child or waiting on the UI thread.
        self.shutdown();
    }
}

fn checked<T>(operation: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(operation)).unwrap_or_else(|_| Err("backend unwound".into()))
}

fn run_owned<B: Backend, G>(
    shared: Arc<Shared>,
    backend: Arc<B>,
    ticket: Ticket,
    guard: G,
    receive: mpsc::Receiver<()>,
    reply: mpsc::Sender<Result<Generation, Error>>,
    done: mpsc::Sender<()>,
) {
    let mut slot = ChildSlot(None);
    let result = (|| {
        if !shared.live(&ticket) {
            return Err(Error::Cancelled);
        }
        let plan = checked(|| backend.prepare()).map_err(Error::Backend)?;
        {
            let mut model = shared.lock();
            if !model.live(&ticket) {
                return Err(Error::Cancelled);
            }
            model.phase = Phase::Spawning; // linearized claim, BEFORE spawn
        }
        checked(|| backend.spawn(plan, &mut slot)).map_err(Error::Backend)?;
        shared.phase(&ticket, Phase::Owned);
        if !shared.live(&ticket) {
            return Err(Error::Cancelled);
        }
        let child = slot
            .0
            .as_mut()
            .ok_or_else(|| Error::Backend("missing child".into()))?;
        checked(|| backend.setup(child)).map_err(Error::Backend)?;
        let mut model = shared.lock();
        if !model.live(&ticket) {
            return Err(Error::Cancelled);
        }
        model.phase = Phase::Ready; // owned in THIS registry, not RunningMap
        Ok(ticket.generation)
    })();
    let pending_error = match result {
        Ok(generation) => {
            let _ = reply.send(Ok(generation));
            while shared.live(&ticket) {
                if receive.recv().is_err() {
                    break;
                }
            }
            None
        }
        Err(error) => Some(error),
    };
    if let Some(child) = slot.0.as_mut() {
        shared.phase(&ticket, Phase::Reaping);
        loop {
            let kill = checked(|| backend.kill(child));
            let reaped = checked(|| backend.try_reap(child));
            if matches!(&reaped, Ok(true)) {
                break;
            }
            let error = reaped.err().or_else(|| kill.err());
            if let Some(error) = error {
                shared.lock().cleanup_error = Some(error);
            }
            // Retry policy only, never a child abandonment deadline. Tests
            // order attempts using backend barriers, not these timer intervals.
            let _ = receive.recv_timeout(Duration::from_millis(20));
        }
    }
    drop(slot);
    drop(guard);
    shared.finish(&ticket);
    if let Some(error) = pending_error {
        let _ = reply.send(Err(error));
    }
    let _ = done.send(());
}

#[cfg(test)]
mod tests;
