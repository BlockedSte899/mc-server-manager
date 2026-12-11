# BrassMC local CLI — iteration 1 (unreleased)

This is source work on `ui-motion-ci`, **not a release or version bump**. Existing
2.1.0 release assets do not acquire these changes. This authority follow-up has
not been compiled or runtime-verified locally: Cargo builds/tests/clippy, Nix development/builds and GUI launches were
explicitly prohibited after an OOM. Do not treat source inspection as security
certification.

**Review safety gate:** CLI `restart` is **disabled**, returning `not_supported`
before inventory IO or any Stop/Start. The current generation/reservation model
does not atomically order restart publication against a later GUI Stop/Kill.
The Linux single-authority gate below is not a global cross-process *server*
ownership guarantee and does not establish last-user-intent ordering. These
remain functionality limits, not merely untested promises.

Reassessment after user-reported successful CI `72b2e93`: Restart still cannot
be enabled as an isolated CLI action. See the [concrete gaps, automation-policy
decisions and gated implementation/test plan](cli-restart-safety.md).
That CI result was not fetched or rerun here and does not cover the new
reassessment regression or prove the proposed lifecycle guarantees.

## Usage

```sh
brassmc list
brassmc status
brassmc status my-server
brassmc start my-server
brassmc stop my-server
brassmc restart my-server   # not_supported (fail closed; no Stop/Start attempted)
brassmc --json status my-server
brassmc list --json
brassmc --help
brassmc --version
```

With **no arguments**, Linux first atomically acquires its authority endpoint:
only the winner loads settings/creates CoreState/starts the GUI and workers.
A repeated launch authenticates the existing owner and submits internal `show`.
It returns `0` only after a `shown` acknowledgement; failures return `1`, never
falling through to a manager, a different endpoint, settings path or namespace.
Windows/macOS/other platforms keep their previous GUI startup behavior.
Any arguments enter CLI parsing
**before** loading settings, creating CoreState/process manager, renderer, GUI,
notifications, autostart, scheduler or backups. Invalid arguments never fall
through to GUI startup. Compatibility launchers still only forward to adjacent
`brassmc`; no launcher, package, lockfile or dependency changes.

`--help`, `--version` and invalid arguments do not acquire ownership or create a
GUI. Action commands remain client-only. `show` is an internal protocol action
for a repeated no-argument launch, **not** an additional CLI command.

Open a compatible GUI first. Its tray-hidden background instance remains usable.
There is **no new daemon/start-manager command**, autolaunch, offline settings
reader, alternate data directory, `--socket`, host/port, remote control, config
editing, arbitrary console command, kill, delete or all-server mutation.
The CLI is only a client of the already-running manager. It reads no application
settings, metadata, worlds, logs or tokens directly.

Server IDs are exact, case-sensitive IDs returned by `list`, **not display names**.
IDs must be nonempty, at most 200 UTF-8 bytes, not `.`/`..`, not begin with `-`,
and contain no slash, backslash, NUL or control character. Quote shell arguments
normally. There is no shell evaluation inside BrassMC.

`list` and `status` without ID both return the current inventory/status snapshot.
`status ID` selects one server. Output fields: `id`, `name`, `core`, `mc_version`,
`state`, nullable `pid`, nullable `uptime_secs`. Missing/invalid/ambiguous IDs are
errors, not a fake stopped server. `stopped` normalizes the existing empty
StatusInfo; `running` means tracked process, **not Minecraft readiness**.
Snapshots are not a single atomic observation of every child.

Start rejects running/stopping or reserved targets. Stop rejects stopped or
already-stopping targets. The `restart ID` syntax remains recognized for clear
diagnostics/JSON, but is not an executable operation, regardless of target status.
The CLI's process-control enum cannot represent Restart and there is no CLI
Stop → Start pipeline. Package/release version is unchanged, but IPC protocol is
now **3**: the new client rejects protocol-1/2 managers **before sending commands**,
including older unreleased 2.1.0 builds without mandatory ownership/Show.
Successful Start/Stop mutations return
the resulting status snapshot, not a promise that the server will stay running.

## Output and errors

Human output is a tab-separated table. Control characters in server-controlled
text/errors are escaped, together with bidi/directional controls U+061C,
U+200E–200F, U+202A–202E, U+2066–2069, deprecated U+206A–206F, and line/paragraph
separators U+2028–2029. Ordinary Unicode remains readable. JSON stdout escapes
these same characters with JSON `\uXXXX` escapes, preserving decoded string
values (not human-style literal backslash text). This is not complete Unicode
confusable, grapheme, width or zero-width-format sanitization. Human errors go
to stderr. Empty inventory prints `No servers.`.

`--json` anywhere in an action command requests **one JSON document on stdout**,
including usage/transport/service errors. It is not inferred from TTY detection.
Help/version are human-only; combining them with `--json` is a usage error.

```json
{"protocol":3,"version":"2.1.0","result":{"outcome":"success","servers":[{"id":"alpha","name":"Alpha","core":"paper","mc_version":"1.21.1","state":"stopped","pid":null,"uptime_secs":null}]}}
```

```json
{"protocol":3,"version":"2.1.0","result":{"outcome":"error","error":{"code":"not_running","message":"No running BrassMC instance for this user. Open the GUI first; no manager was started"}}}
```

Exit codes: `0` success/help/version, `2` argument/ID usage error, `1` other error.
Message wording is diagnostic; automation should use `result.outcome` and
`error.code`. Codes include `not_running`, `not_supported`, `access_denied`,
`incompatible`, `timeout`, `connection_lost`, `unavailable`, `bad_frame`,
`not_found`, `inventory_unavailable`, `stale`, `rejected`, `shutting_down`,
`too_large`, `internal`, `usage`, `not_ready`, `show_failed`. `rejected` carries the existing service error;
iteration 1 does not reclassify all legacy lifecycle error strings.

**There are no automatic retries.** Timeout, disconnection, panic or shutdown
after complete submission may mean the action already ran or is still running.
Check status (in the correct instance); do not blindly retry a mutation.
Request UUIDs correlate responses, **not persistent deduplication/exactly-once
receipts**. Ctrl+C/client death is not a rollback/cancel-server command.

## Actually implemented platform boundary

* **Linux only**, abstract AF_UNIX stream namespace, same kernel network
  namespace, kernel-verifiable current-user credentials. No TCP, HTTP or public
  network API is added. The existing optional Slint debug MCP facility is
  unrelated and is not used by this CLI.
* Windows, macOS, Android, BSD and other targets return explicit `not_supported`
  for action commands. No guessed Windows named-pipe ACLs or insecure pathname/
  TCP fallback. Normal GUI behavior on those platforms is unchanged.
  The [Windows security/protocol gate](windows-cli-security.md) records the
  current docs/pinned-source assessment, a portable test-only policy matrix
  and required native CI. No Windows IPC or console-output fix is enabled.
  Release GUI-subsystem stdout/stderr and launcher redirection remain unverified,
  including delivery of `not_supported`, help and version output.
* Setuid/setgid real/effective-ID mismatches are refused. Unavailable peer
  credentials, missing/nonpositive peer PID, overflow/unmapped UID or inability
  to read/parse the kernel overflow-UID sentinel fail closed. Authentication
  reads only bounded `/proc/sys/kernel/overflowuid` kernel identity metadata;
  it never reads application settings. Kernel/procfs and the launch environment
  must be trusted. Platforms/sandboxes blocking these facilities are unsupported.
* Kernel abstract-socket and peer-credential APIs are implemented but **not
  executed/compiled locally in this iteration**. Native/cross-user/namespace tests and
  supported architecture certification remain outstanding.

## IPC security boundary and lifecycle limitations

Discovery name: abstract `dev.mcsm.manager.cli.uid-<uid>` (leading NUL is kernel
abstract addressing, **not a pathname**). There is no shared `/tmp` path,
XDG-runtime-directory trust, symlink traversal, permission-fixing chmod, stale
socket unlink, token/lock file or environment-selected alternate endpoint.
Atomic kernel bind permits one owner per UID/network namespace. The name is
intentionally **not versioned**, so mismatched versions do not silently route to
parallel discovery names.

Both sides verify Linux `SO_PEERCRED` UID and a positive PID **before** receiving
commands or sending the hello/core information. The server also authenticates
before allocating a connection task. A foreign user can squat on the predictable
abstract name or flood its accept backlog, but cannot authenticate as the owner:
CLI/server fail closed, never remove/rebind their endpoint or contact a fallback.
Availability against local resource exhaustion is not guaranteed.

UID/GID and overflow-UID safety are established once at bootstrap, before the
client runtime or primary startup. The authority and forwarded Show use that
immutable identity; async accept/request paths never reread procfs. Cheap
real/effective UID/GID getters recheck it before authentication and request
admission (also after handshake waits), without weakening `SO_PEERCRED`.
Setuid/setgid launches and any observed later identity change fail closed,
including a change where both real and effective IDs match each other but not
the bootstrap snapshot. An accept-side change logs the error and retires IPC
accept while retaining authority ownership; a post-handshake change returns
`access_denied` instead of dispatching. Neither path stops servers or reloads
data. This process must **never change credentials**; no setuid/setgid operation
is introduced. These checks are not an atomic sandbox against hostile
credential-changing code, transient change-and-restore, or privileged changes to
trusted kernel mapping metadata.

### Linux production authority / repeated GUI launch

The fixed, unversioned abstract endpoint is acquired with a **standard-library
listener before settings, startup environment changes, Tokio threads, CoreState,
notifications, server-directory creation, bridge, timers or boot/autostart**.
No GUI/platform is initialized by a secondary. Exactly one kernel bind wins
within the current UID/network-namespace scope. Other bind failures are fatal
startup errors, not permission-repair/rebind/fallback opportunities.

The non-cloneable `Authority` capability gates the only Linux production
`run_gui` factory. On `AddrInUse` the secondary is only an authenticated Show
client, including when connection, hello, compatibility, readiness or ack fails.
The primary keeps the original bound descriptor as a function-owned capability;
a private duplicate is registered with Tokio. Registration/runtime/window failure
unwinds ownership, never retries a manager. On normal exit the original listener
outlives graceful server/job cleanup and local runtime destruction. Accept
continues to reject requests during quit; explicit service close drains bounded
connection tasks after `shutdown_all`. It never cancels an owned lifecycle job.

Early bind is **not readiness**: before the accept task starts, a hello deadline
reports `not_ready` without submission. Afterwards Hello advertises
`starting|ready|shutting_down`; a raw client cannot bypass those checks.
`ready` is published only by a callback queued onto the real UI loop after
successful window.show/controller wiring. Starting/busy/unreachable may need a
later explicit retry; there is no automatic takeover, queue of launch requests,
or new manager on failure. A listener failure retains the original bind until
exit rather than allowing a competing authority to start.

Show uses the existing UI-thread Desktop controller: show, unminimize, existing
presentation visibility handling, and best-effort compositor focus. It does
not change screen selection/drafts, create another window, restart servers,
reconfigure tray, or quit the application. Both core and desktop quitting reject
Show, including requests already queued before quit. A canceled UI waiter is
ignored before showing. `shown` is sent only after the controller succeeds,
not merely after queueing; it is **not proof of compositor-granted keyboard focus**.
Show failure/ack timeout is an error and cannot revive a quitting authority.

### Limits: not a global singleton or server lock

* The gate covers cooperating production entrypoints in this implementation
  and **one UID/netns scope**, not every process capable of constructing a
  library CoreState or running Java. Development presentation galleries do not
  become production managers.
* A currently bound old protocol owner causes an explicit incompatibility error
  with **no settings load/new manager** in the new process. No commands are sent.
  However, a pre-IPC build, an older build still starting before its late bind,
  another user or another network/user namespace may not participate in this
  guard at all. **Close old/nonparticipating managers before upgrading.** An old
  process that ignores this guard cannot be retroactively constrained.
* Separate network namespaces have separate discovery namespaces and may each
  acquire the same numeric UID/name. There is no cross-namespace probe, fallback
  or global protection; do not manage a shared tree from those instances.
* A crash can leave untracked Java children; losing a socket does not prove that
  all children exited. There is no PID scan, adoption, foreign-process kill or
  crash recovery protocol. Do not treat CLI `stopped` as a global process census.
* Windows/macOS and other GUI launches remain outside this single-instance
  contract; action CLI remains `not_supported`. Shared folders across those
  managers/users and hostile external writers are not serialized by this gate.

Hello carries protocol revision, application version, availability and a per-authority random
instance UUID. Each request repeats those plus a fresh request UUID, and every
response echoes the identities. Exact version/protocol mismatch is rejected;
old GUI binaries with no listener are undetectable by this discovery scheme. The connection is pinned
through hello/request/response, with no reconnect/replay/failover. Restarted
services have new instance UUIDs; stale tickets fail. A new deliberate CLI
invocation discovers the then-current instance. Protocol revision must change
when incompatible protocol semantics change, even while the unreleased package
version remains 2.1.0; version strings are **not executable signature attestation**.

Other processes with the **same UID**, root, ptrace/capability holders or a
compromised kernel are trusted/outside this boundary. Peer credentials authenticate
an OS user, not the genuine BrassMC executable. Malicious same-user code can
impersonate the API or read/alter that user's application files anyway. No claim
of protection from that adversary or different deployments of the same UID.

Framing: unsigned 32-bit big-endian byte length followed by one UTF-8 JSON object.
Hello/request limit **4096 bytes**, response limit **256 KiB**, no zero length.
Lengths are checked before payload allocation; response serialization is bounded.
JSON denies unknown fields on protocol records and duplicate record fields.
The server requires request write-half-close before admission, rejecting appended
frames/garbage. Any framing failure discards the connection (no reuse or
resynchronization). At most 1024 inventory rows; excess is an explicit error,
never a silently truncated success.

Deadlines: connect ≤3 s; server hello + complete request + write-half-close share
one absolute **3 s** budget; client hello ≤3 s; server result wait ≤60 s; response
write ≤3 s; client total exchange ≤**90 s**. The conservative phase sum is
3 s connect + 3 s server handshake + 60 s result + 3 s write = **69 s**,
leaving 21 s client margin, rather than the previous insufficient 65 s.
These are timeout budgets, not hard real-time guarantees for a stalled executor
or synchronous setup/serialization. Slow partial bytes do not reset deadlines.
Repeat-launch Show uses a shorter **15 s** client exchange budget and a **3 s**
UI acknowledgement budget (within that total). A response with empty inventory
success is not accepted in place of `shown`.
There are **8 socket-task permits** and **8 connection/owned-operation permits**:
the separate socket permit also bounds connections still sending a timeout reply
after their owned work finishes. There is no unbounded task
queue; overload closes the connection. Kernel backlog/resource limits are
additional OS limits, not application request queues.

Once admitted, execution is a separately owned task with the existing lifecycle
Jobs guard and its connection permit. Deadline/client cancellation drops only
the waiter; **it does not abort** an admitted Start/Stop/reap or release its reservation
while work can still run. The permit remains until real work finishes, including
work finishing after a timeout. Existing graceful quit waits for Jobs and the
process manager's own cleanup; this API adds no shutdown action/deadline. An
underlying long/stalled operation may occupy a permit indefinitely: there is no
safe invented force-cancel for existing lifecycle futures.

## Integration with existing server authority

Only the running manager reads its own settings/inventory. It uses the existing
physical `manager::inventory` (excludes mismatched/duplicate metadata claims and
symlinked directories), settings directory epoch and inventory revision fences.
Mutations reserve the existing exact directory through `runtime::reserve`;
the reservation is compared to the inventory's captured origin. Existing
per-server operation/configuration serialization excludes starts, watchdogs,
metadata/core changes, deletes and settings-root switches during each admitted
CLI Start/Stop.
Unrelated servers/timers continue normally; no independent process manager exists.

The new crate-private `process::control_reserved` calls existing generation-bound
Stop and existing `start_admitted` using the reservation capability. Stop cannot
redirect to an ABA replacement. Start rechecks the pinned directory under the
configuration lock and after Java discovery; fresh metadata, jar/core checks,
quit admission, child IO, monitoring, notifications, escalation and reaping are
the existing service implementations. Public Start/Stop APIs are unchanged.
There is deliberately no Restart variant in this helper. Reservations alone
cannot invalidate an earlier restart after a later GUI Stop/Kill: after retirement
there may be no `RunningServer` to receive that intent; Java discovery and the
spawn-to-publication interval also need an atomic shared intent fence. Since
that fence is not implemented, CLI Restart is rejected unconditionally rather
than claiming to solve the race with a status/generation check.
The existing GUI Restart is not a safe workaround for the stronger shared
intent guarantee; it still sequences Stop and ordinary Start. No automation
or console acceptance policy has been silently changed to enable the CLI.

Standalone Start retains the existing service's admission semantics; a Stop
while a Start is still unpublished is not a universal cancellation of that Start.
This change does **not** establish last-intent-wins ordering for every GUI,
console, scheduler/watchdog and CLI action, nor cross-process ordering. Implementing
that broader policy requires a separately agreed lifecycle change and tests.

External same-user filesystem writers do not participate in in-process leases:
this does not make lifecycle launching an OS-wide atomic filesystem transaction.
Existing start's artifact/path assumptions remain; do not deploy against an
untrusted writable server tree. No server data format or Slint callback/property
contract changes; no `@testable` properties or GUI redesign.

## Synthetic tests / verification ledger

Added unit tests cover parser/ID/unknown and duplicate fields, stale version/
protocol/instance, escaped terminal text, bounded malformed/truncated/fragmented
framing, partial-stream timeout, same-user kernel credentials via unnamed socket
pair plus wrong-UID predicate, random abstract-name bind contention/close/rebind,
production handshake stale tickets and appended data before admission, waiter
cancellation/timeouts retaining owned permits, overload bounds, isolated inventory/
unknown IDs/quit, missing-jar Start, shared reservation authority,
ambiguous metadata and symlink target rejection. Fixtures use temporary directories,
in-memory streams/oneshots, unnamed socket pairs and one random test-only abstract
listener. No Java, child server, real settings, external network, clipboard or GUI.
Actual foreign-user/setuid/namespace injection is **not** simulated as proven OS
isolation; those require a separately authorized isolated platform test.

Review follow-up adds **5** test functions (**19** CLI tests total): fail-closed
Restart before inventory/quit; independent production Stop/Kill entry points on
an empty synthetic manager in both admission orders while the configuration
gate is held; protocol-1 refusal at unchanged release version; bidi/JSON roundtrip;
and timeout phase margin. These are admission/format tests, **not** a native
process-race test or evidence of a global intent fence. No child is spawned.
`restart_admission_rejects_in_both_orders_with_empty_manager_stop_or_kill`
checks two explicit call orders and a `not_supported` admission result. The held
configuration lock is fixture context; it does not prove cancellation, queuing,
spawn publication ordering or a real Stop/Kill race.

The authority follow-up adds **11** CLI test functions (**30** total): one-shot
factory selection/no fallback, injected primary thread-spawn/window failure,
registration failure/descriptor ownership, startup-before-accept not-ready,
ready/Show/shutdown on a random abstract endpoint, delayed/canceled Show ack,
older hello rejected before request bytes, explicit/negative/missing Show ack validation, raw
starting/quitting rejection, and production source wiring. Injected startup
errors are not real resource-exhaustion tests. No production discovery name,
real configuration, Java process or third-party service is used.

The existing Linux headless desktop test chain now exercises the real IPC
UI adapter for hidden/tray Show, preservation of drafts, canceled queued Show
and rejection during an owned-job quit. It uses the existing testing backend
and fake native tray, not compositor/native-tray proof. No GUI test was run.

The review correction adds one cached-identity predicate/source-wiring test
(**31** CLI tests total), without changing actual process credentials. Desktop
IPC checks explicitly await a FIFO UI queue marker with a bounded timeout and
then the real acknowledgement with a bounded timeout. Canceled Show is checked
while still hidden, before submitting a successful Show; timeout or missing
sender fails the test, never fabricates success.

The Restart reassessment adds one rejection-only regression (**32** CLI tests
total): valid fixture inventory under held Settings/configuration locks and an
exact reservation, injected obsolete root/epoch, quitting and invalid ID.
It does not test an enabled Restart or actual spawn interleavings; the future
matrix and blocking lifecycle changes are in [Restart safety](cli-restart-safety.md).

CI socket-fixture correction (user-reported run `48527377824`, `18fd4cc`):
the failure at the old `cli/linux.rs:882` was the **final rebind of the same
address after dropping Authority**, not initial acquisition of another test's
UUID name. The test assumed that local owner drop meant immediate last kernel
reference release. Parallel fork/exec fixtures elsewhere in the suite can
briefly inherit CLOEXEC descriptors until exec; the unserved fixture also had
a timed-out client in its backlog. The excerpt alone does not identify the
specific remaining reference, and no local reproduction was run.

All abstract IPC fixtures now use one labeled PID + process-local atomic
sequence + fresh UUID name generator (≤102 bytes), never the production
endpoint. Independent failure cases use distinct names. After readiness/real
contention checks, the unserved fixture drains its nonblocking backlog with a
finite bound. Only post-owner-drop cleanup retries **the exact same address**,
for at most 5s nominally, on `AddrInUse` only; other errors or expiry fail.
No first-bind retries, fresh-name fallback, test serialization or softened
live-owner contention assertion is introduced. Synthetic handshake peers are
awaited with a deadline and aborted/awaited on cleanup timeout; production
lifecycle tasks are not involved or aborted.

The existing atomic-owner test additionally keeps two distinct endpoints
bound concurrently, checks repeated-label name uniqueness, and retains a
duplicated descriptor: cleanup must remain unsuccessful while it is alive,
must fail at an expired deadline, and must rebind after its final drop.
These are extensions of existing tests; still **32** CLI tests, all NOT RUN
locally. Lifecycle/intent work is paused; no production behavior changed.

The [experimental test-only intent/owned-resource prototype](cli-restart-safety.md#experimental-test-only-prototype-after-611e03b-not-run)
now has **19** tests, with no native backend, production module or ingress.
It separates generation-bound deferred cancellation from one-use current-user
authorization snapshots. The latter do not implement real authorization.
Not every test starts an owned worker, and Stop/Kill behavior is not differentiated;
`kill_recorded` is bookkeeping only. This does not enable Restart or extend the
active CLI guarantees. Synthetic scopes/children are not native root/session/
process or graceful-shutdown verification.

The subsequent [native handoff assessment](cli-restart-safety.md#native-handoff-assessment-at-a39af35-production-remains-blocked)
adds a test-only real Jobs-guard/fake-child adapter and three tests. They check
guard retention/admission rejection, not actual RunningMap publication or
CoreState shutdown. The assessment identifies the atomic handoff and
pre-snapshot barrier changes required before replacing production spawn.
User-reported green CI `a39af35` was not fetched/rerun and does not cover these
new tests or enable Restart.

The Windows assessment adds **7 portable policy/protocol/output fixtures** and
**1 non-Linux production-rejection regression**, under `cfg(test)` only.
These are synthetic expectations, not a native pipe/ACL/console test or Windows
command enablement; see [their scope and native CI gates](windows-cli-security.md).
Four tests are self-referential executable specs of test-local helpers, not
protection for any production Windows adapter; bind their cases to the actual
adapter when one exists. `request_fixture` does not test Linux `read_frame`.

The preceding **32** CLI tests, the new Windows policy fixtures and **19**
intent prototype tests: **NOT RUN** locally (OOM safety restriction). Build/clippy/GUI:
**NOT RUN** for the same reason. No committed, reproducible validation log for the
current sources is provided here; no formatter/source-check exit codes or PASS
claims are asserted by this document. Historical ignored `.opencode/tmp/cli-*`
artifacts are not current validation evidence. Formatting/source inspection is
not compilation or functional/security verification. No external implementation
report is required to interpret this ledger.

Docs consulted before new APIs: Context7 Rust std abstract SocketAddr/
UnixListener bind docs; Context7 Tokio UnixListener/UnixStream address and
peer-credential docs. Context7 had no exact Tokio 1.53.1 index; the resolved
local **1.53.1** source was also checked (address conversion, nonblocking connect,
SO_PEERCRED, UID/PID, big-endian IO, timeout and JoinHandle drop semantics).
Context7 libc returned only general FFI docs, **not**
the requested identity-query details; getuid/geteuid/getgid/getegid declarations
were checked against resolved local libc **0.2.189** sources. No claim that Context7 alone
verified every syscall or the namespace threat analysis.
For this follow-up Context7 was also consulted for std abstract listener binding,
Tokio `UnixListener::from_std`/nonblocking mode and Slint UI queueing. Exact
Tokio 1.53.1 and Slint 1.18.1 docs were not indexed; current docs plus local pinned
sources were used. The already-used desktop Show transition is reused rather
than a second visibility/tray implementation.
