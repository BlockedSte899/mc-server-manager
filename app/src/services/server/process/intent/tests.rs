//! Experimental prototype tests: model checks and fake-resource worker cases.
//! No Java/shell/OS child, settings, filesystem, GUI, network or production IPC.
use super::*;
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

const BOUND: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Point {
    Prepare,
    Spawn,
    Setup,
    Reap,
}

struct Pause {
    arrived: mpsc::SyncSender<()>,
    release: mpsc::Receiver<()>,
}
struct Gate {
    arrived: mpsc::Receiver<()>,
    release: mpsc::SyncSender<()>,
}
impl Gate {
    fn entered(&self) {
        self.arrived
            .recv_timeout(BOUND)
            .expect("backend gate was not reached");
    }
    fn release(self) {
        self.release.send(()).expect("backend gate disappeared");
    }
}

#[derive(Default)]
struct Counts {
    spawned: AtomicUsize,
    killed: AtomicUsize,
    reaped: AtomicUsize,
    live: AtomicUsize,
    bad_drop: AtomicUsize,
    guards: AtomicUsize,
}
struct Child {
    counts: Arc<Counts>,
    reaped: bool,
}
impl Drop for Child {
    fn drop(&mut self) {
        if !self.reaped {
            self.counts.bad_drop.fetch_add(1, Ordering::SeqCst);
        }
        self.counts.live.fetch_sub(1, Ordering::SeqCst);
    }
}
struct Guard(Arc<Counts>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.guards.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Fake {
    counts: Arc<Counts>,
    hooks: Mutex<HashMap<Point, VecDeque<Pause>>>,
    fail_prepare: bool,
    fail_spawn: bool,
    unwind_after_capture: bool,
    fail_setup: bool,
    reap_errors: AtomicUsize,
    kill_errors: AtomicUsize,
}
impl Fake {
    fn gate(&self, point: Point) -> Gate {
        let (arrived, observed) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        self.hooks
            .lock()
            .unwrap()
            .entry(point)
            .or_default()
            .push_back(Pause {
                arrived,
                release: wait,
            });
        Gate {
            arrived: observed,
            release,
        }
    }
    fn pause(&self, point: Point) {
        let pause = self
            .hooks
            .lock()
            .unwrap()
            .get_mut(&point)
            .and_then(VecDeque::pop_front);
        if let Some(pause) = pause {
            pause.arrived.send(()).unwrap();
            pause
                .release
                .recv_timeout(BOUND)
                .expect("test did not release backend gate");
        }
    }
    fn drained(&self, waiters: &Waiters, owner: &Coordinator<Self>) {
        waiters
            .drained
            .recv_timeout(BOUND)
            .expect("owner did not drain");
        assert_eq!(owner.snapshot().phase, Phase::Idle);
        assert_eq!(self.counts.live.load(Ordering::SeqCst), 0);
        assert_eq!(self.counts.bad_drop.load(Ordering::SeqCst), 0);
        assert_eq!(self.counts.guards.load(Ordering::SeqCst), 1);
    }
}
fn fail_once(counter: &AtomicUsize) -> bool {
    let mut current = counter.load(Ordering::SeqCst);
    loop {
        let Some(next) = current.checked_sub(1) else {
            return false;
        };
        match counter.compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(observed) => current = observed,
        }
    }
}
impl Backend for Fake {
    type Prepared = ();
    type Child = Child;
    fn prepare(&self) -> Result<(), String> {
        self.pause(Point::Prepare);
        if self.fail_prepare {
            Err("prepare failed".into())
        } else {
            Ok(())
        }
    }
    fn spawn(&self, _: (), slot: &mut ChildSlot<Child>) -> Result<(), String> {
        self.pause(Point::Spawn); // in-flight claim, before child return
        if self.fail_spawn {
            return Err("spawn failed".into());
        }
        slot.capture(|| {
            self.counts.spawned.fetch_add(1, Ordering::SeqCst);
            self.counts.live.fetch_add(1, Ordering::SeqCst);
            Ok(Child {
                counts: self.counts.clone(),
                reaped: false,
            })
        })?;
        assert!(!self.unwind_after_capture, "injected post-capture unwind");
        Ok(())
    }
    fn setup(&self, _: &mut Child) -> Result<(), String> {
        self.pause(Point::Setup); // actual fake child already owned
        if self.fail_setup {
            Err("setup failed".into())
        } else {
            Ok(())
        }
    }
    fn kill(&self, _: &mut Child) -> Result<(), String> {
        self.counts.killed.fetch_add(1, Ordering::SeqCst);
        if fail_once(&self.kill_errors) {
            Err("kill failed".into())
        } else {
            Ok(())
        }
    }
    fn try_reap(&self, child: &mut Child) -> Result<bool, String> {
        self.pause(Point::Reap);
        if fail_once(&self.reap_errors) {
            return Err("reap failed".into());
        }
        child.reaped = true;
        self.counts.reaped.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }
}
fn start(owner: &Coordinator<Fake>, fake: &Arc<Fake>) -> Waiters {
    let ticket = owner.accept(&owner.scope()).unwrap();
    owner
        .start_owned(ticket, Guard(fake.counts.clone()))
        .unwrap()
}

struct RegisteredLaunch {
    ticket: Ticket,
    cancel: Arc<AtomicBool>,
    waiters: Waiters,
}

// Test seam only: real Jobs ownership + fake child. This is NOT the native
// publisher, a reservation/root check, or a CoreState shutdown integration.
fn start_registered(
    owner: &Coordinator<Fake>,
    fake: &Arc<Fake>,
    jobs: &crate::services::lifecycle::Jobs,
) -> Result<RegisteredLaunch, Error> {
    let cancel = Arc::new(AtomicBool::new(false));
    let job = jobs.register(cancel.clone()).map_err(|_| Error::Quitting)?;
    // If model acceptance rejects, the provisional real Jobs guard drops here.
    let ticket = owner.accept(&owner.scope())?;
    let waiters = owner.start_owned(ticket.clone(), (Guard(fake.counts.clone()), job))?;
    Ok(RegisteredLaunch {
        ticket,
        cancel,
        waiters,
    })
}

// Simulates a NEW currently validated user request, not OS/user authorization.
// Old async work must use interrupt_ticket, never this fresh-admission helper.
fn user_interrupt(
    owner: &Coordinator<Fake>,
    scope: &Scope,
    interrupt: Interrupt,
) -> Result<(), Error> {
    let permit = owner.authorize_user_interrupt(scope)?;
    owner.interrupt_user(permit, interrupt)
}

fn queued_event<T: Send + 'static>(
    event: impl FnOnce() -> T + Send + 'static,
) -> (mpsc::SyncSender<()>, mpsc::Receiver<T>) {
    let (release, wait) = mpsc::sync_channel(1);
    let (queued, observed) = mpsc::sync_channel(1);
    let (answer, result) = mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            queued.send(()).unwrap();
            wait.recv_timeout(BOUND).expect("event was not released");
            assert!(answer.send(event()).is_ok(), "event observer disappeared");
        })
        .map(drop)
        .unwrap();
    observed.recv_timeout(BOUND).expect("event was not queued");
    (release, result)
}

#[test]
fn queued_stop_revokes_old_ticket_but_not_an_independent_future_event() {
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let scope = owner.scope();
    let old = owner.accept(&scope).unwrap();
    let old_generation = old.generation;
    owner.interrupt_ticket(&old, Interrupt::Stop).unwrap();
    assert!(matches!(owner.start_owned(old, ()), Err(Error::Stale)));
    let future = owner.accept(&scope).unwrap();
    let generation = future.generation;
    assert_ne!(generation, old_generation);
    let waiters = owner
        .start_owned(future, Guard(fake.counts.clone()))
        .unwrap();
    assert_eq!(waiters.ready.recv_timeout(BOUND).unwrap(), Ok(generation));
    user_interrupt(&owner, &scope, Interrupt::Stop).unwrap();
    fake.drained(&waiters, &owner);
}

#[test]
fn stop_and_kill_at_prepare_spawn_and_owned_setup_cannot_revive_launch() {
    for interrupt in [Interrupt::Stop, Interrupt::Kill] {
        for point in [Point::Prepare, Point::Spawn, Point::Setup] {
            let fake = Arc::new(Fake::default());
            let gate = fake.gate(point);
            let owner = Coordinator::new(fake.clone());
            let waiters = start(&owner, &fake);
            gate.entered();
            user_interrupt(&owner, &owner.scope(), interrupt).unwrap();
            assert!(owner.snapshot().revoked);
            assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
            assert_eq!(owner.accept(&owner.scope()).unwrap_err(), Error::Busy);
            gate.release();
            assert_eq!(
                waiters.ready.recv_timeout(BOUND).unwrap(),
                Err(Error::Cancelled)
            );
            fake.drained(&waiters, &owner);
            let expected = usize::from(point != Point::Prepare);
            assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), expected);
            assert_eq!(fake.counts.reaped.load(Ordering::SeqCst), expected);
        }
    }
}

#[test]
fn timeout_and_disconnected_reply_waiters_do_not_cancel_owned_work() {
    for disconnect in [false, true] {
        let fake = Arc::new(Fake::default());
        let prepare = fake.gate(Point::Prepare);
        let setup = fake.gate(Point::Setup);
        let owner = Coordinator::new(fake.clone());
        let waiters = start(&owner, &fake);
        prepare.entered();
        assert!(matches!(
            waiters.ready.recv_timeout(Duration::ZERO),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        let Waiters { ready, drained } = waiters;
        if disconnect {
            drop(ready);
            prepare.release();
            setup.entered();
            assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
            assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
            user_interrupt(&owner, &owner.scope(), Interrupt::Kill).unwrap();
            setup.release();
        } else {
            // A timed-out receiver can still receive the real Ready later.
            assert!(!owner.snapshot().revoked);
            prepare.release();
            setup.entered();
            setup.release();
            ready.recv_timeout(BOUND).unwrap().unwrap();
            user_interrupt(&owner, &owner.scope(), Interrupt::Kill).unwrap();
        }
        drained.recv_timeout(BOUND).unwrap();
        assert_eq!(fake.counts.reaped.load(Ordering::SeqCst), 1);
        assert_eq!(fake.counts.bad_drop.load(Ordering::SeqCst), 0);
        assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn failed_cleanup_retains_child_guard_and_generation_until_actual_reap() {
    let fake = Arc::new(Fake::default());
    fake.reap_errors.store(1, Ordering::SeqCst);
    fake.kill_errors.store(1, Ordering::SeqCst);
    let first = fake.gate(Point::Reap);
    let second = fake.gate(Point::Reap);
    let owner = Coordinator::new(fake.clone());
    let waiters = start(&owner, &fake);
    let generation = waiters.ready.recv_timeout(BOUND).unwrap().unwrap();
    user_interrupt(&owner, &owner.scope(), Interrupt::Kill).unwrap();
    user_interrupt(&owner, &owner.scope(), Interrupt::Stop).unwrap();
    first.entered();
    first.release();
    second.entered(); // previous failed attempt was recorded, not a timed sleep
    let snapshot = owner.snapshot();
    assert_eq!(snapshot.phase, Phase::Reaping);
    assert_eq!(snapshot.generation, Some(generation));
    // Metadata monotonicity only: distinct graceful/force behavior is NOT implemented.
    assert!(snapshot.kill_recorded && snapshot.revoked);
    assert_eq!(snapshot.cleanup_error.as_deref(), Some("reap failed"));
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
    assert!(matches!(
        waiters.drained.recv_timeout(Duration::ZERO),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(owner.rebind().unwrap_err(), Error::Busy);
    assert_eq!(owner.accept(&owner.scope()).unwrap_err(), Error::Busy);
    second.release();
    fake.drained(&waiters, &owner);
}

#[test]
fn prepare_spawn_setup_errors_and_post_capture_unwind_use_owned_cleanup() {
    for mode in 0..4 {
        let fake = Arc::new(Fake {
            fail_prepare: mode == 0,
            fail_spawn: mode == 1,
            fail_setup: mode == 2,
            unwind_after_capture: mode == 3,
            ..Default::default()
        });
        let cleanup = if mode >= 2 {
            Some(fake.gate(Point::Reap))
        } else {
            None
        };
        let owner = Coordinator::new(fake.clone());
        let waiters = start(&owner, &fake);
        if let Some(cleanup) = cleanup {
            cleanup.entered();
            assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
            assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
            assert!(matches!(
                waiters.ready.recv_timeout(Duration::ZERO),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            cleanup.release();
        }
        match waiters.ready.recv_timeout(BOUND).unwrap() {
            Err(Error::Backend(message)) => assert!(!message.is_empty()),
            other => panic!("expected backend failure, got {other:?}"),
        }
        fake.drained(&waiters, &owner);
        assert_eq!(
            fake.counts.reaped.load(Ordering::SeqCst),
            usize::from(mode >= 2)
        );
    }
}

#[test]
fn shutdown_and_last_controller_drop_drain_in_flight_child() {
    for point in [Point::Prepare, Point::Spawn, Point::Setup] {
        for drop_controller in [false, true] {
            let fake = Arc::new(Fake::default());
            let gate = fake.gate(point);
            let owner = Coordinator::new(fake.clone());
            let waiters = start(&owner, &fake);
            gate.entered();
            if drop_controller {
                drop(owner);
            } else {
                owner.shutdown();
                assert!(owner.snapshot().quitting);
                assert_eq!(owner.accept(&owner.scope()).unwrap_err(), Error::Quitting);
            }
            gate.release();
            assert_eq!(
                waiters.ready.recv_timeout(BOUND).unwrap(),
                Err(Error::Cancelled)
            );
            waiters.drained.recv_timeout(BOUND).unwrap();
            assert_eq!(fake.counts.live.load(Ordering::SeqCst), 0);
            assert_eq!(fake.counts.bad_drop.load(Ordering::SeqCst), 0);
            assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn shutdown_ready_owner_waits_for_reap_before_releasing_guard() {
    let fake = Arc::new(Fake::default());
    let gate = fake.gate(Point::Reap);
    let owner = Coordinator::new(fake.clone());
    let waiters = start(&owner, &fake);
    waiters.ready.recv_timeout(BOUND).unwrap().unwrap();
    owner.shutdown();
    gate.entered();
    assert!(owner.snapshot().quitting);
    assert_eq!(owner.snapshot().phase, Phase::Reaping);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
    gate.release();
    fake.drained(&waiters, &owner);
}

#[test]
fn occupied_child_slot_rejects_second_spawn_before_calling_backend() {
    let fake = Fake::default();
    let mut slot = ChildSlot(None);
    fake.spawn((), &mut slot).unwrap();
    assert!(slot
        .capture(|| panic!("second spawn must not execute"))
        .is_err());
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 1);
    assert!(fake.try_reap(slot.0.as_mut().unwrap()).unwrap());
    drop(slot);
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 0);
    assert_eq!(fake.counts.bad_drop.load(Ordering::SeqCst), 0);
}

#[test]
fn scope_aba_and_foreign_commands_cannot_revoke_replacement() {
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let old_scope = owner.scope();
    let old = owner.accept(&old_scope).unwrap();
    owner.rebind().unwrap();
    let replacement = owner.rebind().unwrap(); // opaque A→B→A validation scope
    assert!(!old_scope.matches(&replacement));
    assert!(matches!(owner.start_owned(old, ()), Err(Error::Stale)));
    let waiters = start(&owner, &fake);
    let generation = waiters.ready.recv_timeout(BOUND).unwrap().unwrap();
    assert_eq!(
        user_interrupt(&owner, &old_scope, Interrupt::Kill),
        Err(Error::Stale)
    );
    assert_eq!(owner.snapshot().generation, Some(generation));
    assert_eq!(owner.snapshot().phase, Phase::Ready);
    assert!(!owner.snapshot().revoked);
    user_interrupt(&owner, &replacement, Interrupt::Stop).unwrap();
    fake.drained(&waiters, &owner);
}

#[test]
fn exhausted_generation_and_failed_thread_creation_fail_closed() {
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let ticket = owner.accept(&owner.scope()).unwrap();
    let failure = owner.start_with(ticket, Guard(fake.counts.clone()), |work| {
        drop(work);
        Err(std::io::Error::other("injected thread creation failure"))
    });
    match failure {
        Err(Error::Worker(message)) => {
            assert!(message.contains("injected thread creation failure"))
        }
        _ => panic!("expected worker creation failure"),
    }
    assert_eq!(owner.snapshot().phase, Phase::Idle);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
    let scope = owner.scope();
    let ticket = owner.accept(&scope).unwrap();
    let waiters = owner
        .start_with(ticket, Guard(fake.counts.clone()), |work| {
            // Cancellation after owned handoff, but before the worker can run.
            // This also requires the launcher to be called outside the model lock.
            user_interrupt(&owner, &scope, Interrupt::Stop).unwrap();
            std::thread::Builder::new().spawn(work).map(drop)
        })
        .unwrap();
    assert_eq!(
        waiters.ready.recv_timeout(BOUND).unwrap(),
        Err(Error::Cancelled)
    );
    waiters.drained.recv_timeout(BOUND).unwrap();
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 2);
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
    assert_eq!(owner.snapshot().phase, Phase::Idle);
    owner.shared.lock().sequence = u64::MAX;
    assert_eq!(owner.accept(&owner.scope()).unwrap_err(), Error::Exhausted);
    assert_eq!(owner.snapshot().phase, Phase::Idle);
}

#[test]
fn blocked_target_does_not_hold_global_or_other_target_admission() {
    let a = Arc::new(Fake::default());
    let gate = a.gate(Point::Prepare);
    let owner_a = Coordinator::new(a.clone());
    let wait_a = start(&owner_a, &a);
    gate.entered();
    let b = Arc::new(Fake::default());
    let owner_b = Coordinator::new(b.clone());
    let wait_b = start(&owner_b, &b);
    wait_b.ready.recv_timeout(BOUND).unwrap().unwrap();
    user_interrupt(&owner_b, &owner_b.scope(), Interrupt::Stop).unwrap();
    b.drained(&wait_b, &owner_b);
    assert_eq!(owner_a.snapshot().phase, Phase::Preparing);
    user_interrupt(&owner_a, &owner_a.scope(), Interrupt::Stop).unwrap();
    gate.release();
    assert_eq!(
        wait_a.ready.recv_timeout(BOUND).unwrap(),
        Err(Error::Cancelled)
    );
    a.drained(&wait_a, &owner_a);
}

#[test]
fn same_scope_old_ticket_and_user_permit_cannot_cancel_queued_replacement() {
    // Model-only case: no owned worker/child is created.
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let scope = owner.scope();
    let old = owner.accept(&scope).unwrap();
    let old_permit = owner.authorize_user_interrupt(&scope).unwrap();
    owner.interrupt_ticket(&old, Interrupt::Stop).unwrap();
    let replacement = owner.accept(&scope).unwrap();
    assert!(scope.matches(&owner.scope())); // specifically NO rebind
    assert_ne!(old.generation, replacement.generation);
    for interrupt in [Interrupt::Stop, Interrupt::Kill] {
        assert_eq!(owner.interrupt_ticket(&old, interrupt), Err(Error::Stale));
    }
    assert_eq!(
        owner.interrupt_user(old_permit, Interrupt::Kill),
        Err(Error::Stale)
    );
    assert_eq!(owner.snapshot().generation, Some(replacement.generation));
    assert!(!owner.snapshot().revoked && !owner.snapshot().kill_recorded);
    // A genuinely new user request is separately authorized for this generation.
    user_interrupt(&owner, &scope, Interrupt::Stop).unwrap();
    let idle_permit = owner.authorize_user_interrupt(&scope).unwrap();
    let next = owner.accept(&scope).unwrap();
    owner.interrupt_ticket(&next, Interrupt::Stop).unwrap();
    assert_eq!(owner.snapshot().phase, Phase::Idle);
    // Even return-to-Idle ABA does not refresh old user authorization.
    assert_eq!(
        owner.interrupt_user(idle_permit, Interrupt::Stop),
        Err(Error::Stale)
    );
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
}

#[test]
fn drained_old_worker_ticket_cannot_cancel_same_scope_ready_replacement() {
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let scope = owner.scope();
    let old = owner.accept(&scope).unwrap();
    let old_permit = owner.authorize_user_interrupt(&scope).unwrap();
    let first = owner
        .start_owned(old.clone(), Guard(fake.counts.clone()))
        .unwrap();
    first.ready.recv_timeout(BOUND).unwrap().unwrap();
    owner.interrupt_ticket(&old, Interrupt::Stop).unwrap();
    fake.drained(&first, &owner);
    let replacement = owner.accept(&scope).unwrap();
    let second = owner
        .start_owned(replacement.clone(), Guard(fake.counts.clone()))
        .unwrap();
    assert_eq!(
        second.ready.recv_timeout(BOUND).unwrap(),
        Ok(replacement.generation)
    );
    assert!(scope.matches(&owner.scope()));
    assert_eq!(
        owner.interrupt_ticket(&old, Interrupt::Kill),
        Err(Error::Stale)
    );
    assert_eq!(
        owner.interrupt_user(old_permit, Interrupt::Stop),
        Err(Error::Stale)
    );
    assert_eq!(owner.snapshot().phase, Phase::Ready);
    assert_eq!(owner.snapshot().generation, Some(replacement.generation));
    assert!(!owner.snapshot().revoked && !owner.snapshot().kill_recorded);
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 1);
    user_interrupt(&owner, &scope, Interrupt::Stop).unwrap();
    second.drained.recv_timeout(BOUND).unwrap();
    assert_eq!(owner.snapshot().phase, Phase::Idle);
    assert_eq!(fake.counts.reaped.load(Ordering::SeqCst), 2);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 2);
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 0);
    assert_eq!(fake.counts.bad_drop.load(Ordering::SeqCst), 0);
}

#[test]
fn repeated_scope_changes_invalidate_every_old_ticket_and_user_permit() {
    // Opaque in-memory scope changes only, NOT a filesystem/Settings test.
    let fake = Arc::new(Fake::default());
    let owner = Coordinator::new(fake.clone());
    let mut obsolete = Vec::new();
    for _ in 0..4 {
        let scope = owner.scope();
        let ticket = owner.accept(&scope).unwrap();
        let permit = owner.authorize_user_interrupt(&scope).unwrap();
        owner.rebind().unwrap();
        obsolete.push((scope, ticket, permit));
    }
    let current = owner.scope();
    let replacement = owner.accept(&current).unwrap();
    for (scope, ticket, permit) in obsolete {
        assert!(!scope.matches(&current));
        assert!(matches!(
            owner.start_owned(ticket.clone(), ()),
            Err(Error::Stale)
        ));
        assert_eq!(
            owner.interrupt_ticket(&ticket, Interrupt::Kill),
            Err(Error::Stale)
        );
        assert_eq!(
            owner.interrupt_user(permit, Interrupt::Stop),
            Err(Error::Stale)
        );
        assert!(matches!(
            owner.authorize_user_interrupt(&scope),
            Err(Error::Stale)
        ));
    }
    assert_eq!(owner.snapshot().generation, Some(replacement.generation));
    assert!(!owner.snapshot().revoked && !owner.snapshot().kill_recorded);
    user_interrupt(&owner, &current, Interrupt::Stop).unwrap();
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
}

#[test]
fn stale_async_cancel_and_new_user_stop_in_both_orders_and_concurrently() {
    for order in 0..3 {
        let fake = Arc::new(Fake::default());
        let owner = Arc::new(Coordinator::new(fake.clone()));
        let scope = owner.scope();
        let old = owner.accept(&scope).unwrap();
        owner.interrupt_ticket(&old, Interrupt::Stop).unwrap();
        let current = owner.accept(&scope).unwrap();
        let permit = owner.authorize_user_interrupt(&scope).unwrap();
        let waiters = owner
            .start_owned(current, Guard(fake.counts.clone()))
            .unwrap();
        waiters.ready.recv_timeout(BOUND).unwrap().unwrap();
        let actor = owner.clone();
        let (old_go, old_done) =
            queued_event(move || actor.interrupt_ticket(&old, Interrupt::Kill));
        let actor = owner.clone();
        let (user_go, user_done) =
            queued_event(move || actor.interrupt_user(permit, Interrupt::Stop));
        match order {
            0 => {
                old_go.send(()).unwrap();
                assert_eq!(old_done.recv_timeout(BOUND).unwrap(), Err(Error::Stale));
                user_go.send(()).unwrap();
                assert_eq!(user_done.recv_timeout(BOUND).unwrap(), Ok(()));
            }
            1 => {
                user_go.send(()).unwrap();
                assert_eq!(user_done.recv_timeout(BOUND).unwrap(), Ok(()));
                old_go.send(()).unwrap();
                assert_eq!(old_done.recv_timeout(BOUND).unwrap(), Err(Error::Stale));
            }
            _ => {
                // Both queued actors are released without waiting for either
                // result. Outcome assertions do not assume their lock order.
                old_go.send(()).unwrap();
                user_go.send(()).unwrap();
                assert_eq!(old_done.recv_timeout(BOUND).unwrap(), Err(Error::Stale));
                assert_eq!(user_done.recv_timeout(BOUND).unwrap(), Ok(()));
            }
        }
        fake.drained(&waiters, &owner);
        let future = owner.accept(&scope).unwrap();
        assert!(!owner.snapshot().revoked);
        owner.interrupt_ticket(&future, Interrupt::Stop).unwrap();
    }
}

#[test]
fn concurrent_new_accept_and_delayed_user_permit_cannot_revoke_new_generation() {
    // Model-only interleaving, using Rust actors but NO owned spawn worker.
    let fake = Arc::new(Fake::default());
    let owner = Arc::new(Coordinator::new(fake.clone()));
    let scope = owner.scope();
    let old = owner.accept(&scope).unwrap();
    let permit = owner.authorize_user_interrupt(&scope).unwrap();
    owner.interrupt_ticket(&old, Interrupt::Stop).unwrap();
    let actor = owner.clone();
    let current_scope = scope.clone();
    let (accept_go, accepted) = queued_event(move || actor.accept(&current_scope));
    let actor = owner.clone();
    let (cancel_go, cancelled) =
        queued_event(move || actor.interrupt_user(permit, Interrupt::Kill));
    accept_go.send(()).unwrap();
    cancel_go.send(()).unwrap();
    let replacement = accepted.recv_timeout(BOUND).unwrap().unwrap();
    let cancellation = cancelled.recv_timeout(BOUND).unwrap();
    // The old permit can commit a no-op while still Idle, OR reject after
    // accept linearizes. It can NEVER revoke the new accepted generation.
    assert!(matches!(cancellation, Ok(()) | Err(Error::Stale)));
    assert_eq!(owner.snapshot().generation, Some(replacement.generation));
    assert_eq!(owner.snapshot().phase, Phase::Queued);
    assert!(!owner.snapshot().revoked && !owner.snapshot().kill_recorded);
    assert_eq!(
        owner.interrupt_ticket(&old, Interrupt::Stop),
        Err(Error::Stale)
    );
    user_interrupt(&owner, &scope, Interrupt::Stop).unwrap();
    assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
}

#[test]
fn registered_spawn_quit_keeps_real_jobs_guard_until_fake_child_reap() {
    let quitting = Arc::new(AtomicBool::new(false));
    let jobs = crate::services::lifecycle::Jobs::new(quitting.clone());
    let fake = Arc::new(Fake::default());
    let spawn = fake.gate(Point::Spawn);
    let reap = fake.gate(Point::Reap);
    let owner = Coordinator::new(fake.clone());
    let launch = start_registered(&owner, &fake, &jobs).unwrap();
    spawn.entered();
    assert!(!jobs.is_empty());
    assert_eq!(owner.snapshot().phase, Phase::Spawning);
    assert!(!launch.cancel.load(Ordering::Acquire));
    // Explicit test bridge, NOT a call to production begin_quit/shutdown_all.
    quitting.store(true, Ordering::Release);
    jobs.cancel_all();
    assert!(launch.cancel.load(Ordering::Acquire));
    let rejected = Arc::new(AtomicBool::new(false));
    assert!(jobs.register(rejected.clone()).is_err());
    assert!(rejected.load(Ordering::Acquire));
    owner.shutdown();
    spawn.release();
    reap.entered();
    assert_eq!(owner.snapshot().phase, Phase::Reaping);
    assert!(!jobs.is_empty());
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
    assert!(matches!(
        launch.waiters.drained.recv_timeout(Duration::ZERO),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    reap.release();
    assert_eq!(
        launch.waiters.ready.recv_timeout(BOUND).unwrap(),
        Err(Error::Cancelled)
    );
    fake.drained(&launch.waiters, &owner);
    assert!(jobs.is_empty());
    assert_eq!(fake.counts.reaped.load(Ordering::SeqCst), 1);
}

#[test]
fn disconnected_reply_keeps_registered_job_through_failed_reap() {
    let jobs = crate::services::lifecycle::Jobs::new(Arc::new(AtomicBool::new(false)));
    let fake = Arc::new(Fake::default());
    fake.reap_errors.store(1, Ordering::SeqCst);
    let setup = fake.gate(Point::Setup);
    let first_reap = fake.gate(Point::Reap);
    let second_reap = fake.gate(Point::Reap);
    let owner = Coordinator::new(fake.clone());
    let RegisteredLaunch {
        ticket,
        cancel,
        waiters,
    } = start_registered(&owner, &fake, &jobs).unwrap();
    setup.entered();
    drop(waiters.ready);
    assert!(!jobs.is_empty());
    assert!(!cancel.load(Ordering::Acquire));
    owner.interrupt_ticket(&ticket, Interrupt::Stop).unwrap();
    setup.release();
    first_reap.entered();
    first_reap.release();
    second_reap.entered(); // previous failure was recorded before this gate
    assert_eq!(
        owner.snapshot().cleanup_error.as_deref(),
        Some("reap failed")
    );
    assert!(!jobs.is_empty());
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
    assert!(matches!(
        waiters.drained.recv_timeout(Duration::ZERO),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    second_reap.release();
    waiters.drained.recv_timeout(BOUND).unwrap();
    assert!(jobs.is_empty());
    assert_eq!(owner.snapshot().phase, Phase::Idle);
    assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 1);
    assert_eq!(fake.counts.live.load(Ordering::SeqCst), 0);
    assert_eq!(fake.counts.bad_drop.load(Ordering::SeqCst), 0);
    assert_eq!(fake.counts.reaped.load(Ordering::SeqCst), 1);
}

#[test]
fn registered_admission_rejection_releases_provisional_job_without_worker() {
    for reject_in_jobs in [false, true] {
        let jobs = crate::services::lifecycle::Jobs::new(Arc::new(AtomicBool::new(reject_in_jobs)));
        let fake = Arc::new(Fake::default());
        let owner = Coordinator::new(fake.clone());
        if !reject_in_jobs {
            owner.shutdown();
        }
        assert!(matches!(
            start_registered(&owner, &fake, &jobs),
            Err(Error::Quitting)
        ));
        assert!(jobs.is_empty());
        assert_eq!(owner.snapshot().phase, Phase::Idle);
        assert_eq!(owner.snapshot().generation, None);
        assert_eq!(fake.counts.guards.load(Ordering::SeqCst), 0);
        assert_eq!(fake.counts.spawned.load(Ordering::SeqCst), 0);
        assert_eq!(fake.counts.live.load(Ordering::SeqCst), 0);
    }
}
