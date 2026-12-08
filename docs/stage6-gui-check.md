# Stage 6 — Tray / notification checkpoint

**Historical renderer evidence:** the `winit`/GL “default” and software
“fallback” wording below describes the stage-6 runs, not today's startup policy.
Linux now defaults to `winit-software` only when `SLINT_BACKEND` is absent;
explicit overrides (including `winit-femtovg`) are preserved. See
[current policy and validation limits](ui-contract.md#production-renderer-startup-default-linux).
These historical runs do not verify a rebuilt binary with the new default.

Final independent gate **PASS: 197 lib + 9 integration** (baseline 181 + 8 retained),
fmt / clippy all-targets `-D warnings` / workspace tests / MCP build / diff check.
Main log: `.opencode/tmp/stage6-final-check.log`; initial gate was192 +9.
Independent scoped review/recheck and **native niri/Noctalia functional routes
PASS**, with the visual limitations explicitly recorded below. Final Nix source
snapshot build also **PASS** (`.opencode/tmp/stage6-nix-build.log`); successful
background completion received. Stage 6 is complete with those coverage limits,
without a commit. Only documentation/tracker updates followed the source snapshot.
Only gui-tester launches the application. Stage 7 is not started. No commit,
index changes, real Minecraft/Java/downloads or user Settings changes.
Read-only prior snapshot: `.opencode/tmp/stage6-baseline/{source.tar,tracked.diff}`.
Initial source manifest: `.opencode/tmp/stage6-files.txt` (27 changed + 11 added).
Focused review-fix manifest: `.opencode/tmp/stage6-review-files.txt`.
Audit `.opencode/tmp/stage6-audit/report.txt`: §§1–16 byte-for-byte unchanged,
10 exact new getter/probe pairs, prior user agent model/variant diff unchanged,
baseline archive/diff SHA256 unchanged, no missing baseline files. No new
persistent Settings fields. Only documentation changed after the passing gate.

## Coverage matrix

| Surface | Coverage / status |
|---|---|
| pure lifecycle/policy | generation/readiness/close/quit, 32 policy flag combinations, RU/EN, escaping/truncation; bounded 1000-event overload |
| production Slint/controller | existing unified headless chain; real CloseRequested, hide/live loop, show/draft preservation, committed/draft distinction, failed startup, loss restoration, stale Ready/Show/Quit, one quit and waiting for owned blocking work |
| processes / ZIP | harmless shell executable through actual Start/Stop/StopAll/monitor/kill; changed committed settings after Start, master off, unexpected exit vs Stop, watchdog quit/instance-ABA barriers, real archive success/failure |
| workers | real production provisioning fake installer barrier + real blocking work; quit cancellation retains staging/admission until completion; native Launch version download cancelled against a gated loopback HTTP stream; no publication after precommit cancel |
| Linux ksni / notifications | actual native adapters on **private dbus-run-session**, fake watcher/host/notification daemon; delayed watcher, no host, registered ready, Activate/SecondaryActivate, discovered DBusMenu Open/Quit, lost/reappearing watcher/host, bounded RPC failure, shutdown unregister |
| presentation | separate desktop_ui integration, real bundled RU/EN labels/geometry and 10 probes, 940×620 and 1280×820 |
| real Wayland/niri/Noctalia | **functional PASS**: native default winit after runtime-library fix, hide/show/draft preservation, SNI Activate/SecondaryActivate/menu Open/Quit, live preferences and no-tray close; not a physical mouse-click or visual tray-icon claim |
| real notification daemon | constant Test Notify request observed on real bus; native client reported success (pending0/error=false). No separately captured daemon method-return or visible toast proof |
| tray-icon / toast appearance | **not visually confirmed**; no privacy-safe identified tray-bar/toast crop obtained; own-window native screenshots are separate evidence |
| Win/macOS | target-only tray-icon native source implemented; **runtime and cross-compile unverified on Linux**; non-Linux notify-rust RPC duration unverified |
| packaged Nix closure | **PASS**, final source snapshot; devShell XKB_CONFIG_ROOT and full runtime-library prefix are stage-6 scoped |

## Completed native functional checkpoint

Three isolated fixture runs used fresh HOME/XDG/server roots, absent runtime
JARs and disabled autostart/watchdog/backups. No Minecraft/Java launch or download,
real user Settings edit or Noctalia restart was performed. The testers stopped
only their own app PIDs; watcher entries returned to the original foreign items,
and protected fixture metadata/properties hashes stayed unchanged.

- Production tray readiness reached `enabled=true`, `ready=true`, `status=ready`.
  Closing the own niri window hid it while the process/event loop stayed alive.
  Actual own SNI Activate, SecondaryActivate and discovered DBusMenu Open restored
  the same component; niri assigned a new native window ID on each show.
- Dirty Config MOTD survives OS close/SNI restore with `dirty=true`, no discard
  dialog and no disk writes. Later Back invokes the normal guard: Cancel keeps
  the draft; Discard returns to Servers. This is distinct from hide-to-tray.
- Draft tray-off / RU preview did not change registration or English native menu.
  Discard restored preview. Actual RU Save re-registered the own item with Russian
  menu labels. Saved tray off unregistered it, kept the window visible and made
  the next OS close exit; saved on registered a new ready item live.
- Actual menu Quit exits from both visible and hidden windows, unregistering
  only the own item. A separate **private-bus native GUI** without a watcher
  remained visible with ready=false/unavailable and exited on its own OS close.
  No real-panel failure was induced; private-bus host loss/recovery is automated.
- Two explicit Test clicks occurred across the initial/additional pre-fix runs;
  no further Test was sent in the post-fix run. The filtered monitor recorded the
  second constant sample request to the real notification daemon; the worker
  settled with pending0/error=false. This is an observed request plus native
  client success, **not** an independently captured method-return or a visible
  notification. No user notification history or foreign payload was retained.
  Saved master-off disabled Test; unsaved master-on did not bypass committed off.
- Post-fix native default `SLINT_BACKEND=winit` succeeded with the full devShell
  library prefix (libEGL loaded). Ready/hide/Config draft restore/menu Quit and
  unchanged files passed again on the current source; no software fallback was
  needed for that final run. Earlier runs used real Wayland `winit-software`,
  not headless. Windows/macOS remain untested on their own OSes.

Evidence under `.opencode/tmp/`: `stage6-results.json` (initial partial run),
`stage6-results-rest.json` (remaining pre-fix scenarios),
`stage6-fixed-results.json` (final native default-renderer recheck).
Native own-window screenshots: `stage6-native-window.png`,
`stage6-native-settings-ru.png`, `stage6-native-fixed-window.png`.
Filtered constant-request evidence: `stage6-rest.apTUgV/notify-filtered.log`.
No `stage6-native-tray.png` or toast crop is claimed. Protocol actions use the
real SNI/menu routes, not literal physical panel clicks. Visual confirmation of
the panel icon and toast is left as an explicit manual/final-checkpoint item.

## Scoped review fix cycle

Read-only review evidence is `.opencode/tmp/review6-report.md` and
`review6-probes/verified-findings.log` (0 BLOCKER, 2 MAJOR, 1 MINOR). The focused
fixes retain the ten globals/probes and all previous UI/data contracts:

- **MAJOR / watcher identity:** accept well-known/path and canonical unique
  owner/path spellings only after daemon-verified connection ownership/PID,
  advertised host membership and exact generation-token/Active verification.
  Resolve only own-PID KDE names, not arbitrary foreign item payloads. Cache a
  verified service and rotate at most16 candidates with a 2s RPC scan budget /
  500ms per call; 1000 foreign registered entries cannot starve the own item.
- **MAJOR / queued watchdog ABA:** pass the crashed session/root/epoch into
  internal Start admission; revalidate under configuration and after Java
  discovery, including the fresh watchdog metadata flag. A manual replacement
  Start/Stop between the fast check and admission cannot produce a third child.
- **MINOR / lost retirement notification:** detach lifecycle payload and reason
  under running-instance retirement in all Stop/Kill/monitor paths. Submit
  outside locks using fresh committed policy, even when a stopped observer
  blocks and a replacement reuses the id. A changed current root suppresses a
  late old-root payload instead of attributing it to a replacement.

Targeted proof log `.opencode/tmp/stage6-review-proofs.log` passes **4 process
regressions + 2 actual ksni private-bus scenarios**. Barriers are real EventSink
observers and configuration admission, not substituted production handlers.
Queued watchdog proof records `launches=2, running_after_explicit_stop=false`;
Stop/Kill capture two Starts + two Stops, unexpected monitor exit captures two
Starts + Crash + Stop, with changed committed language and an old-root rejection
variant. Canonical private-bus tests exercise Activate/SecondaryActivate, actual
discovered DBusMenu actions, host/watcher loss/re-register, stale owners and a
live different token in the same PID. Full gate is recorded separately in
`.opencode/tmp/stage6-review-fixes.log`. Independent recheck resolved all three
findings, repeated the original repros plus7 targeted tests and found no new
confirmed defect: `.opencode/tmp/review6-fixes-recheck.md` and
`review6-fixes-recheck.log`. Final verdict: no unresolved BLOCKER/MAJOR.
Nix result remains separate from these tests.

Runtime-library presence (not a GUI/GL success claim) is checked in
`.opencode/tmp/stage6-review-native-env.log`: all tested Wayland, XKB, GL, font
and D-Bus shared libraries are discoverable in the fixed devShell. Only
gui-tester rechecks native default GL or the native software fallback below.
`.opencode/tmp/stage6-review-env-preservation.log` additionally verifies an
existing LD_LIBRARY_PATH suffix survives the new prefix. Standalone acceptance
proof `.opencode/tmp/stage6-review-tray-verified.log` imports the current
unchanged production modules with cached ksni0.2.2 and reports **Ready(true)=true
for both well-known/path and unique/path**, on separate private buses. It is an
acceptance variant of the review fixture; original review artifacts are intact.

No tray property is set by a test to fake production readiness; injected tray
acknowledgments pass through the real controller callback/event queue. Public
presentation-only tests do set the presentation model and are labeled as such.
All Cargo notification tests use captured delivery or the private daemon,
never the real Noctalia daemon.

The harmless executable fixture's Start helper retries only transient Linux
`ETXTBSY` for up to 2s (parallel fork/exec can briefly retain a fixture writer
descriptor). Every attempt uses the real production Start; other errors are not
retried, and a failed attempt emits no lifecycle notification. This does not
add retries to user process launch or substitute a fake process handler.

## Safe fixture and native launch (gui-tester only)

Keep fixtures, logs and screenshots under `.opencode/tmp/stage6-gui/`. The
fixture HOME/XDG_CONFIG_HOME/XDG_DATA_HOME must be isolated. Preserve the real
`XDG_RUNTIME_DIR`, `DBUS_SESSION_BUS_ADDRESS`, `WAYLAND_DISPLAY` for native
Wayland and the real user tray; **do not stop/restart Noctalia/system panels**.
The session already has `org.kde.StatusNotifierWatcher` and
`org.freedesktop.Notifications`; check read-only if needed.

Create `servers/alpha/server.json` (name `Tray fixture Alpha`, core `vanilla`,
mc_version `1.20.4`, java 21, RAM 128/256, jar `never-run.jar`) and optionally
stopped Beta/Velocity fixtures for draft preservation. Do **not** create/run a
real JAR. In every meta: `auto_start_on_boot=false`,
`auto_restart_on_crash=false`, `auto_backup_days=0`, `auto_backup_keep=0`,
`schedule=[]`. Ensure no world due for auto-backup. Settings keep the existing
JSON shape with absolute fixture servers_dir, `tray_enabled=true`,
`notify_desktop=true`, all four per-event flags false, ui_scale 100, lang en/ru.
Never copy user's CF key, Velocity secret or real server metadata.

Complete safe minimal fixture (prepare only inside the repository artifacts):

```sh
FIX="$PWD/.opencode/tmp/stage6-gui"
mkdir -p "$FIX/home" "$FIX/data" "$FIX/cache" "$FIX/servers/alpha" \
  "$FIX/config/mc-server-manager"
cat > "$FIX/servers/alpha/server.json" <<'JSON'
{"id":"alpha","name":"Tray fixture Alpha","core":"vanilla","mc_version":"1.20.4","java":21,"java_path":null,"jar":"never-run.jar","min_ram":128,"max_ram":256,"created_at":"2026-11-03T00:00:00Z","is_proxy":false,"loader_version":null,"build":null,"source_url":null,"warnings":[],"auto_start_on_boot":false,"auto_restart_on_crash":false,"auto_backup_days":0,"auto_backup_keep":0,"schedule":[]}
JSON
cat > "$FIX/config/mc-server-manager/settings.json" <<JSON
{"servers_dir":"$FIX/servers","tray_enabled":true,"lang":"en","ui_scale":100,"notify_desktop":true,"notify_on_start":false,"notify_on_stop":false,"notify_on_crash":false,"notify_on_backup":false}
JSON
# never-run.jar must remain absent. Do not click Start/Re-scan/Load versions.
```

The Settings path is `dirs::config_dir()/mc-server-manager/settings.json`;
use the existing settings service's path when preparing the isolated file.
Use an absolute binary path built beforehand so overriding HOME doesn't make
Cargo/Rustup look for another toolchain. Example inside the prepared devShell:

```sh
# Build occurs separately, without the fixture HOME.
nix develop -c -- cargo build --features slint/mcp
# Actual launch belongs exclusively to gui-tester. $FIX is absolute.
nix develop -c -- env HOME="$FIX/home" XDG_CONFIG_HOME="$FIX/config" \
  XDG_DATA_HOME="$FIX/data" XDG_CACHE_HOME="$FIX/cache" \
  SLINT_BACKEND=winit SLINT_EMIT_DEBUG_INFO=1 \
  SLINT_MCP_PORT=9223 "$PWD/target/debug/mc-server-manager"
```

`nix develop` exports keyboard data `XKB_CONFIG_ROOT` from xkeyboard_config;
it also prefixes `LD_LIBRARY_PATH` with **the entire existing slintDeps library
set** while preserving an existing value. Keyboard data alone cannot supply
the dlopened libxkbcommon.so; the debug binary also needs Wayland/GL/font and
other Slint runtime libraries. The production package's existing RPATH is
unchanged. This is not a NixOS system config edit. Do not set SLINT_BACKEND=headless for
the native checkpoint. Use MCP initialize/list-tools first; actual supported
tools/argument names come from that server, not guessed coordinates.

Scoped native discovery (gui-tester, not builder):
`.opencode/tmp/stage6-gui.3Jjm11/app.log` failed at XKB with missing runtime
libxkbcommon; `app-retry.log` with just that library progressed to an OpenGL
display creation failure. `app-software.log` reached the MCP server on native
Wayland with `SLINT_BACKEND=winit-software`. The full-library devShell fix above
was subsequently validated by gui-tester with default `winit`: native Wayland
window, loaded libEGL, MCP lifecycle actions and clean Quit all PASS (final native
results/screenshot above). If GL display / driver setup fails on another host,
change only `SLINT_BACKEND=winit-software` in the
same isolated launch command. That is a real Wayland software-rendered window,
**not** headless, and does not establish default OpenGL success. No driver or
system panel/configuration changes are part of this fix.

## Own SNI identity and exact protocol routes

Record the watcher items **before launch**, then again after readiness:

```sh
busctl --user get-property org.kde.StatusNotifierWatcher \
  /StatusNotifierWatcher org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems
busctl --user get-property org.kde.StatusNotifierWatcher \
  /StatusNotifierWatcher org.kde.StatusNotifierWatcher IsStatusNotifierHostRegistered
```

Identify only this process's new `org.kde.StatusNotifierItem-OWNPID-N` entry;
normalize an optional `/StatusNotifierItem` suffix. A watcher may instead list
`:1.N/StatusNotifierItem`: resolve the own-PID KDE alias using bus metadata and
verify its actual connection PID before reading its item properties:

```sh
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
  org.freedesktop.DBus GetNameOwner s "$OWN_WELL_KNOWN_SERVICE"
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus \
  org.freedesktop.DBus GetConnectionUnixProcessID s "$OWN_UNIQUE_OWNER"
```

The returned PID must equal this fixture's OWN_PID. Match that unique owner's
path against the watcher list; use either verified own spelling as OWN_SERVICE.
Do not identify an own item merely by an arbitrary matching Id on another
process. Inspect only that verified own object:

```sh
busctl --user introspect "$OWN_SERVICE" /StatusNotifierItem
busctl --user get-property "$OWN_SERVICE" /StatusNotifierItem org.kde.StatusNotifierItem Id
busctl --user get-property "$OWN_SERVICE" /StatusNotifierItem org.kde.StatusNotifierItem Menu
busctl --user call "$OWN_SERVICE" /StatusNotifierItem org.kde.StatusNotifierItem Activate ii 0 0
busctl --user call "$OWN_SERVICE" /StatusNotifierItem org.kde.StatusNotifierItem SecondaryActivate ii 0 0
```

The `0,0` arguments are required SNI method arguments, **not coordinate input**;
the adapter deliberately ignores them. Open/Quit menu actions must use the
returned Menu path and **IDs discovered from the current GetLayout response**,
not hard-coded/global panel IDs:

```sh
busctl --user introspect "$OWN_SERVICE" "$OWN_MENU_PATH"
busctl --user call "$OWN_SERVICE" "$OWN_MENU_PATH" com.canonical.dbusmenu GetLayout iias 0 -1 0
# Find the actual label Open BrassMC / Открыть BrassMC, or Quit / Выход.
busctl --user call "$OWN_SERVICE" "$OWN_MENU_PATH" com.canonical.dbusmenu Event isvu "$ACTUAL_ID" clicked i 0 0
```

Use fresh IDs after Save re-registers the tray (language/enable changes).
This verifies the **same SNI Activate/DBusMenu routes** as host interaction,
not a fabricated Slint button or proof of a literal physical panel click.

## Native functional checklist

1. Own visible window and process identified using `niri msg --json windows`;
   record OWNID matching this launch's PID/title. MCP probes
   `AppWindow::probe-desktop-tray-{enabled,ready,status}` become true/true/ready.
   Check root/probe defaults/error/pending and RU/EN menu language after Save.
2. Open Console/Files editor/Config/Velocity safe fixture drafts as appropriate.
   Close **only own window**, using the MCP WindowEvent CloseRequested tool
   if advertised, otherwise `niri msg action close-window --id "$OWNID"`.
   Do not call a global close-window on whichever app happens to be focused.
   Expect app PID alive, own niri window removed/hidden, no server launch,
   event loop still alive. A hidden window may not be enumerated by MCP;
   restore via own SNI before inspecting probes again.
3. Activate, SecondaryActivate and actual menu Open each restore one window,
   unminimize best effort, window-visible=true and drafts unchanged. No new
   window/component/draft reset. Observe ui_visible switching through the probe.
4. Settings draft tray off / language preview alone must not change native
   tray/service/menu. Discard restores preview. Save off applies live: own SNI
   registration disappears and window stays visible; next own OS close performs
   graceful quit. Save on registers live; ready must be confirmed before hide.
5. For loss while hidden, **private bus only**: the automated Cargo test already
   covers real ksni watcher/host loss/recovery. Any additional GUI failure test
   runs under its own `dbus-run-session`, without the real watcher; absent tray
   never hides and close exits. Never remove the real Watcher's name, kill
   Noctalia, or alter a foreign tray item to simulate failure.
6. Tray Quit while visible and hidden exits regardless of saved tray preference.
   Double Quit is harmless; own service unregisters, process exits, no fixture
   Java process/files mutate. For an active test operation observe stopping /
   waiting-for-jobs and localized shutdown overlay; don't use real MC installers.

## One authorized real notification

With the isolated committed `notify_desktop=true` and per-event flags false,
open Settings → Notifications; click
`SettingsScreen::test-notification` once through MCP. It sends an explicit
`Test notification` / `Проверка уведомлений` with body `BrassMC`
through the production notifier. Use own notification daemon evidence or a
privacy-safe cropped toast screenshot. If the daemon is in DND and cannot show
it, record that distinction rather than asserting visible success from a call.
Save master off: button disabled, direct callback must also be silent; unsaved
master on does not bypass committed off. Save master on to re-enable.

Capture **one own-window native screenshot** using niri screenshot-window with
OWNID (or a tightly cropped grim result), and only a tray-bar crop if needed
to establish icon visibility. Do not retain screenshots of unrelated apps or
user notifications. Headless MCP screenshots are not native Wayland evidence.

## Limits and cleanup

Graceful StopAll shares a 30s deadline; stdin writes ≤2s each, forced reaping
wait ≤10s per unreaped child per pass. A still-tracked unreapable process
keeps shutdown waiting rather than being abandoned. Owned installers keep
their 900s installer budget and kill+reap before cleanup; accepted atomic disk
transactions may take longer on a slow/broken filesystem. No global deadline
unsafely drops a writer/installer. The UI overlay explains pending cleanup.
Notification worker is bounded (32 queued + one active; Linux RPC deadline2s),
best effort and independent of application shutdown success. Non-Linux native
behavior needs its own OS checkpoint; do not claim it from Linux cfg builds.

Stop only this fixture process via its real Quit route, verify OWNID/service
gone, then remove only owned fixture files. Retain evidence under `.opencode/tmp`.
Do not kill panels/foreign processes or touch user settings, HOME or servers.
