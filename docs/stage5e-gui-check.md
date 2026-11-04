# Stage5e — Wizard / Import / Export checkpoint

Final independent gate **PASS: 181 lib + 8 integration**, fmt/clippy
`--workspace --all-targets -D warnings`, MCP build and `git diff --check`.
Offline headless MCP checkpoint and independent scoped review/recheck also
**PASS**. Final Nix source snapshot build also **PASS**; stage 5e is complete,
without a commit.
No live catalogs, core downloads, successful native installer/Create/Import,
Minecraft boot, portal interaction or Wayland rendering is claimed.
Main final gate log: `.opencode/tmp/stage5e-final-check.log`.
Prior source snapshot `.opencode/tmp/stage5e-baseline/{source.tar,tracked.diff}`
is read-only; never restore it over the current worktree. Tracker is owned by
the orchestrator, not this implementation.

Initial builder gate: **170 lib + 8 integration** PASS (baseline142+7 retained).
After review fixes, builder and independent final gates both pass **181 + 8**.
Node fixture script syntax independently passed using cached Node
(`.opencode/tmp/stage5e-node-check.log`; Node is not on the ordinary shell PATH).
Prior
ui-contract §§1–15 verified byte-for-byte against the read-only baseline; new
§16 has exactly47 getter/probe pairs. Full source-file manifest:
`.opencode/tmp/stage5e-files.txt` (32 existing files changed,13 added).
The follow-up source manifest is `.opencode/tmp/stage5e-review-files.txt`.
Final Nix source-snapshot build log: `.opencode/tmp/stage5e-nix-build.log`
— **PASS**, successful background command completion received. All changes
after its snapshot are documentation/tracker only.

## Automated / native coverage split

Production controllers run at the end of the existing single headless test
chain (after 5d); no second Slint test thread and no fake UI handlers. Genuine
filesystem staging, ZIP preflight/CRC, SHA1+SHA512, import/export, reservations,
publication and navigation are exercised; only external catalog, discovery,
chooser, core resolution/transfer/installer are injected. Loopback tests call
the real native CF exact-file metadata parser/request and streaming downloader.
Tests never install/run Java. Existing console reader/session regressions stay
in the same gate. `stage5e_ui` measures RU/EN controls at 940×620/1280×820.

Native offline MCP can validate Wizard, inspect safe/untrusted MR/CF and export
real artifact files. It **cannot honestly demonstrate successful native core
creation/import without network**. Do not invent a hidden fixture backend or
claim automated injected completion was a live installer run. Cancellation at
installer barriers, late catalogs/Java/chooser, concurrent collision and root
ABA are automated production-path coverage, not native-MCP observations.

## Completed offline MCP checkpoint

All three runs used newly generated disposable HOME/XDG/server fixtures and
`SLINT_BACKEND=headless`. Testers stopped only their own tracked app processes
and removed only their newly-created fixture roots. Protected source hashes
remained unchanged; no new servers, `.new-job-*` or escape files remained.
Wizard opening permits local Java discovery (`java -version`), not game boot or
installation. Production catalog requests are explicitly deferred until clicked.

| Area | Observed result |
|---|---|
| Wizard routing / fields | New Server → Paper; Proxy → Velocity and its own version label. All ten cores selected through the actual popup. Snapshots only Vanilla/Fabric/Quilt; loaders only four loader cores. Custom input stays available offline; manual Java25 survives core changes. Defaults RAM512/1024 and unchecked EULA match fixtures. |
| Negative Create | EULA toggles both ways; false consent, invalid RAM and `1.21;bad` fail before I/O, retain typed draft and do not create server rows/folders. No successful native Create was attempted. |
| Offline inspection | Standard MR → Fabric1.21.1/0.16.10; standard CF → Forge1.20.1/47.2.0; legacy embedded pack checksums pass. Typed name survives Inspect; full absolute path stays accessible. Missing/non-ZIP/unsafe/bad-hash inputs fail locally without publication. Import consent toggles both ways. |
| Negative Import transaction | Required CF with fixture key absent fails before core/API/download/installer work; no staged or completed server remains. Ordinary valid packs were never submitted to native Install. |
| Real Export | Actual Paper exports contain three enabled/disabled plugin artifacts. Repeat creates `(2)` without changing the first archive. Full result path/name/count is accessible. No opener runs; unsaved Config MOTD/dirty state survives Export. |
| Navigation guard | Back from dirty Config opens the existing Discard dialog, not Servers immediately. Cancel retains draft; Discard returns to Servers with Import visible. The initial apparent missing-Import discrepancy was this normal guard, not an app defect. |
| Independent archive verification | Every selected export in the completed runs passed the Node ZIP/CRC/index/SHA1/SHA512/fileSize verifier; source hashes remained unchanged. Own Import recognizes each export as Paper with three files without installing it. |
| RU/EN / geometry | Actual Wizard, Import, consent/error and export text checked in EN/RU via real Settings Save. Long paths remain accessible. Screenshots at1280×820;940×620 is automated geometry only. Empty-state routing is automated-only. |
| Post-fix adversarial Inspect | Original reviewer count fixture fails with the 20000-target error (~650ms); conflicting integrity fixture fails (~225ms). Inspector returns non-busy. Rapid path/Inspect changes settle on the latest CF summary without stale errors. New count error also verified in RU. |

Evidence under `.opencode/tmp/`: `stage5e-results.json` (initial partial run),
`stage5e-results-rest.json` (remaining pre-fix UI scenarios), and
`stage5e-fixed-results.json` (final binary). Harness failures in the rest-results
are marked SUPERSEDED by corrected retries; the first run alone was not full PASS.
Native toast-count was not separately measured in the final recheck.

Representative screenshots: `stage5e-wizard-ru.png`, `stage5e-import-ru.png`,
`stage5e-export-ru.png`. UI appearance did not change in the backend fixes;
these are pre-fix UI shots, not a claimed new screenshot run.
Independent verifier logs: `stage5e-verify-{1,2}.log`,
`stage5e-rest-verify{,-ru}.log`, `stage5e-fixed-verify-{1,2}.log`.
Preserved physical archives: `stage5e-exports/`, `stage5e-rest-exports/`,
`stage5e-fixed-exports/`; associated SHA-256/binary logs identify the tested runs.

## Independent review outcome

Initial review found two MAJOR issues: generated legacy override plans could
exceed the advertised count limit, and namespace integrity was not applied to
normal index-file targets. One MINOR concerned late export enumeration bounds.
All three are resolved; no new BLOCKER/MAJOR in independent recheck.
The reviewer repeated 11 targeted regressions and the original immutable
fixtures: count rejection ~514ms versus former successful preparation ~36.7s;
conflicting integrity is rejected. Reports/logs:
`.opencode/tmp/review5e-report.md`, `review5e-fixes-recheck-report.md`,
`review5e-fixes-recheck.log`. Deterministic coverage is detailed below.

## Isolated fixture setup (shell + Node; no Python/npm/network)

Only gui-tester launches the app. From repository root, choose a cached Node:

```sh
NODE=$(command -v node || true)
if [ -z "$NODE" ]; then
  for candidate in /nix/store/*-nodejs-*/bin/node /nix/store/*-nodejs-slim-*/bin/node; do
    if [ -x "$candidate" ]; then NODE=$candidate; break; fi
  done
fi
test -n "$NODE"
"$NODE" scripts/stage5e-fixtures.mjs
FIXTURE="$PWD/.opencode/tmp/stage5e-mcp"
```

Writer refuses an existing fixture folder. It creates **only this directory**:
fresh HOME/XDG, ordinary Paper and Fabric metadata, absent-never-run runtime
JARs, disabled autostart/watchdog/schedules/backups/notifications/tray, small
valid ZIP/JAR artifact bytes, safe MR/CF/legacy embedded packs, corrupt-hash and
traversal fixtures, and protected source hashes. No API keys/real player data.
All manifests/archive data are generated with Node built-ins, including a
small standards-compatible ZIP writer (CRC/central directory); no dependency
download, Java or archive CLI is required.

```sh
# Only gui-tester: use its normal tracked-process launch facility if available.
nix develop -c -- env \
  HOME="$FIXTURE/home" XDG_CONFIG_HOME="$FIXTURE/xdg-config" \
  XDG_DATA_HOME="$FIXTURE/xdg-data" XDG_CACHE_HOME="$FIXTURE/xdg-cache" \
  SLINT_BACKEND=headless SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=9223 \
  target/debug/mc-server-manager > "$FIXTURE/app.log" 2>&1 &
echo $! > "$FIXTURE/app.pid"
```

Use the Slint MCP endpoint `http://127.0.0.1:9223/mcp`, discover its tools first.
Interact by element IDs/accessibility, not screen coordinates/mouse tooling.
Opening Wizard performs local Java **discovery** (`java -version` if present),
never Java installation or MC execution. Catalogs do not auto-fetch. If even
discovery is disallowed at a checkpoint, skip native Wizard open and explicitly
record that limitation; automated discovery is injected. Do not press any
server Start/Restart action or successful native Install/Create.

## Native MCP checklist (record actual PASS/FAIL, no inferred PASS)

1. Two fixture cards; every metadata runtime remains absent. New Server and
   empty-state New Server choose Paper; Velocity Proxy chooses Velocity and its
   own version label. Empty-state routing may use a second fresh isolated root,
   never delete fixture cards solely to simulate it. Production tests cover it
   automatically if no second-root MCP check is performed.
2. Wizard Back, name/custom version, all ten cores; snapshots only
   Vanilla/Fabric/Quilt; loader entry only the four loaders. No catalog request
   on open/core change. **Do not click Load versions/loaders** offline.
   Verify custom inputs remain available without catalogs. Java/RAM defaults
   512/1024, manual Java25 remains on core changes (system discovery may yield
   none; its explicit hint is expected). Both consent transitions are real.
3. With EULA false, Create shows the inline consent error, retains drafts and
   creates no row/folder. With consent true, invalid RAM or invalid token
   (`1.21;bad`) fails before I/O. Return to Servers without executing a valid
   Create. Busy/back/cancel semantics are automated, not faked via setters.
4. Import opens unchecked EULA; enter the **full absolute path** to
   `$FIXTURE/packs/ordinary.mrpack` into `ImportScreen::path` and click Inspect
   offline. Summary Modrinth/fabric/1.21.1/0.16.10, one eligible override, no
   server created. Inspect `ordinary-cf.zip`: CurseForge/forge/1.20.1/47.2.0;
   legacy embedded pack verifies checksums without download. Typed name survives
   Inspect. Path/root probes contain full path, not an elided secret substitute.
5. Inspect `unsafe.zip`: localized path error; assert no
   `$FIXTURE/escape-stage5e.txt` and no server root output. Inspect
   `bad-hash.mrpack`: checksum error. Invalid path/format/ZIP shows local error,
   no toast storm/partial server. Consent checkbox toggles in both directions.
6. Optional genuine offline negative **transaction**: Inspect required-cf.zip,
   then accept EULA and Install **only with fixture key=null**. It fails for
   missing CF key before any core/API/download/Java boundary. No new row or
   `.new-job-*` remains. This is not a successful core install. If not run,
   record automated-only coverage instead. Ordinary valid packs must NOT be
   submitted to native Install offline.
7. Open Paper fixture → Config → `ExportPanel::export`. It must produce a real
   `.mrpack`, show full accessible result path/name/files=3, not start a file
   manager or change Config draft. Repeat: collision-safe `(2)` output; first
   archive unchanged. Missing mods/plugins and cancellation/concurrent changes
   are covered automatically, not a fleeting MCP Cancel-button claim.
8. Verify each selected export with the independent Node reader, not own import:

   ```sh
   "$NODE" scripts/stage5e-fixtures.mjs --verify "$FIXTURE/servers/exports/paper-fixture.mrpack"
   "$NODE" scripts/stage5e-fixtures.mjs --verify "$FIXTURE/servers/exports/paper-fixture (2).mrpack"
   ```

   It checks actual ZIP bytes/CRC, standard MR fields, core extension, all
   SHA1/SHA512/fileSize values, three enabled/disabled plugin artifacts, absence
   of config/worlds/logs/metadata/secrets, and unchanged source SHA256s. No
   recursive ZIP extraction. Own Import can inspect the export offline and
   report Paper, without doing a core install; automated service roundtrip
   covers actual successful import with injected external core boundaries.
9. Change language via real Settings Save to RU, then EN if desired. Check
   Wizard, Import and Config export labels, editable EULA, errors, long paths
   and scrolling. 940×620 and 1280×820 are automated geometry coverage unless
   native resize tooling actually exists. Capture **one screenshot per screen**
   under `.opencode/tmp/stage5e-*`; never display keys/secret content. The test
   probes are listed exactly (47) in ui-contract §16.
10. Shut down **only your tracked fixture app PID**, verify no MC process was
    spawned and protected hashes still match. Remove only your own fixtures if
    the checkpoint requires cleanup; preserve logs/results/screenshots. No broad
    `pkill`, user HOME edits or user server mutation.

## Focused review-fix automated coverage

The 2 MAJOR + 1 MINOR findings in `.opencode/tmp/review5e-report.md` have scoped
implementation/regression fixes. Independent sign-off and post-fix MCP are
recorded separately above; this section describes the builder's automation,
not a Nix build result. Gate log: `.opencode/tmp/stage5e-review-fixes.log`;
targeted production regressions: `.opencode/tmp/stage5e-review-focused.log`.
UI callbacks/properties and the exact47 probes are unchanged.
Final focused-fix Cargo gate: fmt/clippy all-targets `-D warnings`, **181 lib +
8 integration**, MCP build PASS; `git diff --check` PASS. That adds11 unit
regressions to the prior170+8 gate without replacing the single GUI test chain.
Read-only recheck of the reviewer's original fixtures is recorded in
`.opencode/tmp/stage5e-review-repro.log`: `count.mrpack` now rejects the target
limit in519ms (review's previous acceptance took36.7s); `extension.mrpack` rejects
conflicting size declarations. Both fixture SHA256s remain unchanged. This
standalone probe calls the rebuilt production library, never materializes files
or launches a GUI/installer. These are builder proofs, **not** independent review,
MCP or final source-snapshot Nix acceptance.

* Tiny nested-prefix legacy ZIP (202 members projecting20100 targets) now fails
  the combined20000-target cap. BTreeMap ancestor/range checks remove quadratic
  collisions; source-prefix ranges avoid scanning every ZIP member per mapping.
  Tests accept20000, reject20001, preserve same-slot priority replacement, and
  check combined CF overrides/remote slots before metadata/download/core I/O.
* Namespace integrity now covers all final source representations. Tests cover
  root/legacy/remote conflicting hashes/sizes, compatible mixed SHA1/SHA512 and
  hex case, both actual-byte verifiers, normalized/case aliases, required-vs-
  optional constraints, and unchanged generic/server override priority. Bad
  remote integrity leaves no published server or owned staging and preserves
  an existing protected file; only external transfer I/O is injected.
* Inspector cancellation is cooperative in copy/CRC/planning. A genuine
  settings-read barrier in the unified production-controller chain verifies
  one active driver plus only the latest pending inspection, cancellation on
  path/Back/new-form, and absence of obsolete delivery. Runtime/shutdown Drop
  cancels the reader token rather than aborting owned blocking work.
* Export's bounded production collector checks every entry for cancellation,
  rejects before stat/retention of the first excess artifact and never visits
  later entries. Small-limit tests use real DirEntry values and visit counters,
  including irrelevant-file cancellation; no huge CI directory is required.

## Deliberate limitations / compatibility decisions

* Native Wayland DnD unsupported; rfd portal Choose is production, but a real
  portal is a separate manual checkpoint. Path entry makes inspection genuinely
  MCP-feasible without portals. No picker PASS inferred from injected tests.
* No live catalogs/CDNs/CF authorization/API policy bypass, native installer,
  real MC boot, platform autostart/tray or OS opener was tested here. Stage6 is
  not part of 5e. New catalogs are explicit, never hidden background HTTP.
* Consent initially false (also proxy). Installer cancellation waits safely for
  the child or its bounded 900s timeout/kill+wait, not an unsafe task abort.
* MR exact dependencies keep snapshots/pre/alpha; wildcard/range loader specs
  fail explicitly rather than guessing. Legacy `*` is not silently cleaned.
  Legacy root/minecraft embedded exports/custom override maps remain readable.
* Standard new `files=[]` + server-overrides permits external MR readers without
  invented download URLs. Namespaced `mcsm` stores integrity and allowlisted
  native core identity; own Paper-like roundtrip is lossless. Old exports without
  core extension keep known old Vanilla inference if there is no loader dep.
* `.jar.disabled/.zip.disabled/.jar.disabled.zip` are preserved as file names;
  ZIP artifacts are copied, never recursively extracted. Export is NOT a world
  or configuration backup. Running export is allowed with conflict detection
  and warning, not claimed as a filesystem-wide snapshot against arbitrary
  external ancestor renames (same limitation as Files).
