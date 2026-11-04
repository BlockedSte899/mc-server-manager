# Stage 7 — demolition, source rename and delivery checkpoint

Completion date: 2026-11-04. **Stage7 complete: independent gates, rename audit,
review/recheck, fresh Nix build and native packaged GUI checkpoint PASS.** This
is not stage8, a release or a claim that standalone installers were built.
Owner explicitly chose `app/` and **GPL-3.0-only**. No Minecraft/Java, live
catalog API, remote CI, tag/release, Cachix push, Git add/reset/stash/restore/
commit or user Settings operation was performed. GUI tests used isolated
fixtures only. Earlier stages remain uncommitted.

## Provenance and preservation

Read-only before-stage-7 baseline:
`.opencode/tmp/stage7-baseline/{source.tar,tracked.diff,legacy-tracked-files.txt}`.
It was **never extracted over the worktree** or rewritten. Its hashes and the
user-agent byte hashes are recorded in `.opencode/tmp/stage7-audit/` and checked.
`scripts/audit-stage7.py` compares the archived tree **per file using SHA256**,
not HEAD (HEAD predates stages 3–6), and compares the exact `.opencode/agent`
diff against baseline. It also compares Cargo.lock to the baseline, not HEAD.

Result: **148 prior Rust-tree files relocated, 142 byte-identical, six intentional
edits**; no missing file and no unexpected content change. All original nine
GUI integration files, 197 lib tests and untracked Rust/Slint modules are retained.
Active PNG/ICO/SVG/tray.argb and translation bytes are preserved. The additional
`app/icons/source-logo.svg` equals the former `src/assets/logo.svg` byte for byte.
The old ignored Rust build cache moved with the tree to `app/target/` (not
deleted); root `target/`, all prior docs/fixtures and `.opencode` work survive.
User agent model/variant changes are byte-exact and untouched. No lock updates
or dependency-version churn were necessary: the baseline lock is already pruned
of the Tauri GUI framework. `tauri-winrt-notification` (notify-rust's Windows
adapter) and tray-icon's tauri-apps ownership are **not** a webview dependency.

Reviewer-friendly exact manifests (old/current paths, before/after SHA256, reason):

- `.opencode/tmp/stage7-audit/rename.json`
- `.opencode/tmp/stage7-audit/deleted.json`
- `.opencode/tmp/stage7-audit/summary.json`
- `.opencode/tmp/stage7-audit/{agents-before,baseline,generated-schemas}.sha256`

Intentional changes within the moved tree:

| Old relative Rust-tree path → same path in app/ | Reason |
|---|---|
| Cargo.toml | workspace GPL-only license/repository, package description |
| build.rs | capture compile-time Nix XKB fallback, no change to PO/UI generation |
| src/lib.rs | startup env priority; explicitly retain approved XDG app ID before show; module/comment |
| src/services/events.rs | replace obsolete “future Slint/Tauri” comments; ABI unchanged |
| src/services/server/process.rs | remove definition-only StatusEvent, ConsoleLine, ExitEvent DTOs |
| src/services/server/players.rs | remove definition-only PlayersEvent DTO |

`grep` over **all Rust sources, examples and tests** found those DTOs only at
their definitions (ConsoleLine also names a *different*, live SinkEvent variant).
EventSink, ChannelSink, StderrSink, ConsoleScope and every scoped/default console
and player adapter remain. No serialized Settings/ServerMeta/Properties/Velocity
format or userdata location changed. There was no functional lifecycle refactor.

### Exact authorized demolition

Deleted **56 inventoried tracked legacy files**, all with empty diff and no
untracked siblings before deletion: 48 files under `src/` (Svelte/TS/CSS plus
the SVG preserved separately), root `index.html`, `package.json`,
`pnpm-lock.yaml`, `svelte.config.js`, `tsconfig.json`, `vite.config.ts`, and
`src-tauri/{tauri.conf.json,capabilities/default.json}`. The exact 56 paths are
the immutable `legacy-tracked-files.txt` and generated `deleted.json`, not a
recursive cleanup policy. Empty source directories were removed only after
their inventoried files. `node_modules` and `dist` were absent and not deleted.

Also removed only four **untracked generated Tauri schema files** after verifying
their generated ACL/capability/schema contents and recording their hashes:
`gen/schemas/{acl-manifests,linux-schema,desktop-schema,capabilities}.json`.
No generated Rust tree/cache/user directory was swept. `gen_icons.py` stays as
an optional stdlib maintenance tool (default output now `app/icons`); icons were
**not regenerated**. `stage5e-fixtures.mjs` remains a standalone optional Node
builtins fixture/verifier, unaffected by removal of package.json.

## Contracts and package design

See ui-contract **§18**; §§1–17 UI API/probes/semantics unchanged, no new probes or
unsupported `@testable`. Historical `src-tauri/` paths in the inventory and old
stage3–6 ledgers map to `app/`; do not rewrite old screenshot/log evidence.
Binary/library/version/app ID and existing data remain unchanged. Workspace
version and SPDX are authoritative; Nix license is `gpl3Only`. Full GNU GPL v3
text was copied from the cached Slint `LICENSES/GPL-3.0-only.txt`, verified for
header/end and complete text, not an SPDX alias. No fabricated personal author
claim or cache key/token was introduced.

Explicit SLINT_SCALE_FACTOR wins over Settings; otherwise startup uses clamped
50–300% ui_scale (100 leaves native DPI). Explicit XKB_CONFIG_ROOT wins; otherwise
valid AppImage APPDIR data, then compile-time Nix data, then distro defaults.
Tests exercise these **actual pure decisions**, not process-global env races.
Nix keeps native RPATH, DBus and XKB/font closure, icons/desktop/LICENSE/README;
devShell's native LD prefix remains. No GSettings/WebKit/AppIndicator wrapper.
withJava still means optional OpenJDK **17**, not an automatic MC21/25 policy.

Standalone templates target **cargo-packager 0.11.8**, verified against that exact
upstream source tag's Config/CLI/schema (not a guessed Tauri config):
`https://github.com/crabnebula-dev/cargo-packager/tree/cargo-packager-v0.11.8`.
Schema SHA256: `be2dacde535cf7f563791bb54967335006c3681641ec1bb8336eccc60511051b`.
Context7 documentation was consulted. Pinned API details checked: `binariesDir`,
main binary without .exe, `outDir`, **source→destination** files mapping,
resource mapping, `licenseFile`, NSIS installMode/languages and WiX languages.
CLI changes cwd to config parent; the Rust helper therefore emits **absolute**
source/output paths from the repository root. Explicit config means `--release`
does not run cargo build; the drivers do it first. No huge packager library is
linked into the app; tooling uses already-locked toml/serde dependencies.

- AppImage/deb via pinned packager; explicit dlopen Wayland/XKB/EGL/GL/font/DBus/
  X11 libraries and XKB data, not ldd-only guessing. Normal Linux release host
  Ubuntu22.04/glibc2.35. No bundled GPU drivers or cross-distro zero-setup claim.
- RPM via **separate rpmbuild spec/script**, because packager does not support
  RPM. Source paths are explicit, distro native Requires declared, no lifecycle
  scripts/userdata deletion. Reject Nix-store RPATH binaries for distro RPM.
- Windows NSIS + WiX en-US/ru-RU, unsigned. Packager downloads its pinned helper
  toolsets (WiX3.11/NSIS3.09 plus plugins) on the runner. Those helper assets have
  historical tauri-apps URLs; this is not the Tauri app runtime/CLI/frontend.
- License/README installed inside each format; Linux extraction checks license,
  README, desktop, icon, AppImage XKB/dlopen payload. Windows recipe extracts
  NSIS via runner 7z and administratively extracts each MSI to an owned target
  directory, checks installed LICENSE/README SHA256; **not locally executed**.
- Normalizer requires all formats and both localized MSIs, current version,
  nonempty regular files, safe names and no collisions/overwrite. Output owned
  `target/release-assets/{linux,windows}`; stable alias
  `mc-server-manager_amd64.AppImage`. No source/worlds/logs/credentials glob.

CI defaults contents:read; checks run on PR/push/dispatch, native Windows check
is retained, bundles on non-PR runs. Only successful exact-version tag pushes
publish with contents:write in that job alone. Single Nix installer; optional
Cachix only on original-repo main/master/version-tag trusted contexts with a
token, setup before build. Missing token means no cache push. No PR token is
injected and no pull_request_target is used. No remote execution performed.

## Local validation ledger

| Gate | Actual local result / scope |
|---|---|
| fmt + clippy all workspace/all targets, locked | PASS (Linux) |
| cargo test workspace, locked | **199 lib + 9 retained GUI integration + 7 packaging regression tests**, 0 failed/ignored |
| MCP-feature build | PASS, no GUI launched |
| Rename/deletion/agent/lock SHA audit | PASS, 148/142/6 above; baseline and agent byte checks PASS |
| actionlint 1.7.12 | PASS, actual workflow lint |
| shellcheck 0.11.0 + bash -n | PASS, Linux packaging helpers |
| jsonschema 4.26.0, pinned upstream schema | PASS for both templates and both generated configs; **not a real bundle build** |
| rpmspec parse | PASS |
| rpmbuild4.20.1 dummy payload | PASS for spec mechanics/file inventory/Requires; **not a real release binary or portability test** |
| Flake evaluation/source filter | PASS `nix flake check --no-build` on clean path snapshot; filtered store source contains new/untracked app/packaging/license and excludes caches/credentials/legacy. Version 1.1.7, GPL-3.0-only evaluated |
| Final Nix build / payload | PASS, fresh reviewed snapshot gives the same store path as initial build; native runtime closure, full LICENSE/README/desktop and six PNG payloads verified |
| cargo-packager CLI/real AppImage/deb/NSIS/MSI | CLI absent locally; **not built** (pinned API/schema checked only) |
| PowerShell/native Windows/macOS | Not executed locally; CI definitions are not runtime evidence |
| Native GUI/packaged GUI | PASS by gui-tester: debug MCP on Wayland plus actual Nix release outside devShell; release has no MCP, its scope is visual/metadata/native close |

New tests: two lib startup decisions and seven packaging tests (layout/license/
lock dependency audit, source/config/runtime metadata, exact tag validation,
Linux missing formats/no-overwrite, stale/unsafe/empty/colliding artifacts,
config create-new and both Windows localized MSI requirements). Existing
headless production chain, ZIP64 bounded-reader, console-tail/EOF, watchdog,
shutdown/job ownership regressions all still run in the baseline 197.

Logs/artifacts:
`.opencode/tmp/stage7-{check,lints-final,schema,rpm-fixture-corrected,flake-eval}.log`,
`.opencode/tmp/stage7-audit/`, `.opencode/tmp/stage7-upstream/`.
An initial RPM dummy run exposed Nix rpmbuild's non-/usr macro defaults; the spec
now explicitly targets /usr and the corrected run inventories `/usr/bin` and
`/usr/share` paths. The first fixture is **not** a usable release package.
Corrected RPM embedded file digests match the real LICENSE, README, desktop
entry and icon SHA256; only the executable is a harmless shell dummy. The
clean source evaluation snapshot is `.opencode/tmp/stage7-source-eval/`, not
the final build snapshot after review. Nix evaluation's only warning is the
pre-existing apps.default missing optional meta, with other systems omitted.

## Clean snapshot / gates / Nix handoff

Do not git-add simply to make a Git flake see this rename. Create a **new** path
snapshot including untracked app/packaging/LICENSE/scripts, excluding caches,
credentials, old outputs and `.opencode`. Never restore the before7 archive:

```sh
snapshot="$PWD/.opencode/tmp/stage7-source-final" # choose a fresh absent directory
mkdir "$snapshot"
tar --exclude='./.git' --exclude='./.opencode' --exclude='./target' \
  --exclude='./app/target' --exclude='./node_modules' --exclude='./dist' \
  --exclude='./releases' --exclude='./result' --exclude='./result-*' \
  -cf - . | tar -xf - -C "$snapshot"
nix develop "path:$snapshot" -c bash -c 'set -euo pipefail; cargo fmt --all; cargo clippy --workspace --all-targets --locked -- -D warnings; cargo test --workspace --locked; cargo build --locked --features slint/mcp' > .opencode/tmp/stage7-check.log 2>&1
nix develop "path:$snapshot" -c actionlint
nix develop "path:$snapshot" -c python3 scripts/audit-stage7.py
nix develop "path:$snapshot" -c python3 scripts/validate-packager-configs.py --schema .opencode/tmp/stage7-upstream/schema.json
nix flake check "path:$snapshot" --no-build
# Orchestrator's subsequent full build (not done by builder):
nix build "path:$snapshot#default" --out-link .opencode/tmp/stage7-nix-result
```

The flake cleanSource allowlist includes only app/packaging/scripts plus Cargo
files/LICENSE/README; excludes nested target/gen/node_modules/dist/.git/.opencode/
releases. The path snapshot avoids Git's untracked omission; source filter still
rejects build output and credentials. Full package evaluation/build must use a
fresh snapshot after any fixes; do not use stale stage7-dev as final package.

## Isolated native GUI handoff (gui-tester only)

Use the current `target/debug/mc-server-manager` MCP binary first; after the
orchestrator's Nix build use its actual output binary **outside nix develop**,
without inherited LD_LIBRARY_PATH/XKB_CONFIG_ROOT to test packaged closure.
Do not invoke `--help` (it currently opens the GUI, not a CLI help screen).

Create only `.opencode/tmp/stage7-native/<run>/` with a fresh HOME, XDG_CONFIG_HOME,
XDG_DATA_HOME and XDG_CACHE_HOME. Preserve the real session XDG_RUNTIME_DIR,
WAYLAND_DISPLAY and DBUS_SESSION_BUS_ADDRESS for niri/SNI; do not replace user
config files. In that isolated config write `mc-server-manager/settings.json`
with `servers_dir` pointing inside the run, `tray_enabled:false`, all `notify_*`
false, no API key, default scale100/lang en. Empty server directory: **never run
a JAR, Java installer, live catalog or user server**. Existing native stage-6 SNI
readiness behavior is recorded separately, not a required full new tray test.

Build logs already cover `--features slint/mcp`; launch with
`SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=<unused-port>`. Through Slint MCP inspect
Servers/Settings getters and permanent probes, RU/EN preview/save/restart,
scale100/125 with restart and explicit external SLINT_SCALE_FACTOR precedence.
Keep auto-start/scheduler/notifications/tray off in fixtures; compare binary/
translation/icon reachability and app ID. Inspect actual niri window app ID and
one screenshot per visited screen, not stage8 all-screen acceptance. For Nix
binary test unset the dev LD/XKB variables; explicit external scale should still
win. Exercise ordinary close only with no owned jobs/servers; do not force-kill
children or touch real desktop autostart. Record untested portal/Win/mac and
tray/toast visual areas as such. Only tester launches the GUI.

## Open checkpoint items

Real standalone bundles on supported distro/Windows runners and their payload
inspections remain **unexecuted**, as do PowerShell/native Windows/macOS checks.
No new design decision blocks stage7; unsupported RPM was resolved by the
separate spec, not omitted. Stage6 visual tray/toast and Win/mac limitations
carry forward to their manual/final checkpoint. Stage8 all-screen acceptance
has not started. No tracker edit by builder; final status is orchestrator-owned.

## Independent final acceptance

- Final full locked gate: **199 lib +9 GUI integration +7 packaging tests**,
  fmt/clippy all-targets `-D warnings`, MCP build — PASS, independently repeated
  after the CI fix. Actionlint, shellcheck, pinned schema and SHA audits also
  independently passed. Log: `.opencode/tmp/stage7-final-check.log`;
  earlier separate lint log: `stage7-independent-lints.log`.
- Rename-aware review found one MAJOR cache/staging conflict. Independent
  recheck executed the real action distribution and verified target exclusion
  and incompatibility of old exact/fallback cache keys; create-new output
  guards remain. No new confirmed defect: `review7-fixes-recheck.md` and
  `review7-fixes-recheck.log`. Original report: `review7-report.md`.
- Initial full Nix build PASS (`stage7-nix-build.log`), followed by a **fresh
  reviewed snapshot build PASS** (`stage7-final-nix-build.log`). Both result
  links resolve to the same store output; the CI-only fix changed no allowlisted
  build input. Snapshot paths: `stage7-{,final-}nix-snapshot-path` files under
  `.opencode/tmp/`. Only excluded documentation/tracker status updates followed.
- Tested package: `/nix/store/r8pr7m7p8v0rl70jf083wdxkgyx5vvhi-mc-server-manager-1.1.7`;
  binary SHA256 `68f3e44504f6c12128e1d4a737ff6855de64da495b3f58482f7a7cd4832e2c5d`.
  Result link: `.opencode/tmp/stage7-final-nix-result`.

### Native GUI scope and observations

Debug MCP in the native Wayland window confirmed empty Servers, Settings loaded
without error, RU Save/Back/restart persistence and unchanged app ID
`dev.mcsm.manager`. Actual MCP window scale was **1.0** with explicit
`SLINT_SCALE_FACTOR=1` despite stored ui_scale125, and **1.25** when the external
override was absent. The stored setting stayed125. These are real measured
debug observations, not only Settings getters or startup unit tests.

The actual Nix **release** binary then ran **outside nix develop**, with dev
`LD_LIBRARY_PATH`, `XKB_CONFIG_ROOT` and `APPDIR` absent. Native EN/RU empty-state
windows opened with the same app ID. Loaded Wayland, xkbcommon, EGL and fontconfig
paths and RUNPATH were recorded; compiled XKB data and `rules/evdev` exist.
Full LICENSE/README compare byte-for-byte with source, six PNG digests match,
and desktop `StartupWMClass`/icon are correct. No wrapper/Node/Java was needed.
Release has no Slint MCP; **its render scale was not independently measured**.
The RU release run received an explicit scale1 override over a stored125, but
that fact alone is not presented as a measured release scaleFactor.

Own OS close with fixture tray disabled ended each process/window; no server
or job was created. The debug tester's first preparation attempt lacked Python
and launched an empty isolated fixture before preferences were written, so its
own default-tray process was terminated. Preferences were then prepared before
all accepted runs; this procedural retry is not an app defect or user-data edit.

Evidence under `.opencode/tmp/`: `stage7-gui-debug-results.json`,
`stage7-gui-packaged-results.json`, `stage7-packaged-audit.log`;
native screenshots `stage7-native-{servers,settings}.png` and
`stage7-native-packaged{,-en}.png`. Final packaged fixtures/PIDs were cleaned.
An explicit external XKB override was not separately exercised through GUI;
the pure precedence tests and packaged no-override closure test are separate.
No standalone AppImage/deb/real-binary RPM/NSIS/MSI or user portal/tray/toast
visual success is inferred from this Nix GUI smoke.

## Focused review fix — Rust cache versus packaging staging

The independent `.opencode/tmp/review7-report.md` found one MAJOR: rust-cache's
default whole-target cache cleanup removes files but retains non-profile empty
directories. Restoring those directories conflicts with the packaging helpers'
intentional create-new guards. The Linux inspector reproduced the failure.

The **CI-only fix** sets `cache-targets: 'false'` in both Linux and Windows
packaging jobs, retaining Cargo home caches (registry/git and default bin cache),
not any workspace target path. `prefix-key: v1-packaging-cargo-only` explicitly
starts a separate restore-key namespace; old whole-target archives cannot be
fallback hits. Upstream GitHub cache also hashes the cache path list into its
archive version. The checks job can still cache target: it never packages, has
its own default job-based key and is not shared with packaging jobs. No helper
was weakened: existing empty/stale staging/output remains an error, no mkdir-p
or recursive cleanup of potentially unowned data was added. Tradeoff: packaging
jobs recompile dependencies rather than risk cached staging on reruns; initial
Cargo-home cache population under the new prefix is cold too.

Additionally `nix.needs: checks` puts any trusted Cachix side effect after the
exact-version/tag gate. No UI/data/build-payload contract changed; §18 and all
Rust/Slint/packaging/scripts/README inputs remain untouched by this fix.

Local proof: `.opencode/tmp/stage7-review-fix-proof/` contains actual upstream
`action.yml`, source and npm `@actions/cache`6.3.0 function evidence, hashes and
execution log. PyYAML parses the real workflow/action defaults. The **original
CacheConfig.new implementation** runs with external metadata/toolchain IO seams
only; path/key code is unchanged. Both job inputs omit the entire target, retain
Cargo caches and differ from the old restore namespace. The exact npm toolkit
`getCacheVersion` function confirms different old/new versions with Linux and
Windows **platform seams**, not a native Windows run. Upstream restore/save
pass that actual cachePaths list to the provider; the path-derived version is
sent in the restore request. This is not a live Actions cache roundtrip.

Restore-shaped empty/nonempty directories plus unrelated sentinels are also
tested against the **unchanged production Linux inspector and Rust collector**
(both platform artifact sets); fresh collector controls succeed. Existing output
guards refuse empty/stale paths and preserve input/stale/unrelated sentinels.
The seven repository packaging tests remain unchanged. Full locked gate log:
`.opencode/tmp/stage7-review-fixes.log`: fmt/clippy/MCP build and **199 lib + 9
GUI + 7 packaging tests PASS**, zero failed/ignored. Focused evidence/lint logs:
`stage7-review-fix-proof/{verification,lints-and-guards}.log` (under
`.opencode/tmp/`): eight production-helper fixture checks, actual upstream path/
version-function proof, actionlint/shellcheck/schema/audit all PASS. Source hash
comparison covers **170 allowlisted files** plus unchanged flake; rename audit
remains **148/142/6** and agent/baseline byte hashes match. Independent review
subsequently accepted the cache-policy fix (final acceptance above); remote
cache/Actions and native Windows were not run.

At fix time the orchestrator's initial Nix build was not polled or killed.
Filtered input SHA256 comparison to the snapshot named in
`.opencode/tmp/stage7-nix-snapshot-path` covers app/packaging/scripts/Cargo files/
LICENSE/README plus unchanged flake; no filtered build input changes. Only
`.github/workflows/build.yml` and this document changed (both outside the flake
source allowlist). The initial build completed, and a subsequent fresh reviewed
snapshot was also built successfully with identical store output. Separate
debug and packaged GUI acceptance is recorded above, not inferred from this
fix unit. No GUI/Java/MC/publish/cache push was run by the fix unit itself.
