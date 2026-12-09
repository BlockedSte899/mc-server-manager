# BrassMC local CLI — iteration 1 (unreleased)

This is source work on `ui-motion-ci`, **not a release or version bump**. Existing
2.1.0 release assets do not acquire these commands. Compilation/runtime verification
is pending: Cargo builds/tests/clippy, Nix development/builds and GUI launches were
explicitly prohibited after an OOM. Do not treat source inspection as security
certification.

**Review safety gate:** CLI `restart` is **disabled**, returning `not_supported`
before inventory IO or any Stop/Start. The current generation/reservation model
does not atomically order restart publication against a later GUI Stop/Kill.
There is no single-instance or cross-process server ownership guarantee.
Use exactly one manager; this iteration is **not** a complete race-safe lifecycle
solution. These are functionality limits, not merely untested promises.

## Usage

```sh
brassmc list
brassmc status
brassmc status my-server
brassmc start my-server
brassmc stop my-server
brassmc restart my-server   # not_supported (fail closed; use the GUI)
brassmc --json status my-server
brassmc list --json
brassmc --help
brassmc --version
```

With **no arguments**, the normal GUI opens. Any arguments enter CLI parsing
**before** loading settings, creating CoreState/process manager, renderer, GUI,
notifications, autostart, scheduler or backups. Invalid arguments never fall
through to GUI startup. Compatibility launchers still only forward to adjacent
`brassmc`; no launcher, package, lockfile or dependency changes.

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
now **2**: the new client rejects a protocol-1 manager **before sending commands**,
including an older unreleased 2.1.0 build with unsafe restart semantics.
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
{"protocol":2,"version":"2.1.0","result":{"outcome":"success","servers":[{"id":"alpha","name":"Alpha","core":"paper","mc_version":"1.21.1","state":"stopped","pid":null,"uptime_secs":null}]}}
```

```json
{"protocol":2,"version":"2.1.0","result":{"outcome":"error","error":{"code":"not_running","message":"No running BrassMC instance for this user. Open the GUI first; no manager was started"}}}
```

Exit codes: `0` success/help/version, `2` argument/ID usage error, `1` other error.
Message wording is diagnostic; automation should use `result.outcome` and
`error.code`. Codes include `not_running`, `not_supported`, `access_denied`,
`incompatible`, `timeout`, `connection_lost`, `unavailable`, `bad_frame`,
`not_found`, `inventory_unavailable`, `stale`, `rejected`, `shutting_down`,
`too_large`, `internal`, `usage`. `rejected` carries the existing service error;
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
* Setuid/setgid real/effective-ID mismatches are refused. Unavailable peer
  credentials, missing/nonpositive peer PID, overflow/unmapped UID or inability
  to read/parse the kernel overflow-UID sentinel fail closed. Authentication
  reads only bounded `/proc/sys/kernel/overflowuid` kernel identity metadata;
  it never reads application settings. Kernel/procfs and the launch environment
  must be trusted. Platforms/sandboxes blocking these facilities are unsupported.
* Kernel abstract-socket and peer-credential APIs are implemented but **not
  executed/compiled in this iteration**. Native/cross-user/namespace tests and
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

The first successful GUI bind owns **only the CLI discovery endpoint**. If
another GUI is explicitly launched, its CLI binding fails visibly on stderr;
it neither replaces the listener nor stops either manager's servers/timers.
**The second GUI still has its own independent ProcessManager, settings,
scheduler/autostart and lifecycle controls. It can start another process for
the same server tree.** Reservations/status/generations are process-local:
`stopped` in the CLI does not prove that another GUI has no child for that ID.
Even read-only status is an instance-local view, not a global process census.

The first instance does not reliably discover a second/older/different-namespace
GUI, and **does not automatically disable CLI mutations when one exists**.
There is no safe complete ambiguity detector in this scope: a bind failure is
seen by the losing GUI, not proof of exclusive server ownership in the winner.
No advisory socket probe or PID scan is presented as such proof. Preventing
this requires an agreed mandatory cross-process server-ownership/startup design
covering *every* GUI and background control path; it is not implemented here.
Use exactly one manager. Do not use CLI mutations with multiple managers or rely
on CLI status to decide that their shared tree is idle. There is no attach-by-PID
or instance selector, and no global single-GUI-instance mechanism. Existing
multi-GUI scenarios are unchanged, **not made safe** by this feature.

Hello carries protocol revision, application version and a per-service random
instance UUID. Each request repeats those plus a fresh request UUID, and every
response echoes the identities. Exact version/protocol mismatch is rejected;
old GUI binaries with no listener are unavailable. The connection is pinned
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
There are **8** shared connection/owned-operation permits, with no unbounded task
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

All **19** CLI Rust tests: **NOT RUN** (OOM safety restriction). Build/clippy/GUI:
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
