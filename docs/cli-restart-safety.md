# Linux CLI Restart: blocked enablement and safe implementation plan

Status: **NOT ENABLED**. Valid CLI `restart ID` remains `not_supported` before
inventory access, reservations or any Stop/Start. Invalid arguments remain
`usage`. This assessment starts from `72b2e93` on `ui-motion-ci`; its successful
CI was reported by the user, not fetched or rerun here. It does not establish
the stronger Restart guarantees below. Current local Rust tests, build,
clippy and native GUI checks are **NOT RUN** after OOM.

This is a source-based gap analysis and proposed design, **not an implemented
intent model or a process-race/security PASS**. Windows and all other non-Linux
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
2. **Automation**: retain the intent captured when work was selected, so
   queued boot/watchdog/scheduled launch work cannot mint a newer Start after
   a user Stop. A genuinely later scheduled occurrence or explicit Start may
   request a new ticket; no permanent manual-stop latch is proposed. A matching
   scheduled Stop should cancel a pending launch, and same-tick actions must
   be admitted without waiting for an earlier long launch. This changes the
   current serial scheduler/skip semantics and needs an explicit policy,
   including same-minute rules and the existing `fired` deduplication.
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

## Required future interleaving matrix (NOT IMPLEMENTED / NOT RUN)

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
