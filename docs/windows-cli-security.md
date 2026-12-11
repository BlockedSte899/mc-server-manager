# Windows CLI: security/protocol gate, NOT ENABLED

Assessment baseline: `86a1512` on `ui-motion-ci`. No Windows transport,
single-authority startup, console attachment or action implementation is added.
Production action commands remain `not_supported`; normal Windows GUI startup
still uses `run_other_platforms` without the Linux pre-core authority gate.
This is a real functionality gap for Windows users, not a completed CLI.
Linux transport, protocol **3**, package **2.1.0**, dependencies and lockfile
are unchanged. Restart remains blocked independently by its
[lifecycle contract](cli-restart-safety.md).

## Evidence actually obtained

Only Context7 documentation queries and local source inspection were used.
No Cargo/Nix/build/clippy/test, GUI, OS child, real settings/server/data or
network outside Context7 was used. No native Windows verification is claimed.

Context7 resolved Microsoft Win32 documentation and Tokio; it returned
**current Tokio docs, explicitly not indexed 1.53.1 docs**. Local
`Cargo.lock` and cached registry source were therefore checked:

* Tokio resolves to **1.53.1**, using **windows-sys 0.61.2**. Lockfile also
  contains windows-sys 0.48.0, 0.52.0 and 0.59.0 for other dependencies.
  The app has no direct windows-sys dependency; a transitive locked package
  is not an app API import. No dependency or feature was added.
* Cached Tokio `src/net/windows/named_pipe.rs` exposes
  `ServerOptions::{first_pipe_instance,reject_remote_clients,
  create_with_security_attributes_raw}` and raw-handle wrapping. Server create
  wraps `CreateNamedPipeW` and registers the handle with the runtime; it is
  not by itself a before-runtime authority factory.
* ClientOptions defaults to **byte read mode**, generic read/write and
  `SECURITY_IDENTIFICATION | SECURITY_SQOS_PRESENT`. This client read-mode
  setting does **not** choose the pipe type: the server sets byte/message type
  when creating the pipe. Its open path computes
  access only from the generic read/write booleans. Its raw-security-attributes
  overload does **not** provide a custom desired-access mask; supplying
  SECURITY_ATTRIBUTES is not a replacement for requesting precise rights.
* Cached windows-sys exports `GetSecurityInfo`, `SetSecurityInfo`,
  `SE_KERNEL_OBJECT`, SID/token functions and console APIs. This confirms
  declarations only, not safe wrapper lifetimes, token policy or native behavior.
  Its `FILE_APPEND_DATA` and `FILE_CREATE_PIPE_INSTANCE` both equal 4;
  `FILE_GENERIC_WRITE` includes that bit. A broad write grant is not an
  acceptable substitute for a reviewed client-rights allowlist.
* Tokio's **actual pinned** `NamedPipeClient::poll_shutdown` and server
  equivalent call `poll_flush`, which returns success without closing a
  write side. Linux currently requires EOF after the request frame before
  dispatch, and its client calls shutdown before awaiting the response.
  Copying that submission rule onto this named-pipe adapter would stall,
  not establish a Windows submission boundary.

Microsoft sources returned by Context7:

* [GetSecurityInfo](https://learn.microsoft.com/en-us/windows/win32/api/aclapi/nf-aclapi-getsecurityinfo):
  named pipes are supported; owner/DACL queries require READ_CONTROL granted
  when the handle is opened. Descriptor query has races with concurrent
  descriptor mutation. The returned snippet has an inconsistent introductory
  “specified by name” sentence; its handle parameter and API-index description
  specify **by handle**. Do not substitute GetNamedSecurityInfo or a name lookup.
* [CreateNamedPipe](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-createnamedpipea)
  and [ReOpenFile SQOS section](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-reopenfile):
  security access options and identification/impersonation levels.
* [Redirected child process handles](https://learn.microsoft.com/en-us/windows/win32/procthread/creating-a-child-process-with-redirected-input-and-output):
  explicit inheritance and STARTF_USESTDHANDLES setup.
* [CreateFile console section](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew):
  CONOUT$ selects console output even if standard output was redirected.
* [Tokio ClientOptions](https://docs.rs/tokio/latest/tokio/net/windows/named_pipe/struct.ClientOptions.html)
  and [ServerOptions](https://docs.rs/tokio/latest/tokio/net/windows/named_pipe/struct.ServerOptions.html).

These excerpts **do not prove a complete design**. In particular, no native
proof was obtained for GetSecurityInfo on the exact client endpoint with the
intended least-rights open, end-to-end DACL evaluation/owner assignment, client
token authentication, continuous authority ownership or console-handle
restoration across AttachConsole. Those gates stay closed.

## Required design and native gates

These are acceptance requirements, not implemented Windows API recipes:

| Gate | Required proof / fail-closed behavior |
|---|---|
| Identity/scope | Derive a validated binary user SID from the trusted process token. Define logon/session, integrity and elevation policy before choosing a stable, unversioned local discovery name. User SID, logon SID and PID are not interchangeable. No environment-selected endpoint, string-only SID comparison, truncated token buffers or fallback on token-query error. |
| Server creation | Explicit valid owner and non-null protected DACL at creation, not a post-create permissive window. Specify exact allowed trustees and rights, including who can create later instances; reject inherited/broad/unknown/object/callback ACE forms unless explicitly proven safe. Verify owner assignment under supported tokens; do not assume a logon SID can be assigned as owner. |
| Client authentication of server | Open local endpoint with SQOS identification and reviewed data/query rights. Query owner and DACL with GetSecurityInfo on **that already-opened handle**, validate SID/descriptor bounds and ACL semantics, retain that same handle through hello/request/response. A name/PID/version/UUID alone is not authentication. Query failure, null/absent DACL, wrong owner or excess rights means no request. Define the same-user threat boundary explicitly; owner equality is not executable identity or protection from a malicious same-user process/admin. |
| Server authentication of client | Reject remote clients on every instance; validate peer token against the chosen scope before core information/actions. If impersonation is used, tightly bound it and guarantee RevertToSelf before any await/service operation on every error/unwind path. Specify fail behavior if revert fails. PID-to-token lookup alone needs a race/identity proof; do not treat PID as an authentication credential. |
| Authority | Acquire exclusive first-instance ownership **before Settings/CoreState/runtime workers**, retain an owner anchor through shutdown, and prove no zero-instance takeover window while accepting/rearming. Every additional instance uses the same reviewed descriptor. Busy/access-denied/unknown discovery is never permission to start a second manager. An existing owner must authenticate and acknowledge Show; failure never falls through to primary. No versioned name, delete/takeover or TCP fallback. |
| Runtime ownership | A prospective raw bootstrap handle must move once into runtime IO with exact cleanup on registration failure. Tokio's runtime-based creation alone does not satisfy the current Linux-style pre-runtime factory guarantee. Do not introduce threads merely to bypass the ordering problem. |
| Native dispatch | Reuse validated service ingress, exact root/epoch reservations, owned operation/result-timeout separation and shutdown draining. Show acknowledged only after UI-thread handling; listen/connect success is not Ready. No settings/inventory access by a secondary or CLI before admission. |

Scope is an open design decision: the model does not silently choose per-user,
per-logon-session or cross-elevation support. Multi-session/elevation behavior
must be specified with supported/unsupported outcomes before implementation.
This is not a global Minecraft-process lock or crash recovery.

## Protocol-3 candidate, isolated from Linux

Keep existing JSON schemas, mandatory version/protocol/instance/request checks,
strict duplicate/unknown-field rejection, u32 big-endian length prefix,
4096-byte hello/request and 256-KiB response limits. No changes to Linux's EOF
submission rule are made.

A Windows candidate would use **one complete bounded request frame** as the
submission boundary, without requiring a pipe half-close. Reply once and retire
the connection; never parse/dispatch a second request. Reject extra bytes
already observed before admission. Bytes arriving **after** admission cannot
retroactively undo an action, even if eventually detected: document this
transport-specific difference instead of promising Linux's EOF-before-dispatch
rule. A negotiated extension/version change may be needed if an identical
cross-transport submission contract is required; no negotiation is invented here.

Native tests must prove partial IO, bounded allocations, one dispatch at most,
deadlines and teardown without EOF deadlock. Request UUIDs still correlate,
not durable deduplication. Disconnect/timeout after admission still means outcome
unknown, not rollback or permission to retry. Old protocols must be rejected
before sending a mutation, not routed to a new endpoint.

## GUI subsystem console output is a separate release gate

The release canonical binary **and both compatibility launchers** use
`windows_subsystem = "windows"`. Current println/eprintln paths have no Windows
handle setup; this increment does **not** certify even visible `not_supported`,
help or version output. Serialization alone is not stdout delivery.

Before enabling Windows CLI, implement and natively validate:

* CLI-only output setup before any printing, including parse errors, help,
  version and JSON failure. No-argument GUI launch must not allocate/attach a
  console or emit CLI bytes.
* Inspect stdout and stderr independently; preserve valid redirected file/pipe
  handles. If attachment to an existing parent console is necessary for a
  missing stream, preserve/restore the other redirected stream, validate resulting
  handles and check write/flush failures. Never unconditionally reopen CONOUT$,
  replace redirection, or assume successful attachment means both streams work.
* Define behavior when no parent console exists, attachment fails, handles are
  invalid or the pipe consumer closes early. Do not silently claim successful
  delivery, allocate an unsolicited console or fall through to GUI.
* Human success/help/version to stdout, human diagnostics to stderr; JSON exactly
  one existing envelope to stdout without bootstrap/tray logs. Preserve Unicode,
  literal argv, exit codes and redirection through both adjacent-exe launchers.
  Launcher failure diagnostics and waiting/exit propagation need their own tests.

The policy fixture only describes these choices; it does not call GetStdHandle,
AttachConsole, SetStdHandle or perform native writes.

## Delivered test-only matrix and its limits

`app/src/cli/windows_policy_model.rs`, included only under `#[cfg(test)]` on
**all targets**, contains seven portable tests and one additional non-Linux
production-rejection regression. Linux runs the portable fixtures too; Windows
CI need not be the only place the abstract expectations are exercised.

**Four tests are self-referential executable specifications**, not regression
protection for any production Windows adapter:

* `synthetic_security_matrix_fails_closed_for_every_missing_or_denied_gate`
* `synthetic_startup_never_falls_back_to_primary_after_forwarding_failure`
* `windows_candidate_submission_uses_v3_frame_not_unix_half_close`
* `gui_subsystem_output_matrix_preserves_redirection_independently_per_stream`

They assert decisions made by helpers defined in this same test module. When
a Windows adapter exists, bind these cases to its actual policy, startup,
submission and output boundaries; retaining only these local models would not
detect production-adapter regressions. Other tests reuse real Request/Hello
validators or output formatters, and the non-Linux test exercises rejection in
the current production client, but none supplies native Windows IPC coverage.

* Nine **synthetic** security evidence gates: every missing/denied gate and all
  512 verified/unknown subsets. Verified values are fixture input, **not**
  results from GetSecurityInfo/ACL/token parsing. No parser or Win32 adapter exists.
* Synthetic bootstrap choices: creation requires its own verified creation
  evidence, existing owner requires peer evidence + real Hello validation +
  Show acknowledgement, failures cannot become primary. This does not execute
  a startup factory or count Settings calls.
* Bounded complete-buffer frame fixture using the actual Request/Hello
  validators: partial/trailing/double/oversized/invalid frames, old/stale
  identities and unready hello, explicit rejection of Unix-EOF submission.
  `request_fixture` does **not** call or test the current Linux `read_frame`;
  sharing Request/Hello validators is not coverage of its framing/async IO.
  This is not an async reader, native pipe test, response-correlation test,
  dispatcher or new production protocol.
* Per-stream synthetic console/redirection choices and real existing JSON/human
  escaping. No console handle is created, inherited, attached, written or tested.
* On non-Linux, actual production `client` still rejects List/Status/Start/Stop/
  Restart with `not_supported`, without invoking any Windows fixture.

All these tests are **NOT RUN** locally. They make the model's intended policy
reviewable, not production Windows adapter regressions covered or Windows
authentication/startup safe. No dead production module,
`allow(dead_code)`, dependency, FFI or security-sensitive behavior is introduced.

## Recommended authorized native CI matrix — NOT RUN

Use disposable Windows runners and isolated helpers/temporary roots, never Java,
Minecraft, real settings or user data. These are recommendations, not CI
configuration or evidence delivered by this increment:

1. Actual opened-client-handle GetSecurityInfo with exact rights: valid owner/
   DACL, READ_CONTROL denied, malformed/absent/null/inherited/broad/unsupported
   ACLs; verify descriptor allocation lifetime and cleanup. Attempt unauthorized
   second server-instance creation, not merely a successful client connection.
2. Independent token contexts: foreign user, same user/different logon/session,
   standard/elevated/restricted token according to the specified policy.
   Validate SQOS against a malicious server and guaranteed revert on every
   server-side failure; ordinary hosted-runner single-token tests are insufficient.
3. Squatted name, racing GUI starts, creation/registration failures, accept-loop
   rearming/disconnect and shutdown: one authority; zero Settings/CoreState/
   worker activity in secondary/failure paths. Test lifecycle to last anchor
   close, remote rejection, stale/incompatible/not-ready owner and Show ack.
4. Fragmented byte-stream frames with both sides still open: response completes
   without shutdown/EOF; sizes and duplicate/unknown fields fail closed; two
   pipelined frames yield at most one action, delayed extra input never dispatches.
   Response instance/request correlation, old protocol, bounded slow clients,
   read/write errors, disconnected result waiter and owned operation drain.
5. **Release GUI-subsystem binaries**, not only debug console binaries:
   cmd.exe and PowerShell human/JSON to console, stdout file, stdout pipe,
   independent stderr file/pipe, mixed missing+redirected streams, no console,
   failed attach, broken output pipe and Unicode. Assert exact captured bytes,
   silence of unwanted logs and exit codes for usage/help/version/unsupported.
   Repeat through both launchers; prove no accidental GUI/data access.
6. Linux protocol/authority/Show/Restart rejection regressions unchanged.
   Windows functional actions and Restart stay disabled until all their
   independent native/service/lifecycle gates are met.
