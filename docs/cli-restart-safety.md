# Linux CLI Restart: blocked enablement and safe implementation plan

Status: **NOT ENABLED**. Valid CLI `restart ID` remains `not_supported` before
inventory access, reservations or any Stop/Start. Invalid arguments remain
`usage`. This assessment starts from `72b2e93` on `ui-motion-ci`; its successful
CI was reported by the user, not fetched or rerun here. It does not establish
the stronger Restart guarantees below. Current local Rust tests, build,
clippy and native GUI checks are **NOT RUN** after OOM.

The production gaps below remain; an experimental test-only prototype is described
at the end of this document. It is **not integrated lifecycle protection or a
process-race/security PASS**. Windows and all other non-Linux
action CLI remain unsupported. Linux UID/netns authority is not a global
server/process lock, crash recovery, or protection against an old manager.

## Required guarantee

A later **accepted, valid** Stop/Kill must revoke an earlier Restart of the
same exact target before discovery, while waiting for admission, during
discovery, during spawn, and after child publication. Rejected/stale commands
must not cancel somebody else's lifecycle. Network waiter cancellation is
not cancellation of owned work. Quitting must cancel pending launches and
drain every owned child, including one returned by an in-flight spawn.

Generation, root, directory epoch, inventory origin and reservation checks
remain independent requirements; none can be replaced by an ID-only counter.
Long IO/child waits must not hold a UI-thread or global synchronous mutex.

## Concrete gaps in the current implementation

| Boundary | Current source | Why merely enabling CLI Restart is unsafe |
|---|---|---|
| Before a new child exists | `process.rs::{request_stop,stop_expected,kill}` | Stop/Kill find only `running[id]`. An absent child is a successful no-op with no retained pre-child intent. There is no launch identity to revoke. |
| Restart itself | `bridge.rs` `ServersModel.on_restart` | GUI Restart is status → Stop → fresh settings/meta → ordinary Start. It does not preserve a revocable identity across those stages. Routing CLI through it would not fix the race. |
| Discovery and final spawn check | `process.rs::start_admitted` | `configuration` is held through `server_java().await` and publication. Rechecks cover quit/root/reservation/watchdog, not a later Stop that found no child. |
| In-flight spawn → publication | `process.rs::start_admitted` | After synchronous `cmd.spawn()`, pipe extraction can fail; publication then awaits `running` and player locks. The child is still local, not addressable by Stop. There is no common pending-child owner/intent-checked handoff at these exits. |
| Actual GUI Force Kill admission | `server_view.rs::kill`, `runtime.rs::reserve` | GUI Kill first takes an exclusive reservation. A future Restart retaining that lease can cause Kill to wait for configuration and then reject as busy, rather than accept an interrupt. A rejected Kill is **not** a later accepted intent. The former comment that GUI Kill does not reserve was incorrect. |
| Watchdog | `process.rs::{spawn_monitor,RestartTicket,check_restart_ticket}` | The existing ticket pins crashed session/root/epoch. Stop during the childless delay does not necessarily invalidate that retained console session. A future shared intent must be inherited from the crash, never minted afresh after the delay. |
| Scheduler | `app_core.rs::scheduler_tick` | Stop is dispatched only when `status.state == "running"`; a pending launch is not represented there. `fired` is set even for a skipped action. The tick awaits each operation serially, so a later same-tick rule cannot interrupt an earlier blocked launch by simply reusing this loop. |
| Boot autostart | `app_core.rs::boot_autostart` | It iterates snapshots and calls ordinary Start. There is no captured automation intent that a later user Stop can revoke before that server's turn. |
| Console Stop/end | `process.rs::send_input_session`, `server_view.rs::send`, `players_view.rs` | A console write is instance-bound and owns only its expected-stop marker. A failed newly owned write rolls its marker back; no pending-restart intent exists. Making all submitted console text a sticky Stop would change the existing failed-write contract. |
| Discovery subprocesses | `java.rs::probe_version` | A version probe is `timeout(Command.output())`, without explicit owned-child kill/reap at timeout. A live probe can outlast the dropped future. Ownership of the game child alone would not satisfy a no-unmanaged-process claim. |
| Caller/shutdown ownership | `cli/linux.rs::{await_owned,connection}`, `app_core.rs::shutdown_all` | CLI work is already detached from its response waiter and holds Jobs/permits. This must be preserved. But the Jobs cancellation flag is not a per-target lifecycle intent. Shutdown's current proof drains the held configuration barrier before observing `running`; shortening that barrier without tracking pending launches would break that proof. |

### Minimal failing traces if the gate were removed

1. Restart retires A; its future Start is discovering Java. A valid ordinary
   Stop for that target returns `Ok` with an empty running map. Discovery
   completes; the existing checks still permit B. There was no child/session
   on which to record the later Stop.
2. Restart completes its last admission check. Another worker accepts Stop
   while synchronous spawn is in flight, or while the returned child is waiting
   for publication locks. Stop sees no mapped child and finishes. Publication
   inserts B without rechecking that Stop.
3. Crash leaves a current retained watchdog ticket. An absent-instance Stop
   does not retire that console scope. The old watchdog can still pass its
   existing ticket checks. Those checks protect replacement/root identity, not
   childless Stop ordering.

These are source traces, not executed interleaving tests. A further boolean
check before spawn, a longer reservation, or a CLI-only mutex cannot close
them. Holding a short intent mutex across discovery/spawn would turn it into
a long blocking admission gate rather than solve owned in-flight cancellation.

## Semantic decisions that must be made explicitly

The requested shared ordering cannot be added as an isolated CLI action while
silently retaining all of these old behaviors. Recommended policy below is a
**proposal**, not active behavior:

1. **Acceptance**: validate exact target/root/epoch/origin and permissions first;
   then atomically issue an intent ticket in a short coordinator transition,
   before waiting for long configuration work or Java. UI click/enqueue and
   stale/rejected confirmations are not acceptance. Define whether a
   childless Stop on a valid pending target is successful cancellation and
   expose that result, rather than falsely claiming a running child stopped.
2. **Automation** (conservative planning policy accepted by the user): retain
   the intent captured when work was selected, so
   queued boot/watchdog/scheduled launch work cannot mint a newer Start after
   a user Stop. A genuinely later scheduled occurrence or explicit Start may
   request a new ticket; no permanent manual-stop latch is proposed. A matching
   scheduled Stop should cancel a pending launch, and same-tick actions must
   be admitted without waiting for an earlier long launch. This changes the
   current serial scheduler/skip semantics; same-minute rule ordering and
   existing `fired` deduplication still need concrete ingress integration.
   Stop does not rewrite the saved schedule or prohibit independent future
   occurrences. This policy is not yet applied to live automation.
3. **Console**: preserve session validation and failed-write rollback. Decide
   the exact successful-write/acceptance point and partial-write behavior
   before coupling console Stop/end to a sticky restart cancellation. A
   rejected/stale write must not revoke another target. Do not infer intent
   from log text or silently turn console input into Force Kill.
4. **Kill versus reservation**: introduce a narrow, validated interrupt
   capability for the same exact lifecycle/root. It may revoke/terminate the
   launch without granting a second filesystem/configuration reservation.
   Do **not** weaken `runtime::reserve`, delete/restore checks, or a stale
   header ticket just to make Kill overtake Restart.

Even if all proposed policies are accepted, the child-ownership and integration
gaps still require implementation and deterministic production-path tests.
The blocker is not simply the local build prohibition.

## Small, gated implementation steps

Keep CLI Restart disabled through steps 1–4. Do not publish a second partial
manager or a test-only state machine as the production fix.

1. **Coordinator and immutable tickets** (`process/intent.rs`, `process.rs`):
   a per-exact-target phase/intent model for idle, preparing, spawn-in-flight,
   owned unpublished child, published child and stopping/reaping. Use a
   monotonic/non-reused intent identity, distinct from child generation.
   Root/epoch supersession and quit invalidate outstanding tickets. A later
   Stop/Kill only revokes a valid exact target; invalid commands change nothing.
   No coordinator lock spans IO, spawn, an await, or EventSink delivery.
2. **Owned launch pipeline** (`process.rs`, `java.rs`, `lifecycle.rs`):
   register owned work **before** the irreversible spawn handoff. The worker,
   not the waiter, owns discovery probes, spawn result, pipes, reservation,
   cleanup/reaping and terminal completion. Represent spawn-in-flight before
   invoking the backend. Stop before that transition suppresses spawn; Stop
   after it revokes publication and any returned child is killed/reaped by
   its owner. Do not promise that an already-entered OS spawn executes no
   instructions. Pipe extraction/publication errors use that same cleanup.
   Keep a failed/unreaped child owned and observable; never report idle/complete
   or release the protecting lease merely because a timeout elapsed.
3. **Migrate every ingress** (`bridge.rs`, `server_view.rs`, `players_view.rs`,
   `app_core.rs`, `process.rs`, `manager.rs`): all manual/GUI Restart, Start,
   Stop/Kill, console Stop/end, delete's Stop, watchdog, schedule, boot and
   shutdown must use the same tickets/coordinator with existing validation.
   Internal Restart's Stop phase must retain its ticket, not issue a new
   competing user Stop or remint Start. A later Stop/Kill invalidates it.
   Split short configuration validation from owned long work only once
   exact-directory reservations and pending-launch tracking replace the
   old barrier's guarantees. Shutdown closes new admission and waits for
   pending-launch and child owners, not just `running`/response tasks.
4. **Deterministic integration seams**: inject a resolver/spawner/owned-child
   backend below real service admission; native production implementation and
   tests execute the same coordinator/publication/cleanup paths. Fake children
   record ownership, kill and reap, with gated completion/error. Do not copy
   lifecycle logic into mocks. Local tests remain NOT RUN until permitted;
   run the approved CI gate on the integrated change before enablement.
5. **Enable Linux CLI only** (`cli/server.rs`, `process::ControlAction`, docs):
   add Restart after all ingress and ownership proofs are covered. Preserve
   transport authentication, owned reply-waiter semantics and guards. Review
   wire compatibility deliberately; do not change the release version/tag.
   Windows/native portability remains a separate unsupported CLI effort.

## Required production interleaving matrix (NOT IMPLEMENTED / NOT RUN)

Use oneshot/barrier-driven fake resolver, spawner and child, not sleeps,
Minecraft, Java, shell children, network, or user settings. Timeouts bound a
broken test, not choose its action order. Assertions must observe actual
service ownership/intent and fake kill/reap calls, not assumed success:

| Injected order/failure | Required observation |
|---|---|
| Invalid/stale Stop/Kill before and after valid Restart | No intent/child/root mutation; existing Restart capability unchanged. |
| Accepted Stop and Kill at pre-admission, config wait, resolver wait, resolver completion/pre-spawn claim | Old Restart cannot invoke spawn after it has been revoked. Test each ingress, not only the CLI. |
| Stop/Kill after spawn claim, before child return | Revocation observable immediately, worker retains lease/job; returned child must be killed/reaped and cannot be published as running. |
| Stop/Kill after child return, before map/players/console publication | Same exact child remains owned through cleanup; no late running publication or revived watchdog. |
| Stop/Kill after publication, including duplicate Kill overtaking graceful Stop | Correct generation/child only; owned reap and exactly-once retirement, no replacement child touched. |
| Detach response waiter by timeout, disconnect or cancellation at each boundary | Does not abort the owner or drop/release its child/lease/job. Later Stop/Kill/quit still reaches it. |
| Pipe setup failure, spawn error, kill/reap failure and panic boundary | No orphaned local handle; failed reap stays tracked and blocks false successful shutdown. |
| Quit at every boundary, including in-flight spawn | No new admission; all already-owned spawn results and probes drain/reap before completion/runtime teardown. |
| Root/epoch A→B→A, same-ID replacement, reservation mismatch, old watchdog ticket | No redirection or late publication to the new target; original exact child remains cleanable. |
| Pending boot/watchdog/schedule work versus a later Stop; later genuinely new Start | Pending old launch stays canceled; only the explicitly agreed new-action policy may permit another launch. |
| Console partial/failed/duplicate/stale Stop/end | Existing per-attempt rollback never clears a later valid sticky Stop/Kill or revokes an unrelated session. |
| Blocking A versus actions/status B and UI event delivery | No long-held global synchronous lock or UI thread blocking. |

## What this change actually tests

`cli/server.rs::restart_rejects_valid_reserved_and_stale_targets_without_waiting_for_locks`
adds one bounded rejection regression: a valid disposable inventory, held exact
reservation plus Settings/configuration locks, injected changed root/epoch,
quitting and malformed ID. It checks the unchanged gate, no events, unchanged
metadata, no new running/job state and retention of the fixture reservation.
The injected root change is **not** a real
Settings Save transaction. It does not exercise Start, discovery, spawn or
published-child interleavings, and cannot prove the matrix above.

The existing CLI tests remain; **32 CLI test functions declared, all NOT RUN
locally**. Only rustfmt and source checks are allowed here. No GUI/Slint
properties/callbacks, automation behavior, runtime process lifecycle, release
version, `main`, dependencies or lockfile are changed by this assessment.

Tokio child-drop/spawn/reaping documentation was checked via Context7 for
1.53.1; that version was not indexed, so current docs were served and the
relevant defaults/descriptions were cross-checked in local pinned 1.53.1
sources. A `kill_on_drop` flag alone is not the proposed explicit reaping/
ownership protocol.

## Experimental test-only prototype after `611e03b` (NOT RUN)

Files: `process/intent.rs`, `process/intent/tests.rs`; `process.rs` adds only
the declaration `#[cfg(all(test, target_os = "linux"))] mod intent;`.
There is **no production module or production `allow(dead_code)`**. The
prototype has no real consumer and is not integrated lifecycle protection.
It is NOT a replacement for ProcessManager or proof of the production
matrix above. CLI Restart stays fail-closed. No runtime fields,
auth, existing generation/root/reservation guards, automation or shutdown
semantics were changed.

Review found a real flaw in the earlier prototype: scope-only
`interrupt(&Scope, ...)` could revoke a newer generation without any scope
change. The previous broad old-ticket/replacement claim was not justified.
That API has been removed, not merely renamed into a scope-wide cancellation.

Prototype boundaries (source implementation, tests **NOT RUN**):

* A single-target model has opaque non-reused Scope tokens, checked
  monotonically increasing launch generations, queued/preparing/spawning/
  owned/ready/reaping phases and sticky revocation. Generation exhaustion
  fails without wrapping. Scope replacement cannot overtake an owned worker.
  There are now two deliberately separate interruption paths:
  1. `interrupt_ticket(&Ticket, ...)` for deferred/async old actions checks
     **both scope and active generation** under the model lock. A ticket
     cannot revoke a replacement in the same scope, nor a changed scope.
     Old work must retain its original ticket, never turn its continuation
     into a newly authorized user request.
     After shutdown this path does not itself reject `quitting`: it can still
     return `Ok(())` while that exact active generation is retained, repeating
     its revocation without clearing `quitting` or authorizing another launch.
     Once the active ticket is retired it returns `Stale`. Shutdown retires a
     queued ticket immediately; an owned worker retains its ticket until drain.
  2. A **new** user request explicitly calls `authorize_user_interrupt(&Scope)`
     after the caller's current validation. This issues a non-clone, one-use
     UserInterruptPermit capturing scope and the accepted-generation sequence.
     `interrupt_user(permit, ...)` consumes and rechecks it under the lock.
     An intervening **successful new accept** or scope rebind makes it stale,
     even if that newer generation has already returned to Idle. Returning to
     Idle **without** a new accept or rebind does not invalidate the permit:
     with unchanged scope/sequence and no shutdown, applying it can return
     `Ok(())` as a no-op when there is no active ticket. A failed accept does
     not advance the sequence. Stale authorization is rejected, never refreshed.
     Shutdown alone does not change scope/sequence: a matching permit instead
     returns `Quitting`, as does a new authorization request for that scope.
     Scope/sequence mismatch is checked first and still returns `Stale`.
     This is an authorization-snapshot model, **not actual OS/user/root
     authorization**. A real ingress must supply that validation; no production
     enforcement that an old producer cannot ask for fresh authorization is
     claimed by this test prototype.
* An interruption of its own generation revokes that old ticket. A queued ticket with no worker
  can be retired immediately; an independently accepted future event gets a
  new generation. Stop/Kill labels do not resurrect a revoked generation.
  `kill_recorded` is monotonic bookkeeping only: **different graceful/force
  behavior is NOT implemented**. Both labels use the same backend kill/reap
  cleanup. Recording Kill does not prove escalation or overtaking a graceful Stop.
* Acceptance and the pre-spawn claim are short mutex transitions in this model. Backend
  prepare/spawn/setup/kill/reap run on a private worker **outside** that mutex.
  Revocation before the claim suppresses spawn; after the claim an in-flight
  backend may return a child, which remains owned through kill/reap instead
  of becoming ready. No claim of preventing already-entered OS execution.
* ChildSlot captures the backend handle immediately, with no extraction API.
  A second capture is rejected before its spawning closure runs. Spawn/setup
  errors and ordinary backend unwinds after capture retain that child for
  cleanup. Cleanup failure keeps the worker, child and generic guard alive
  in Reaping and refuses replacement/admission. Retry has no abandonment
  deadline. Only actual successful reap permits child/guard drop and Idle.
* Ready and drained are separate receipts. Ready means owned by this component,
  **not published in RunningMap**, not native server readiness. It records a
  transition, not a promise against a later accepted Stop. Drained follows
  child reap, guard release and terminal model transition. Before Ready, an
  error/cancellation receipt is also withheld until owned cleanup completes.
* Dropping/timing out a response receiver cannot abort the private worker.
  Shutdown and last Coordinator drop revoke/wake cleanup; neither synchronously
  waits for a backend on the caller/UI thread. The one-slot nonblocking wake
  channel coalesces duplicate requests. Thread creation failure drops the
  unstarted guard and rolls back the worker admission.

**Important incomplete contracts / next gate:**

1. Scope is an opaque in-memory validation capability, **not** a path, epoch,
   inventory check or authorization implementation. The generic guard is a
   retained resource, not yet a real Reservation/Jobs integration. Future
   native ingress must validate existing exact-directory/root/epoch/origin
   and generation requirements before issuing/using scopes and tickets.
2. There is **no native backend**, Java discovery/probe adapter, actual child
   publication, graceful published-server Stop, event/notification adapter or
   watchdog/scheduler/console integration. Component revocation cleanup uses
   backend kill/reap; it must not be substituted for the existing graceful
   server Stop. Native Tokio runtime context/ownership and probe reaping must
   be designed explicitly before introducing any real backend.
3. A native coordinator must be anchored in CoreState and awaited by graceful
   shutdown. Detached worker ownership does not prevent the host process from
   exiting. This increment does not replace the current shutdown admission
   barrier or provide crash recovery. A stalled backend or unreapable child
   deliberately remains owned; admission/exit must not pretend it drained.
4. Backend contracts are trusted: child creation must return/capture its
   handle immediately, errors must not hide children, prepare must not start
   unowned probes, `try_reap == true` must mean real reap, and resource
   destructors must not panic. Ordinary unwinds of backend operations are
   handled; abort/OOM, malicious panic-payload destructors and foreign unwind
   are not claimed recoverable.
5. Console successful-write acceptance/rollback, same-tick schedule ordering,
   validated Kill interruption versus filesystem reservations, native process
   sessions and atomic RunningMap publication remain gated future work.
   This coordinator owns one candidate launch, not the complete Restart
   stop-old-child → spawn-replacement transaction. Accepted intent generation
   is not a substitute for native child/session identity; a future Restart
   must preserve one revocable intent across both phases without reminting it.
   Old automation must inherit its accepted ticket, never remint Start on
   wakeup after a later Stop. No existing automation producer is migrated here.

There are **19 prototype tests**, not 19 worker proofs: 14 contain at least one
owned worker start with fake resources, four are model/admission tests
(including concurrently released Rust actors), and one directly tests ChildSlot
without the owned worker. The original 11 did not all run an owned worker either.
All are **NOT RUN** locally. Across the suite, cases cover queued cancellation/new independent
event; Stop/Kill during preparation, spawn and owned setup; timed-out and
disconnected receivers; kill/reap failures retaining child/guard/generation;
prepare/spawn/setup errors and post-capture unwind; shutdown/controller drop;
shutdown after Ready; duplicate child capture; stale Scope/ABA; generation
exhaustion, injected worker creation failure and cancellation during worker
handoff; and independent-target
progress. Review regressions add same-scope old-ticket/old-permit versus queued
and Ready replacements after drain; repeated scope changes; stale cancellation
versus a fresh user Stop in both explicit orders and concurrently; and concurrent
accept versus a delayed user permit. Assertions of the concurrent case permit
either lock order but never revocation of the new generation.
Gates select interleavings; 5s receive bounds fail a broken test,
not choose the ordering. Cleanup retry's 20ms interval is not used as an
assertion clock. Fake child Drop records any unreaped disposal, and tests
check actual counters/receipts, not assumed success.

Where concurrency is exercised, these tests use Rust threads only: **no OS
child, Java, shell, settings, files, GUI, production IPC or network**.
All **19 prototype tests and the unchanged
32 CLI tests are NOT RUN locally**, as are build/clippy/native checks.
Formatting/source checks cannot establish compilation or functional safety.
During the earlier increment, std thread/mpsc/unwind APIs were consulted through Context7; its recv_timeout
excerpt partly described a different oneshot API, so existing project mpsc
usage was retained (no unstable oneshot API used).
No network or runtime testing was used for this review correction.

## Native handoff assessment at `a39af35`: production remains blocked

The user reported green CI for `a39af35`; it was not fetched or rerun here.
It validates that baseline, not the new tests below or a native Restart.
This increment changes **only test fixtures and documentation**, not the
production spawn, guards, behavior, module gating or CLI Restart rejection.

### Minimal plan and the isolated adapter delivered now

There are two different migration sizes; they must not be conflated:

1. An **ownership-only** native refactor could retain the current configuration
   admission guard through discovery and publication/cleanup, while moving the
   irreversible spawn and its child/stdio into an anchored owner. This need
   not change existing Stop/Kill/automation semantics. It would still NOT make
   Restart safe. Before replacing `start_admitted`'s local child, test the same
   prospective service helper with an injected child/publisher and then validate
   its native implementation in an authorized isolated CI job. No production
   helper or native adapter is introduced in this increment.
2. An **intent-aware** handoff with shorter configuration locking requires an
   atomic migration of pending-owner admission/drain, publication, Stop/Kill
   acceptance and every producer. The current test prototype is not that
   migration and cannot simply be enabled in production.

The small implemented test seam is `start_registered` in
`process/intent/tests.rs`: a real `services::lifecycle::Jobs::register` guard
is acquired before prototype acceptance and moved into the existing
`start_owned` worker alongside the fake resource guard. No Jobs implementation
or lifecycle state machine is copied into the fixture. Rejection releases
the provisional Jobs guard without starting a worker. This tests a necessary
ownership obligation, **not native child publication**.

Three deterministic tests are added:

* Quit during a gated spawn: the real Jobs cancellation flag is set and new
  registration rejects; the test **explicitly** calls prototype shutdown.
  A returned fake child and real Jobs guard remain owned through a gated reap,
  and the drained receipt follows their release.
* Dropping the reply receiver after fake-child capture: the real Jobs guard
  survives cancellation/failed reap until the actual fake reap succeeds.
* Both Jobs-level and prototype-level admission rejection leave no provisional
  Jobs entry, accepted worker or child.

Only fake child handles are created. These tests do not construct CoreState,
load Settings, call the real `shutdown_all`, publish a RunningServer, or start
Java/shell/OS children. The explicit prototype shutdown call is a test bridge:
`Jobs::cancel_all` alone is not wired to the prototype's intent revocation.
All three tests are **NOT RUN** locally.

### Why a direct native Backend implementation is not yet a safe handoff

| Existing boundary at this baseline | Required change / consequence |
|---|---|
| `process.rs::start_admitted`: `cmd.spawn`, pipe extraction, local RunningServer, then async running/player publication and reader/monitor setup | Capture a native handle before any fallible setup or await. Preserve one child identity from unpublished ownership through the shared running-map view, then acknowledge monitor/owner handoff. The prototype ChildSlot has no extraction API and Ready is only local ownership; neither is a RunningMap commit. |
| `intent.rs::run_owned`: Backend.setup is outside the intent lock; final Ready validation happens afterwards | Publishing inside Backend.setup would expose a child before the final cancellation check. A later failed Ready check cannot undo an already externally visible running publication. Do not call the real map publisher from this callback and present it as an atomic intent fence. |
| `process.rs`: running -> player-session -> player locks, retained console scope, lifecycle payload, status/notification delivery | Prepare the necessary async guards and data before a short publication decision; no IO, callback or awaited lock may run under an intent mutex. Commit exact ticket/root/epoch/child identity and visibility together with Stop/quit ordering. Start events follow successful commit; rollback and retirement retain existing session/Arc-identity deduplication. |
| `RunningServer`, `spawn_monitor`, `request_stop`, `retire_instance`, pipe readers | A published entry must reference the same owned child/stdio, not a second manager or a detached copy. Pending cancellation needs cleanup; published Stop must retain existing graceful IO/budgets and Kill overtaking. The test prototype's identical Stop/Kill kill/reap path is unsuitable for live published servers. |
| Native process IO and runtime lifetime versus the prototype's detached std worker | Runtime context, pipe readers, monitoring and reaping must outlive the native child. A detached thread or captured handle alone does not keep application/runtime shutdown safe. Native kill success is not a reap receipt. No untested Tokio-on-std-thread adapter is added merely to compile. |
| `java.rs::probe_version`: timeout around `Command.output()` | Own each discovery probe independently from its response/timeout. Timeout/cancellation must kill and reap that exact probe before declaring it drained. The existing prototype prepare contract forbids hidden child/probe ownership, so it cannot be used unchanged as a native discovery adapter. |

The ownership-only candidate must initially **keep** the current admission
barrier and exact-directory checks. It must cover every exit after spawn
(missing pipe, setup failure, caller drop, publication failure and unwind),
and keep readers draining while cleanup waits. Only after that candidate is
both shared by service tests and validated natively should a Linux production
spawn replacement be considered. Synthetic counters alone do not verify
actual process/pipe/reaper behavior.

Keeping configuration during failed-launch cleanup is a conservative candidate,
not a liveness proof: an unreapable unpublished child could retain that global
barrier and delay unrelated Starts/settings. Independent-target responsiveness
must be tested as well. Releasing it to avoid that delay requires equivalent
pending-owner/root protection, not a bare Jobs guard. Neither choice is deployed
here without resolving those consequences.

### Jobs is necessary, but does not replace the pre-snapshot shutdown barrier

Current `app_core.rs::shutdown_all` first closes quit admission, drains
`process.configuration`, stops all observed children, and **then** waits for
Jobs/operations in phase 2. `start_admitted` currently retains configuration
through publication. These two facts form the current pre-snapshot proof.

A naive refactor that releases configuration early and merely retains a Jobs
guard would break it:

1. Start passes its last quit check and begins an owned spawn without holding
   the old admission barrier.
2. Quit observes an empty running map, completes StopAll and enters phase 2.
3. The late owner publishes its returned child and drops its Jobs guard.
4. Phase 2 sees no remaining job and can reach phase 3 without another
   running-map stop pass.

This is a **hypothetical broken replacement**, not a claim that the current
held-configuration code exhibits this trace. A second boolean check alone is
not an atomic handoff against quit. A future pending-launch ledger must close
registration on quit and settle each in-flight result before the child-stop
snapshot: either commit before that snapshot or refuse publication and reap.
Do not simply wait for every generic Jobs entry before StopAll; existing job
dependencies and shutdown phase ordering must be preserved. A dedicated
pending-launch drain and the later general Jobs drain have different roles.
The new Jobs tests prove neither the real CoreState barrier nor this proposed
publication protocol.

### Required coherent ingress changes before enabling Restart

* GUI Start/Stop and confirmed Restart (`bridge.rs`) must share accepted
  target/ticket semantics; Restart must not turn its Stop -> fresh Start
  continuation into a newly accepted launch after cancellation.
* GUI Kill (`server_view.rs::kill`) and Players command reservations must keep
  root/epoch/origin validation. A narrowly authorized interrupt path must not
  acquire a conflicting second filesystem lease or bypass `runtime::reserve`.
* Watchdog (`process.rs::spawn_monitor`) must retain the original accepted
  intent across crash/delay/discovery, alongside its existing session/root/
  epoch ticket. It must not remint a later Start after a user Stop.
* Boot and scheduler (`app_core.rs`) must retain tickets for already accepted
  queued work. Scheduler currently awaits operations serially and skips Stop
  unless status is running; pending-launch cancellation needs a defined
  admission point without rewriting the saved schedule or banning independent
  future occurrences. Preserve minute/rule deduplication explicitly.
* Console Stop/end and Players (`send_input_session`, `players_view.rs`) need
  a defined accepted-write boundary. Their per-attempt failed-write rollback
  must never clear a distinct accepted lifecycle cancellation.
* CLI `connection` already retains an owned Jobs guard/permit independently
  of its response waiter. Preserve that ownership while binding native work
  to exact reservations and sessions. Jobs cancellation is not itself the
  generation-bound Stop contract.
* Quit, pending publication, settings-root switching, delete/restore and
  notification/console/player retirement must be audited in the same migration.
  Shortening configuration without equivalent pending ownership/root leases
  would also weaken settings and filesystem exclusion, not just shutdown.

Native integration and Restart enablement remain **BLOCKED** on these changes,
the production interleaving matrix and native adapter verification. Native
validation should use an authorized isolated helper process in CI, not real
Java/Minecraft or user data, and must cover pipes, actual reap, cancellation,
EOF/readers and runtime teardown. No such native test, local compilation or
GUI was run here. Windows and other action CLI remain unsupported; none of
this is a global cross-process server lock.

Context7 returned current Tokio documentation, not an indexed 1.53.1 version,
for spawn/runtime context and kill/reap. The relevant pinned-source descriptions
were also inspected. No new native API is used in the implemented test seam.

## Ownership-only recheck at `2a3641e`: no safe spawn-wrapper patch delivered

The user reports completely successful CI for `2a3641e` and `86a1512`.
Those runs were not fetched or rerun here. This recheck adds **documentation
only**, no production helper, another executable-spec model, tests or Restart
enablement. The decision is not based solely on the prohibition on local builds.

### Newly identified boundary: native creation precedes Tokio's returned Child

A wrapper which captures **only a successful `cmd.spawn()` return value** has
a narrower guarantee than ownership from the irreversible spawn onward.
Pinned Tokio **1.53.1** source shows:

* `src/process/mod.rs:863–867`: `Command::spawn` first calls
  `self.std.spawn()?`, then `self.build_child(child)`.
* `src/process/mod.rs:950–960`: `imp::build_child(child)?` runs **before**
  construction of the public Child and its `ChildDropGuard`, where
  `kill_on_drop` is installed.
* `src/process/unix/mod.rs:118–121`: the already-created StdChild's three
  pipes undergo `map(stdio).transpose()?` conversions.
  `stdio` at lines 365–373 performs fallible nonblocking setup and IO-driver
  registration. These are not the app's later `child.stdin.take().ok_or(...)`
  checks.
* The Linux pidfd registration error path at
  `src/process/unix/mod.rs:124–137` can also return an error without returning
  the native child to the application. In particular, the pidfd constructor
  returns the child with its error, but `build_child` returns only the error.

Thus a **source-derived, not executed** failure trace is:

1. `start_admitted` holds configuration and calls `cmd.spawn()`.
2. Native creation succeeds inside Tokio; pipe registration fails before a
   public Tokio Child is returned.
3. The app receives only `Err`, so a post-return ChildSlot/RAII wrapper or
   catch-unwind around the call has no child handle to retain or explicitly
   kill/reap. The inspected early-error path supplies no app-owned reap receipt.
4. The existing `map_err(...)?` releases configuration. Shutdown may then pass
   its admission barrier and see no running entry. A separately registered
   Jobs guard cannot recreate the missing child handle.

This is not a claim that such a failure occurred in the reported CI, or that
every spawn error leaves a live process. It is a missing ownership proof on a
specific post-native-create error path. Enabling `kill_on_drop` would neither
install the public guard before that conversion nor supply a successful reap
receipt. Runtime best-effort orphan handling is not this application's drain
protocol.

An owner restricted to successful Tokio spawn returns could still be useful,
but must be explicitly scoped as such; it cannot honestly meet the requested
full spawn/failure guarantee.

### The remaining successful-return handoff is also wider than a Child Drop fix

At this baseline, `start_admitted` holds a **borrowed** configuration guard;
`control_reserved` owns a Reservation and passes only `Some(&lease)`.
Reservation Drop removes its operations entry. A detached worker must receive
the actual protecting lifetimes before spawn, not just cloned Settings, PM or
an Arc to the configuration mutex. An owned mutex guard can be moved, but that
fact alone does not transfer the reservation or define publication success.

The current publication sequence is lifecycle insertion, then running/player
lock waits, player/console activation, RunningMap insertion, and **then**
reader/monitor/metrics task setup. Disarming cleanup at map insertion does not
prove monitor handoff on an unexpected unwind in that following setup.
Disarming later instead requires coordinated rollback of already visible
session state, while real Stop/Kill/retirement can observe that same child.
A catch-unwind around a future which itself owns the sole child drops that
child while unwinding; catching the error afterwards is too late to retain it.

Consequently, the localized alternatives were rejected: async cleanup spawned
from Drop while releasing admission; a Jobs-only detached task; a post-return
Child wrapper advertised as covering all native spawn errors; or cleanup which
abandons a failed reap after the existing 10s Stop budget. None supplies both
the required ownership and the unchanged pre-snapshot shutdown barrier.

The next real implementation needs a native owner that captures the native
child **before fallible async-stdio conversion**, plus an explicit transfer of
configuration/reservation and a publication/monitor commit protocol. Using
the underlying standard command is a candidate, not an implemented solution:
it requires a compatible child backend for the current
`RunningServer.child: Arc<Mutex<tokio::process::Child>>`, short kill/try-wait
access, all platforms and the existing pipe readers. It is not safe to silently
replace those OS/lifecycle semantics within a small `cmd.spawn()` wrapper.
This does **not** mean ownership-only work requires enabling Restart or
migrating every intent ingress first; those remain separate later gates.

### Verification needed before accepting that implementation

Tests must call the **same service helper and publication/cleanup code used
in production**, not a copy of its state machine. In addition to the existing
matrix, inject native-create-success followed by each stdio-conversion failure
and panic, alongside the later missing-stdio cases. Gate running/player locks,
drop the waiter, issue existing Stop/Kill, and begin quit before publication.
Assert exact-child ownership and retained admission/reservation through actual
reap; no replacement touched, no false Start/Crash or completed shutdown.
Include panic at each partial publication/monitor-transfer boundary, failed
kill/reap retries, reader drain/EOF and unrelated-target responsiveness.
Stop on an unpublished ordinary Start must not silently acquire the new
pending-intent cancellation semantics in this ownership-only increment.

No new synthetic tests were added merely to restate those requirements.
All Rust/native tests, build, clippy and GUI checks for this recheck are
**NOT RUN**. Context7 again served current rather than indexed 1.53.1 docs;
the new internal-spawn finding comes from the pinned local source above.
Production process, guards, UI contract, Windows CLI, Wayland DnD,
dependencies/lockfile and release/version remain unchanged.
