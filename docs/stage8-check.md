# Stage 8 — final migration acceptance

Date: **2026-11-04 — Stage8 ✅ complete in the agreed combined offline scope.**
Production/headless regressions, native Wayland semantic workflows across all
main screens, independent final gates and review/recheck, a **fresh final Nix
build**, and the actual packaged release's native smoke **outside devShell** all
passed. The fixture-verifier review finding is fixed and independently closed;
unresolved BLOCKER0/MAJOR0. Exact final evidence is recorded under **Final closure**
below, not inferred from the stage7 package. This is not a release or certification
of untested platforms/external services. No commit/index/tag/upload is authorized here.
The external migration tracker is maintained separately by the orchestrator.

## Scope and evidence rules

All migration-map §§0–11 were reconciled against the current `app/` source,
`ui-contract` §§1–18, README and stage3–7 ledgers. Historical `src-tauri/...`
references map to `app/...`; removed frontend references describe history only.
There is **no supported route to a placeholder**: AppWindow handles exactly
`servers|server|settings|wizard|import`; its unknown-route fallback is defensive.
All nine server tab IDs dispatch real controllers, with core capability guards.
Console includes the former Overview summary; there is no missing separate
Overview/VelocityPage/ConsoleTab/Sparkline/StatCard migration.

Evidence levels below:

- **P**: real production controller/services on the existing single testing-backend
  loop: `app/src/server_view/tests.rs::production_bridge_headless_server_console_logs`.
  It sequentially invokes settings/launch/files/worlds/mods/details/provision and
  **`server_view/acceptance.rs::checks`**, then desktop tests and graceful shutdown.
- **U**: UI-independent production services and actual temporary FS/ZIP/process
  operations. Fake child processes are harmless local shell programs, never MC.
- **I**: `app/tests/*_ui.rs` presentation/geometry/probe tests. These set model
  values and cannot prove production wiring or native rendering by themselves.
- External catalog/chooser/avatar/core-installer/OS-delivery seams in P/U are
  injected **at existing dependency boundaries**, never environment backdoors.
  Real loopback HTTP/hash/CRC/publication coverage is not a live CDN/API claim.
- Prior MCP was mostly **headless** through stage5e; stage6 native SNI functional
  and stage7 packaged release/native EN/RU evidence are separately recorded.
  Stage8 native evidence is chronological: initial partial run, functional
  continuation, then clarification of all10 Wizard cores/all8 palettes/log
  visuals. The latest clarification supersedes only those limited fields,
  **not** the explicit window-size/external/native-platform coverage caps.

## Every-screen matrix

All paths below are relative to `app/` unless prefixed `docs/`.

| Screen / behavior | Actual production chain | Automated evidence (not merely names) | Stage8 native observations and limits |
|---|---|---|---|
| Servers / empty cards / lifecycle / summary | `ui/servers-screen.slint`, `bridge.rs`, `server_view.rs`, `services/server/{manager,process}.rs` | P actual card/start/send/stop/restart-cancel; U metrics/icons/proxies; I empty/confirm/probes. Final P routes four real cores. | Native four stopped cards/core-dependent real routes PASS; fresh stage8 packaged release also shows four stopped cards outside devShell. Empty EN/RU is stage7 evidence; no native MC Start |
| Console + Overview summary | `server-screen.slint`, `console.slint`, `server_view.rs`, `services/console.rs`, process readers | P real keyboard/history/suggestions/search/clipboard/follow; A→B→A/Clear/sequence barriers and scoped two-pipe final EOF. Java is in Launch. | Query/Follow/Clear PASS; no Send or running game |
| Logs | `logs-tab.slint`, `services/logs.rs`, `ServerBridge::refresh_logs` | P actual disk ANSI/Unicode/long line,600/650 truncation/copy/error/stale reads; U fallback/caps. | Loading completed; own-window visual Stage8 Привет/stopped line/no literal ANSI PASS. Emoji fallback glyph; **not byte-exact MCP text**. `.log.gz` decompression unsupported |
| Settings / EN-RU / 7 themes + custom / scale | `settings-screen.slint`, `settings_view.rs`, `settings.rs`, `theme.rs`, translations + `startup.rs` | P save/rollback/discovery/autostart/root races; U defaults/extensions/atomic write; I both sizes. Scale env priority/restart-only tested. | All8 theme IDs verified after actual selection, Back→dark; RU preview→Back EN and RU Save/extension PASS. No native scale restart |
| Launch / Java / schedule / version change | `launch-tab.slint`, `launch_view.rs`, `services/server/{runtime,jvm,java}.rs`, `catalog.rs` | P draft/validation/save, injected catalog/chooser/installer races; U staging/argfile/admission/rollback. Final P tab-retain vs server-discard. | RAM1536 draft retained across tabs PASS, **no Save/apply/catalog/download** |
| Files / text Editor / image | `files-tab.slint`, `editor-dialog.slint`, `files_view.rs`, `services/server/files*.rs` | P list/select/copy/move/ZIP/save/conflict/navigation + injected picker/drop; U confinement/CRC/ZIP64/SVG; I both sizes. Final P Config→Files→Config. | Listing/image preview, native multiline UTF8 edit, Close/Cancel/Save/clean-close + exact disk bytes PASS. Portal/DnD not inferred |
| Worlds / backups / datapacks / world configuration | `worlds-tab.slint`, `worlds_view.rs`, `services/server/worlds/{archive,datapacks}.rs`, `world_config.rs` | P modal/scope/catalog/cancel; U actual restore/delete rollback/legacy layouts/NBT/gamerules; I text bounds; final P actual stopped backup. | NBT/world details, real backup, datapack off/back PASS; both ZIPs independently CRC/exact4 source members. No running-only difficulty/rule Apply |
| Mods | `mods-tab.slint`, `mods_view.rs`, `services/server/mods*.rs`, `api/modrinth.rs` | P installed/refresh/mutation races and injected catalog/media/chooser + actual loopback install/update; U CRC/hash/no-clobber/cache; I EN/RU. | Fabric installed route/count2 PASS; no live search/gallery/install/update |
| Plugins | Same controller, `mods::capability(core)` folder=`plugins`, loader=`paper` | Same P/U; Paper/Purpur/Spigot/Bukkit/Folia supported. Velocity mapping retained, tab deliberately absent. | Paper count3, toggle off/back, delete Cancel PASS; exact protected artifact bytes |
| Players | `players-tab.slint`, `players_view.rs`, `services/server/players.rs`, process identity | P disk/exact fake-child stdin/scoped cache-avatar isolation; U bounded JSON/parser; I tab geometry. | Stopped online0/cache0, local lists2/2/2/IP1 PASS; no profile API/running command |
| Config / Properties / MOTD / icon | `config-tab.slint`, `details_view.rs`, `services/server/config.rs`, `utils/props.rs` | P quick/raw/immutable guards/Unicode Save/conflict/picker scope; U Java grammar/comments/icon IHDR; final P cross-editor bytes. | Native MOTD edit/guard Cancel/Save ASCII UTF16-surrogate bytes, unknown comment/key PASS; existing icon visible. Native chooser untested |
| Velocity native + legacy | `velocity-tab.slint`, `details_view.rs`, `services/server/velocity.rs` | P native+legacy edits/scope/save/conflict; U sparse defaults/two-file rollback/confinement. Final P Unicode Save without secret rotation. | Native MOTD/guard Cancel/Save, advanced42/native keys/secret hash unchanged and Add candidates3 PASS. Legacy/native toggle policy remains automated/stage5d; native enabled toggle intentionally unavailable |
| Wizard, all10 cores | `wizard-screen.slint`, `provision_view.rs`, `services/provision.rs`, catalog/manager | P all forms/cancel/Java/custom-version races; U all10 real staging/publication with **injected** core I/O; I all10 EN/RU. | All10 actual options selected, Java25 retained, EULAfalse negative preflight/proxy shortcut PASS. Folia **not** a creation core. No successful native Create |
| Import MRPACK + CF ZIP | `import-screen.slint`, `provision_view.rs`, `services/importer/{pack,loader,mrpack,cfzip}.rs` | P genuine inspector/latest-pending reader; U hashes/CRC/precedence/legacy/CF required-before-I/O/cancel/count budgets; I consent/form. | Ordinary MR/CF summary and bad-hash/traversal/invalid inline errors PASS. **No Install**, valid import success requires core I/O |
| Artifact Export | `export-panel.slint`, `provision_view.rs`, `services/server/export.rs` | P real archive/index/byte+hash roundtrip/cancel; U collector bounds; final P disabled JAR + no world/config members. | Actual Paper3 GUI export PASS, independent CRC/SHA1/SHA512/source-byte check + review. Corrected verifier also enforces unique indexed paths/exact source inventory |
| Lifecycle/autostart/notify/tray | `lib.rs`, `desktop.rs`, `tray_{backend,ksni,native}.rs`, `services/{autostart,lifecycle,notify,desktop}.rs`, `app_core.rs` | P close/hide/show/draft/quit/Settings; U real shell children, scheduler/backup/watchdog/quit; private DBus real adapters + fake host/daemon; I EN/RU. | Stage8 debug and fresh packaged release own OS close clean, all fixture PIDs/windows gone. Stage6 native SNI functional carried forward; tray/toast **visual unconfirmed**, no foreign-panel capture required |

## All 79 original IPC equivalents

Numbers are the stable migration-map inventory, **not a claim old IPC still exists**.
The grouped rows below cover each #1–79 once, including the two authorized drops.
`services/` paths are under `app/src/`; controller paths under `app/src/`.

| Original IDs and commands | Current equivalent / consumer | Evidence and distinction |
|---|---|---|
| 1 get_settings; 2 set_settings | `services/settings.rs`, `settings_view.rs::{connect,save_draft}` | P Settings Save and U atomic/legacy extensions; startup load unchanged |
| 3 detect_java; 45 server_set_java; 49 server_java_resolve | `services/server/java.rs`, `launch_view.rs` + `runtime.rs`, settings/wizard discovery | P injected discovery/resolver; Java5 original unit tests retained; no real MC launch |
| 4 list_servers; 5 get_server; 6 server_status | `manager::{list_servers,load_meta,find_server}`, `process::status`, `bridge.rs` + `server_view.rs` | P actual temporary metadata/cards/polls; status events scoped |
| 7 start_server; 8 stop_server; 9 restart_server; 10 kill_server; 17 delete_server | `bridge.rs` callbacks → `process::{start,stop,kill}` / `manager::delete_server` | P real shell child; U lifecycle/admission/queued delete retention. Restart/kill/delete confirmation retained |
| 11 console_send; 12 console_tail; 13 console_clear | `server_view.rs`, process snapshot/send/clear APIs, `services/console.rs` | P actual keyboard/history/live/Clear FIFO; no terminal emulator promise |
| 14 server_logs; 15 server_ping | `services/logs.rs`, `utils/ping.rs`, bridge status refresh | P actual logs; ping is external socket boundary, no native fixture MC response claimed |
| 16 create_server; 18 fetch_core_versions; 19 fetch_loaders | `provision_view.rs`, `services/{provision,catalog}.rs`, `api/*`, manager installers | P injected catalog; U production staging/all cores. Native offline success is **not** required |
| 20 server_properties_get; 21 server_properties_set | `details_view.rs`, `server/config.rs`, `utils/props.rs` | P real Save and Config↔Files cross-feature bytes; U exact Java grammar |
| 22 get_players; 23 run_command | `players_view.rs`, `server/players.rs`, guarded process stdin; Worlds uses shared send | P disk lists/exact fake-child commands, scoped readers; no Mojang/name resolve necessary |
| 24 server_icon_get; 25 server_icon_set | `bridge.rs` safe decode/cache, `details_view.rs` picker, `server/config.rs` | P injected chooser result → actual atomic PNG write; no native DnD |
| 26 modrinth_search; 27 modrinth_icon | `mods_view.rs`, `mods/media.rs`, `api/modrinth.rs`, bounded decoded cache | P injected remote boundary, production safe decode; no dataURL UI/runtime |
| 28 modrinth_project_versions | **retained** `api::modrinth::project_versions`, consumed by install/datapack compatibility | No standalone UI caller in old frontend (`modsApi.versions` orphan), not a missing Versions screen |
| 29 install_mod; 30 list_mods; 31 set_mod_enabled; 32 install_local_mod; 33 delete_mod | `mods_view.rs`, `server/mods.rs` prepare/install/list/toggle/local/delete | P + U actual disk/no-clobber; native fixture toggle/list only |
| 34 mod_icon; 35 update_mod | `mod_icons.rs`, `mods::media`, `mods.rs`, `api/modrinth::version_file_update` | U ZIP64-safe icon; P real loopback hash-based update, not fuzzy name update |
| 36 curseforge_search; 37 mods_gallery | `mods_view.rs`, `api/curseforge.rs`, `mods/media.rs` | P injected MR/CF/media; CF remains catalog/gallery-only as before, no CF install invented |
| 38 worlds_list; 39 worlds_backup; 40 worlds_list_backups | `worlds_view.rs`, `server/worlds.rs`, `worlds/archive.rs` | P and U actual NBT/world/ZIP; final P backup with unchanged region canary |
| 41 worlds_restore; 42 worlds_delete_backup; 43 worlds_rename_backup; 50 worlds_delete | `worlds_view.rs` confirms → `worlds/archive.rs` | P scope-frozen confirms; U CRC/unsafe/legacy layout/rollback/exact-prefix canaries |
| 44 server_backup_config_set | `worlds_view.rs` save-auto → `worlds::save_auto` | P/U fresh narrow metadata patch preserving runtime/extension; no hidden enable |
| 46 server_update_config; 47 server_launch_command; 48 server_change_version | `launch_view.rs`, `runtime.rs`, `jvm.rs`, manager staged runtime | P save/catalog/dialog/admission; U staged commit/argfile old-runtime safety |
| 51 worlds_datapacks; 52 worlds_install_datapack; 53 worlds_download_datapack; 54 worlds_toggle_datapack; 55 worlds_delete_datapack | `worlds_view.rs`, `worlds/datapacks.rs` | P injected picker/catalog/fetch + actual validated publication; U CRC/path/variant no-clobber |
| 56 worlds_settings; 57 worlds_install_datapack_modrinth; 58 worlds_datapack_search | `world_config.rs`, `worlds/datapacks.rs`, `api/modrinth.rs` | U bounded gzip/raw NBT/modified UTF-8; P compat catalog boundary, running-only command Apply |
| 59 import_pack | `provision_view.rs`, `services/provision.rs`, `importer/pack.rs` | U real preparation/materialization + injected core I/O; no pack-provided scripts executed |
| 60 files_list; 61 files_read; 62 files_read_data_url | `files_view.rs`, `server/files.rs` list/read/decode | Native Image replaces dataURL transport. P real text/image load + U limits |
| 63 files_upload; 64 files_write; 65 files_create; 66 files_delete; 67 files_rename | `files_view.rs`, `server/files.rs` | P injected chooser + real save/create/delete/rename; no Wayland DnD promise |
| 68 files_copy_move; 69 files_zip; 70 files_unzip | same service/controller | P actual scoped clipboard, ZIP/no-overwrite. U metadata budgets and CRC before publish |
| 71 export_server | `provision_view.rs` ExportModel → `server/export.rs` | Artifact-only embedded MRPACK, not full-server/world backup; independent verifier below |
| 72 velocity_get; 73 velocity_save; 74 velocity_generate_secret; 75 velocity_candidates | `details_view.rs`, `server/velocity.rs`, candidate metadata/properties | P/U native+legacy preserves omitted settings; Generate draft-only, explicit Save rotates |
| 76 open_url; 77 open_server_folder | `services/platform.rs` argv-only OS opener, Settings/Files callbacks | Injected/no-op in automated tests; actual external app/portal behavior not certified |
| 78 ui_metrics; 79 ui_log | **DROP authorized**: WebKit DPI diagnostics/JS console transport | Native Rust logging and `startup.rs` scale policy; no dangling IPC consumer |

## Events, background jobs and agreed differences

All eight event families are retained through `services/events.rs::EventSink` /
`ChannelSink` → `bridge.rs` dispatcher on Slint thread:

| Former event | Current delivery/evidence |
|---|---|
| server-status | `Status` → cards/header/console stopped state, desktop service notification policy; P real transitions |
| server:{id}:console | `ConsoleScoped` plus compatible `ConsoleLine/ConsoleRecord` adapters; real sequence/watermark/scope and final two-pipe EOF tests |
| server-players | `PlayersScoped` plus compatible Players adapter; process session/root identity, cache + Players controller; P old/new events |
| server-exit | Exit → toast/crash semantics; lifecycle and watchdog fresh policy/admission tests |
| server-metrics | Metrics → cards/summary; UI visibility throttle retained (1s vs15s), no telemetry upload |
| server-stage | Stage → Launch + scoped provision sink; Forge staging adapter fixes old literal `install` mismatch |
| download:progress | Progress → scope/job-key filtered Launch/Wizard/Import; finite bounded progress, unknown sizes indeterminate |
| imp:progress | ImportProgress → immutable provision job scope; cancellation/stale completions cannot navigate |

`app_core.rs` retains boot autostart after3s, scheduler20s with minute guard,
hourly auto-backup including immediate first tick/retention, shutdown stop-all;
process keeps watchdog3s/fresh settings, two reader tasks, metrics visibility
cadence and bounded console lines. `desktop.rs` retains running event loop while
hidden and graceful shutdown; no force-exit dropping active writers/installers.
`services/autostart.rs` supports Linux `.desktop` and Windows HKCU; **macOS
login-startup is explicitly unsupported**, not a fake successful LaunchAgent.
`rfd` is built with **xdg-portal**, not a promised GTK fallback on this build.

Agreed/documented v1 scope: ANSI stripping/no console colors; native plain-text
editor without CodeMirror syntax; native decorations; startup-only scale; no
Wayland DnD (Upload/Choose/manual import path instead); plain bounded MOTD not
HTML/MiniMessage; one bounded gallery; CF catalog/gallery only; exports only
mods/plugins; orphan frontend classes excluded. Wizard is offline-first with
explicit Load catalogs/unchecked EULA. Launch uses exact custom version fields;
its **snapshot catalog checkbox is absent**, while Wizard/service snapshot API
is retained (ui-contract §11). No speculative redesign was added to erase these
documented differences. No genuine missing supported screen/IPC blocker found.

## New regression meaning and limits

`server_view/acceptance.rs` adds one pure legacy JSON test (missing late fields,
safe defaults, unknown extension preservation via actual Settings/metadata Save)
and extends the **existing** Slint production test, not a second Slint thread.
It reads real temporary four-core metadata; routes all applicable tabs and waits
for controller readiness; rejects non-core routes; exercises distinct navigation
ownership rules; saves real Properties through two screens, backs up a world,
exports exact disabled plugin bytes, saves native Unicode TOML without secret
rotation, blocks stale Config reads behind the real settings mutex, and proves
Settings preview Back rollback. Metadata, world/source artifacts, outside-server
canary and absent JAR/runtime invariants are checked. Existing focused hostile
archive/race/rollback/lifecycle tests are retained, not duplicated wholesale.
No production API/format dependency/backdoor was introduced. Runtime changes in
this unit are **comments only**; new behavior coverage lives in test-only code.

## Safe reproducible offline native fixture

Only gui-tester launches GUI. Build/generate with normal HOME; only the ready
binary's environment is isolated. Use the existing stage7 devShell snapshot
because the uncommitted rename is invisible to Git flakes (README caveat):

```sh
DEV="path:$PWD/.opencode/tmp/stage7-dev" # same unchanged devShell, NOT final package source
nix develop "$DEV" -c python3 scripts/stage8-fixtures.py --label native \
  > .opencode/tmp/stage8-native-fixture.json
ROOT=$(nix develop "$DEV" -c python3 -c \
 'import json; print(json.load(open(".opencode/tmp/stage8-native-fixture.json"))["root"])')
# Before launching: settings already exist, tray + all notify flags false.
# Do NOT launch first and write settings afterwards (stage7 harness mistake).
# Preserve WAYLAND_DISPLAY/XDG_RUNTIME_DIR/DBUS_SESSION_BUS_ADDRESS from real session.
# Only gui-tester (choose unused 922x; discover MCP tools/signatures afresh):
nix develop "$DEV" -c env HOME="$ROOT/home" \
 XDG_CONFIG_HOME="$ROOT/xdg-config" XDG_DATA_HOME="$ROOT/xdg-data" \
 XDG_CACHE_HOME="$ROOT/xdg-cache" SLINT_BACKEND=winit \
 SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=9228 \
 "$PWD/target/debug/mc-server-manager"
```

Generator accepts **a label, not an arbitrary target**; validates path ancestors
against symlinks, creates a unique absent `.opencode/tmp/stage8-LABEL-UUID` root,
and writes every file with create-new. Marker + SHA256 manifest cover the owned
tree. No GUI/HTTP/Java/subprocess is run. Optional legacy Settings JSON lives
under `canaries/` (late defaults naturally include tray/notify=true); **do not use
it as the native launch configuration**. The actual launch Settings sets every
dangerous flag explicitly false. Metadata deliberately omits safe late fields;
no `never-run.jar` exists, no launcher executable/core download is provided.

Four cards: Paper plugins3, Fabric mods2, Velocity native TOML + constant
**nonsecret** forwarding fixture, Vanilla empty world/mod route. Each has UTF-8
long-line text, PNG, ANSI/Unicode latest.log, local2-name player lists with fake
UUIDs/IP from documentation range. Stopped online count must be0 despite old
log summary. Paper/Fabric have gzip parseable NBT seed424242/normal/cheats true,
two gamerules, world region canary, ZIP datapack + disabled ZIP, old backup ZIP.
Packs contain valid MR/CF inspect-only, missing-key required CF, bad embedded
hash, traversal and invalid ZIP. No valid Create/Install requires native success.

### Semantic all-screen checklist (no coordinates or guessed MCP calls)

Initialize MCP and **list actual tools/signatures** each launch. Obtain element
tree/IDs/properties. Use supported semantic set-value/text-input/keyboard actions;
Slint1.18 editor input tools must be discovered, not guessed from prior scripts.
Use ui-contract IDs; probes are `AppWindow::probe-*`, values in accessible-label.
Never read Settings API-key or Velocity secret properties/values through MCP.
If tooling cannot edit native TextEdit, record that and do not fake a callback
Save as a native text-input PASS. No XY/focus/mouse-coordinate automation.

1. **Servers**: server-count4, all stopped; capture own window. Select Paper card
   by `Open server Stage8 Paper — Плагины` or its discovered actual label. Tabs
   include Plugins/Worlds/Config, not Velocity. Console overview status stopped,
   history empty, no process; type harmless draft but **do not Send/Start**.
   Console filter/follow/Clear are local; cleared console is not disk logs.
2. **Logs** `ServerScreen::logs-tab`: `logs-loading=false`, cleaned Unicode line
   and no ANSI/control or historical online summary; Copy/Follow if supported.
   `.gz` is not selected; do not invent historical-compressed-reader coverage.
3. **Launch** `::launch-tab`: wait launch-ready, min512/max1024, auto-start /
   watchdog false, rules0. Change max to1536 **without Save**, visit Console and
   back: draft retained. Before leaving selection restore max1024 or leave
   unsaved (selection will discard). Do **not** open Change version: unlike
   Wizard, Launch open-versions immediately requests the live catalog. Do not
   apply versions/scan Java unnecessarily or enable scheduler/watchdog/boot.
4. **Files + Editor** `::files-tab`, wait files-ready/path empty. List/grid and
   sorting are local. Open `notes.txt` using full target label; editor-ready true.
   Edit UTF-8, use `EditorDialog::close`: discard-open true. Cancel preserves
   content; `EditorDialog::save` writes only notes, then close the clean editor
   before selecting Config. **Native editor modal blocks underlying tab buttons**:
   clicking a disabled Config tab is not a navigation request/guard test. The
   close/Cancel/Save/close sequence tests the actual native guard without injected
   callbacks; broader navigation callback guards are separate production tests.
   Open preview.png, wait image-loading=false/error empty/size1×1, close via
   `ImageViewerDialog::close-image`. Do not mutate traversal canary; unsafe
   paths/links are comprehensively automated, not an invitation to user paths.
5. **Config/MOTD/icon** `::config-tab`: wait ready, unknown key/comment survive.
   Use `ConfigTab::motd` (or raw mode actual native editor), change to
   `Stage8 Привет 😀 &aSaved`, Back → config-discard-open, Cancel retains.
   Save; inspect fixture disk **not probes** for ASCII UTF-16 surrogate escapes
   and preserved unknown key/comment. Files→server.properties must show actual
   saved bytes. Config retains its own clean snapshot across tabs until explicit
   Reload; after a Files edit, stale Config Save must conflict, then Reload with
   confirmation picks up the Files bytes (new P regression proves this).
   Existing64×64 icon visible; portal choose only fixture
   `canaries/icon-64.png` is optional—no chooser PASS inferred from headless.
6. **Export** Config `ExportPanel::export`: wait export-busy=false,
   error empty/files3 and real result path under owned servers/exports. Repeat
   export if desired to verify no-clobber suffix. Run independent verifier below;
   no world/config/player/secret members. Unsaved Config is not exported.
7. **Worlds** `::worlds-tab`: wait ready/worlds-count1. Select world, expect
   seed424242, difficulty normal,2 rules,2 packs (enabled/disabled variants).
   Do not Apply commands stopped. Backup target world; wait busy=false, new ZIP.
   Open `WorldsTab::backups`, auto-days/keep0. On the **new** backup exercise
   rename/cancel-delete/restore confirmation Cancel; do not delete protected
   original backup/world. Close. Toggle a datapack off/back **to original** only
   if no same-name counterpart conflict; enabled.zip and disabled.zip differ.
   Never press URL Download/Modrinth Search. Local chooser optional only own pack.
8. **Plugins** `::mods-tab`: installed-count3. Refresh installed is local; toggle
   enabled.jar off/back, byte hashes unchanged. Delete confirmation Cancel keeps
   artifact. Do not Update/MR search/gallery (network). CF missing-key local
   validation may be tested with query but do not add a key. Back, Fabric:
   Mods installed2/folder mods, Worlds valid; Vanilla has no Mods/Plugins, empty
   Worlds allowed. All game cores Config/Players/Files route to real content.
9. **Players** Paper `::players-tab`: ready, online0/cache0, whitelist/ops/banned2
   each, IP bans1; actions stopped-disabled. Opening/manual refresh tries local
   process list (fails locally if stopped), not Mojang. No profile resolve/network;
   no actual kick/ban/whitelist writes: these require a running process, they are
   **not offline JSON editors**. New local-list fixture deletion is unnecessary.
10. **Velocity** Proxy: six tabs Console/Logs/Launch/Files/Players/Velocity,
    no Config/Worlds/Mods. `::velocity-tab`: native-format=true, has-secret=true;
    do not read secret. Change MOTD via `VelocityTab::motd`; Files/Back → guard,
    Cancel retains. Save; verify unknown advanced42 and native hyphenated keys,
    unchanged secret SHA256. Add dialog candidates are three non-proxies;
    Cancel safe. Referenced lobby cannot be removed; do not rotate secret here.
11. **Wizard10** Back to Servers→`ServersScreen::new-server`: ready, Paper,
    RAM512/1024, EULAfalse; Java discovery may run installed `java -version` only.
    Select all10 actual core popup options, inspect loader/snapshot conditions,
    manual version/Java25 (no versions Load buttons). Negative submit EULAfalse
    retains form and creates no folder/card. No valid Create/EULA submit.
    New Proxy shortcut opens Velocity, its own version label, then Back.
12. **Import** `ServersScreen::import`: set full own pack path by actual semantic
    tool; Inspect ordinary.mrpack then ordinary-cf.zip, correct local summary.
    Inspect bad-hash/invalid/traversal -> inline error/no new server/escape.
    Required-cf with absent key can be negative Install only with fixture consent
    and valid RAM: must fail before I/O/core resolution. Never Install ordinary
    valid packs; successful native import requires unauthorized core download.
13. **Settings** `ServersScreen::settings`: ready, draft search/categories,7
    themes +custom preview, RU/EN preview, Back immediately restores committed
    values (no confirm, deliberate policy). Save language RU/theme chosen if
    needed for native screenshots; verify only isolated settings changed, future
    extension preserved. Keep tray/notification/startup off during all-screen run.
    Scale change needs restart; automation already checks policy, do not change
    compositor/global theme. If testing saved125%, launch a **new own process**
    only, no claim changing live scale. Restore100 before minimum-size images.
14. At **1280×820 and940×620**, both EN/RU: use actual window-size facilities if
    available; check accessible labels/viewport bounds/actions/modals, own-window
    screenshot **one per screen** (not a full desktop/panel with foreign data).
    Existing I tests cover both sizes automatically; do not label those native.
15. Optional tray/test notification checkpoint: stage6 recipe's PID-scoped SNI
    ownership checks only. Enable saved tray in **isolated Settings**, confirm
    own native Ready, dirty Config survives close→own SNI Open; Quit own item.
    For real notification only one constant Test request with saved master on;
    no foreign bus calls/reads/panel restart. Privacy-safe own icon/toast crop
    only if safely possible. Otherwise keep visual presentation manual/open;
    functional stage6 evidence is not a visual PASS. Disable after/quit own PID.

### Byte/canary/export verification and cleanup

```sh
nix develop "$DEV" -c python3 scripts/stage8-fixtures.py --check "$ROOT" \
 > .opencode/tmp/stage8-native-after.json
# Use the actual export result path printed by the UI, not a guessed name:
nix develop "$DEV" -c python3 scripts/stage8-fixtures.py \
 --verify-export "$ROOT" "$ACTUAL_EXPORT_PATH"
```

The checker requires its own marked root, rejects symlinks/special files and
unexpected writes outside the explicitly scoped runtime-cache policy below;
protects original world/NBT/player/meta/pack/secret bytes,
canary outside server roots and absent runtime. It permits explicit Paper
properties/notes, native TOML and isolated Settings edits, bytes-identical
artifact toggles, new world backups and exports; emits before/after hashes
without contents. Restore datapack toggle before running it. Backup **new**
rename/delete is fine; never rename/delete original fixture backup. Actual icon
replacement with identical fixture bytes is fine. New autostart files are not
allowed by this general checker; if testing autostart separately, turn it back
off/delete through Settings before final check, never launch its desktop entry.

#### Native runtime-cache policy (test harness only)

The real isolated Wayland run generated **fontconfig** cache12 regular files,
`CACHEDIR.TAG`, and compatibility symlinks named cache9/10/11 pointing to cache12.
It also generated **Mesa** `mesa_shader_cache/{marker,index,<hex>/<hex>}` files
for GPU shaders. These were observed with lstat semantics, not guessed cache
names. Their changing contents are transient renderer/font artifacts, **not
server/application data**. Only `xdg-cache/fontconfig` and
`xdg-cache/mesa_shader_cache` are excluded from the protected-byte inventory.
This is **not** a blanket exclusion of XDG_CACHE_HOME or arbitrary namespaces.

Root/ancestors, `xdg-cache` itself and both named cache roots must be real
directories, never symlinks. The metadata-only cache walker uses lstat/manual
scandir traversal, never follows symlink directories and never opens cache files
or link targets. Only **inside fontconfig** may a leaf symlink be recorded,
including dangling/cyclic/outside-pointing links: report contains the relative
path/type and SHA256 of the **link text**, not resolved target paths/content.
Regular cache files report size only; directories report type; total entry count
is explicit. Mesa links and all cache special files fail. Unknown cache namespaces
fail, as do links/special files anywhere else (servers/worlds/players/secret,
config/home/canaries, manifest and ownership marker included). No baseline or
cache file is deleted/rewritten to obtain PASS. Protected SHA256 policy and
allowed application edits remain unchanged. The checker is not a sandbox against
an adversarial concurrently renaming external process, nor does ignoring cache
content prove where a renderer wrote via a link; no protected-data change was
found in this stopped fixture's actual audit.

Verifier is independent stdlib `zipfile` CRC/decompression + SHA1/SHA512 and
actual source-byte equality; validates **unique indexed artifact paths**, exact
eligible regular-source path set, exact ZIP member set, core and sizes for all
three Paper/two Fabric artifacts. Source suffixes match production top-level
JAR/ZIP/disabled artifact policy (case preserved); unrelated regular entries and
directories are ignored, not counted as artifacts. Source folder/file ancestors
and archive links/special files are rejected before reading; regular descriptors
use no-follow where available. It is not a copy of the Rust writer.
It accepts only this fixture's own exports, never arbitrary user archives.
Fixture-tool safety tests create unique roots and remove only those roots after
ownership validation. Optional tools are in `scripts/` (thus allowed into Nix
source), but not a Rust/build/runtime dependency; `.opencode/tmp` remains excluded.
Check no runtime/JAR/child was created; quit only the tracked own app. Retain
evidence under `.opencode/tmp`; remove only the created owned root if desired.

## Preservation audit and gates

Read-only pre8 baseline: `.opencode/tmp/stage8-baseline/{source.tar,tracked.diff,
status.txt,agent.diff,SHA256SUMS}`. Do **not** restore it over the worktree.
Stage8 audit compares every archived file to current work per SHA256, with an
explicit changed/added allowlist and reasons; no missing files allowed.
`scripts/audit-stage7.py` and stage7 ledgers are historical, **not rewritten to
pretend app bytes remain identical after these intentional test/comment edits**.
Cargo.lock, LICENSE, all icons/PO/tray bytes and agent model/variant diff must
match pre8 exactly. Audit inputs/report live only in `.opencode/tmp/stage8-implementation-audit*`.

Intentional baseline changes:

| Path | Reason |
|---|---|
| `app/src/server_view/tests.rs` | Join new acceptance helper on existing Slint loop |
| `app/src/server_view/acceptance.rs` (new) | Actual cross-screen production regression + pure legacy JSON preservation |
| `app/src/lib.rs` | Remove obsolete minimal/stage2 comments; runtime code unchanged |
| `app/ui/appwindow.slint` | Clarify full routing and unknown-route fallback; presentation/API unchanged |
| `docs/ui-contract.md` | Current app paths/full §§1–18, old partial/export/pending notes clarified; acceptance semantics, no new API |
| `docs/migration-map.md` | Stage8 implementation/offline acceptance and final independently verified gates closed; platform limits retained |
| `README.md` | Final implementation/offline acceptance status, exact evidence/limits and test-tool instructions |
| `docs/stage8-check.md` (new) | Full command/screen/event traceability, offline recipe, evidence/limits |
| `scripts/stage8-fixtures.py`, `scripts/test_stage8_fixtures.py` (new) | Safe independent offline fixture + canary/ZIP verifier and tool-safety tests |

Builder gate results/evidence are recorded below; no GUI was launched by builder.
Native/review chronology follows the initial gate ledger. The final independent
recheck, **fresh reviewed source** Nix build and packaged native smoke are now
complete; their exact results are recorded under **Final closure**.

### Initial builder execution results (historical; current final gate below)

| Gate | Actual result / evidence |
|---|---|
| fmt all / clippy workspace all-targets locked `-D warnings` | PASS; `.opencode/tmp/stage8-builder-check.log` |
| Workspace tests | **200 lib +9 GUI integration +7 packaging, 0 failed/ignored**; same log. Baseline199/9/7 retained; one pure JSON test added, production chain extended rather than new Slint thread |
| MCP-feature build | PASS, same log; builder did **not** run GUI |
| actionlint / shellcheck3 packaging scripts / pinned0.11.8 schema | PASS, same log; schema SHA256 `be2dacde535cf7f563791bb54967335006c3681641ec1bb8336eccc60511051b`; not a bundle build |
| Optional fixture-tool tests | **5 PASS** with `python3 -B -m unittest discover -s scripts -p 'test_stage8_fixtures.py'`; `.opencode/tmp/stage8-fixture-check.log` |
| Fixture versus actual production readers/exporter | PASS: standalone **test artifact** `.opencode/tmp/stage8-fixture-probe.rs` linked current library without Window/run; actual four legacy metadata reads, gzip NBT seed424242/normal/2rules, native Velocity read,1×1 PNG safe decode, Paper3/Fabric2 production artifact exports. Python independently checked ZIP CRC/index SHA1/SHA512/size/source bytes; same fixture log |
| Canary check after actual exports | PASS; `.opencode/tmp/stage8-fixture-smoke-check.json`, SHA256 before/after and only two new exports. All original canaries unchanged, runtimes absent |
| PRE8 preservation audit | PASS: **190 archived files;184 byte-identical;6 intentional changes;4 additions;0 missing**. Agent diff, Cargo.lock, LICENSE byte-exact; audit JSON/TXT/log under `.opencode/tmp/stage8-implementation-audit*` |
| `git diff --check` | PASS; no staging/commit/reset/restore |
| Fresh final Nix / independent review / native all-screen | **At builder time PENDING**; all subsequently passed in the agreed scope — see final native chronology and Final closure. This historical row is not current pending work |

The passing fixture smoke root is recorded in
`.opencode/tmp/stage8-fixture-smoke.json`; it is builder-owned and has already
exported both cores. Gui-tester should use the generator for a **fresh** root.
An initial inherited tiny PNG fixture failed independent CRC validation and
Fabric metadata lacked its exact export loader; generator now constructs valid
RGBA PNG chunks with checked CRC and includes Fabric loader0.16.10. Tool tests
and production readers caught/proved those fixes. Early new-test assumptions
were corrected to the actual existing semantics: hidden Velocity capability
metadata remains plugin-typed, and cached Config requires explicit Reload after
Files edits (stale Save correctly conflicts). **No production functional defect
was demonstrated**, so no speculative controller rewrite was made.

### Historical initial native/cache follow-up (2026-11-04, then PARTIAL)

Gui-tester's `.opencode/tmp/stage8-gui-results.json` records the first real native
Wayland run, own PID **208636**/niri32, already closed. Main screens plus Editor/
Image were opened, stopped player-list counts observed, Paper export3 produced
and independently verified, and a new world backup produced. Screenshot window
size was946×1035, **not** the two requested acceptance sizes. No production bug
was reported. The initial canary run stopped on renderer-created fontconfig
links, before it could compare protected files; this was a **harness failure**,
not evidence of a data mismatch and not a functional GUI PASS.

The narrowly scoped cache fix changes only the two Python test tools and this
ledger. New regressions cover non-followed local/outside/dangling/cyclic fontconfig
links, unchanged protected hashes with valid cache, a changed canary still failing,
cache-root/noncache links, FIFO/special files, unknown cache namespaces, link-free
Mesa metadata and marker/manifest links. Full Python count is **11**, run with
`python3 -B -m unittest discover -s scripts -p 'test_stage8_fixtures.py'`.
Actual results and read-only native fixture verification are recorded in
`.opencode/tmp/stage8-cache-fix-check.log`,
`.opencode/tmp/stage8-native-cache-fix-after.json` and
`.opencode/tmp/stage8-native-backup-verify.json`. The latter independently checks
all old/new ZIP file members against current source world bytes (directory entries
handled separately), CRCs and exact member inventory, plus original manifest
hashes and actual export source bytes. These filesystem proofs do **not** imply
the pending native action sequence was executed.

Focused results: **11/11 Python PASS**, syntax/`git diff --check` PASS; native
checker **PASS with all72 original file hashes identical and no intentional
edits**. This includes4 metadata files,8 world files,20 player-list files and
the forwarding secret. Only new files are the native Paper MRPACK and
`world-20261104-181941.zip`. Both original/new backups have exact4 source-file
members/bytes and valid CRCs; the new ZIP additionally contains legitimate
directory records. Export3 artifact bytes/sizes/SHA1/SHA512/CRC all match.
Runtime-cache report has306 metadata-only entries (36 directories,99 regular
files,171 fontconfig symlinks); no link target/cache file content was opened.
Focused source proof `.opencode/tmp/stage8-cache-fix-source-proof.json` confirms
all153 inventoried `app/` files byte-exact and only the permitted three source
paths changed. PRE8 audit still passes190/184/6/4/0 with baseline/agent/lock/
license intact. The fixture manifest and original partial GUI report were not
rewritten; own PID208636 is absent. No native functional result is promoted.

Independent pre-fix Rust gates remain **200 lib +9 GUI +7 packaging PASS** in
`.opencode/tmp/stage8-independent-check.log`. No Rust/Slint code/API/probe,
dependency, real user settings or agent configuration changes in this fix;
no GUI/Java/MC/network launch or fresh Nix package build by builder. PRE8 audit
allowlists stay the same6 changed/4 added paths; only already-added tool/ledger
hashes are refreshed, never the immutable baseline. **At that point**, native text edits/save/guards,
Launch draft retention, console/log functional actions, datapack/plugin toggles,
Velocity edit/save/candidates, Wizard10/negative submit, Import inspect/negative,
Settings EN/RU/themes/save/rollback, both sizes/languages and tray/toast visuals
remained unverified until gui-tester continued below. The original result JSON is retained
as a partial historical observation, not rewritten as a PASS.

### Final combined offline native acceptance and review-fix freeze

The final agreed offline coverage is **PASS with explicit caps**, not “all native
platforms/all external operations.” Evidence chronology is retained verbatim:

1. `.opencode/tmp/stage8-gui-results.json`: initial **INCOMPLETE** observation-only
   run/screenshots and real export/backup, own PID208636 closed. Cache checker
   harness failure was corrected above without changing data canaries.
2. `.opencode/tmp/stage8-gui-final-results.json`: continuation labelled
   **PARTIAL_PASS_WITH_CAPS**, own PID209989 closed. Actual semantic native UTF8
   notes edit/Close-Cancel-Save and disk bytes; Config Unicode MOTD/guard/Save to
   ASCII Java UTF16 escapes with unknown key/comment; plugin toggle-back/delete
   Cancel; datapack toggle-back; native Velocity MOTD/guard/Save/unknown advanced42/
   native keys/unchanged secret hash/Add candidates3; Launch RAM1536 draft retained
   without Save; Console query/Follow/Clear without Send; Players stopped counts;
   ordinary MR/CF Inspect and bad-hash/traversal/invalid errors **without Install**;
   RU preview/Back EN rollback/RU Save with extension preserved. Earlier real
   export and backup evidence is carried forward, not repeated by assertion.
3. `.opencode/tmp/stage8-gui-clarification.json`: latest **PASS**, own PID212279 /
   window34 closed. It supersedes only the continuation's limited Wizard/themes/
   log fields. All10 actual creation cores were selected:
   `velocity,paper,purpur,spigot,bukkit,vanilla,fabric,quilt,forge,neoforge`.
   The tester's earlier Folia expectation was wrong: Folia supports Plugins on
   existing metadata but is **not** one of the10 creation cores. NeoForge was
   selected, manual Java25 persisted, EULAfalse/negative preflight stayed idle.
   Theme probe after each actual selection matched all8 expected IDs:
   `dark,midnight,kanagawa-paper,catppuccin,gruvbox,tokyonight,nord,custom`;
   Back rolled back to dark. Own-window `stage8-logs.png` visually shows Stage8
   Привет/stopped line/no literal ANSI, emoji monochrome fallback glyph; this is
   **not byte-exact MCP text**. Orchestrator independently viewed that image.
   `stage8-final-settings-ru.png` proves the native RU Settings presentation.

Latest canary `.opencode/tmp/stage8-clarification-check.json` is PASS: the only
intentional original-file edits are Paper notes/properties, native Velocity TOML
and isolated Settings; additions are the Paper export and new world backup.
All metadata/world/player/forwarding-secret/outside-server protected bytes match
the original manifest. Runtime-cache metadata policy stays narrowly scoped.
`.opencode/tmp/stage8-native-backup-verify.json` proves CRC and exact4 world-member
source bytes for both ZIPs; `.opencode/tmp/stage8-native-export-verify.json` records
the real Paper3 export CRC/SHA1/SHA512/source-byte verification. Fixture data and
screenshots are retained; all three owned GUI PIDs are closed.

Independent read-only review session `ses_e5829624dffeS0dBIRPsXvgIgg` found **no
production blockers**, verified preservation/comments-only runtime changes and
the new production cross-feature semantics, and independently checked the native
Paper3 archive against source bytes/hashes. It found one **test-verifier defect**:
comparing artifact-list length to directory length let a duplicate indexed path
mask omission of a different source artifact when ZIP members remained unique.
The fix requires unique index paths and exact eligible source/ZIP sets, retaining
existing CRC/size/hash/byte checks. Source folders/files and archive descriptors
are no-follow/regular-only. Seven new Python tests exercise the actual verifier:
valid Paper3/Fabric2 with ignored nonartifacts; same-length duplicate+omission;
dropped artifact; foreign/traversal paths/extra ZIP entry; substituted bytes even
with internally correct hashes/CRC; source directory/file links to owned external
targets; and linked/FIFO archives. They construct independent small indexes/ZIPs,
not copies of the Rust export writer. Total Python tests: **18**.

Final review-fix gate and corrected real native export verification are logged in
`.opencode/tmp/stage8-review-fixes.log`. No Rust/Slint/controller/API/probe change,
dependency/lock/license/icon/PO change, GUI/MC/network launch, staging/commit or
publication is part of this fix. README is frozen with final implementation/
offline coverage wording **before** the orchestrator's fresh Nix package snapshot;
it links this ledger for exact build evidence instead of prematurely claiming a
stage8 Nix PASS. **At that freeze point** final Nix build and review recheck/owner
closure were pending; they are now closed by the subsequent evidence below.

Final review-fix execution: **fmt/clippy all-targets locked `-D warnings`,200 lib
+9 GUI+7 packaging, MCP build, actionlint, shellcheck, pinned schema and diff-check
PASS;18/18 Python PASS**. The corrected verifier accepts the retained actual
native Paper3 archive (`stage8-review-native-export-verify.json`); current fixture
canary check also passes with exactly the four documented edits
(`stage8-review-canary-check.json`). All153 inventoried application files remain
byte-exact; PRE8 audit is190 baseline/184 unchanged/6 intentional changes/4
additions/0 missing, agent diff/Cargo.lock/LICENSE intact. Frozen README SHA256:
`7a2263541eea21d4f42af759511b13f36595fdd6596f109b8ca0c216360e77f3`.
No fresh final Nix package was built by builder during that implementation unit;
the orchestrator subsequently completed the fresh build recorded below.

**Caps remain, not migration blockers:** native window946×1035 only; both
1280×820 and940×620 EN/RU are automated presentation tests, **not native runs**.
Live game/core Create/Import success/CDN/catalog, native portal choosers/opener,
native Windows/macOS and tray/toast visuals are untested. Stage6 private-bus/
native SNI functional and stage7 packaged Nix evidence are carried forward, not
relabelled as physical tray/toast visual proof. No foreign-desktop capture,
additional successful native install or new screenshot sweep is required to
pretend these external caps were covered.

## Final closure — all agreed Stage8 gates passed (2026-11-04)

The migration is **✅ complete in the agreed offline combined scope**, without
promoting historical partial runs or the platform/delivery limits below to PASS.
There is no remaining implementation/review/Nix gate for this stage. The external
tracker remains orchestrator-owned; this closure changes only this ledger and
`docs/migration-map.md`, both excluded from the Nix source filter. README and all
packaged source inputs remain frozen byte-for-byte; no rebuild or GUI rerun is
needed for these two status-document edits.

| Final gate | Actual independent evidence / result |
|---|---|
| fmt / clippy workspace all-targets locked `-D warnings` / workspace tests / MCP build | **PASS:200 lib +9 GUI integration +7 packaging,0 failed/ignored** — `.opencode/tmp/stage8-final-check.log` |
| actionlint / shellcheck / pinned0.11.8 schema / Python | **PASS;18 Python tests PASS** — same final log. Schema and packaging tests are not standalone installer builds |
| Extra production-chain stability | **Three additional executions PASS**, each actually running the full single headless production-chain test (~25s), not0-test filters — `.opencode/tmp/stage8-production-repeat-check.log` |
| PRE8 source / agent / formats / command inventory | **PASS:190 baseline files,184 identical,6 allowlisted changes,4 additions,0 missing**; immutable baseline SHA, agent diff, Cargo.lock/LICENSE byte-exact; all79 command IDs occur exactly once — `.opencode/tmp/stage8-final-preservation-audit.log` and stage8 audit JSON/TXT |
| Independent focused review recheck | **PASS, unresolved BLOCKER0/MAJOR0** — `.opencode/tmp/review-stage8-fixes-recheck.md`. Duplicate-index/omitted-source verifier defect and documentation findings CLOSED; actual native Paper3 and independent Fabric2 cases accepted, original counterexamples rejected |
| Native all-screen offline semantics | **Combined PASS with caps**, using the retained initial/continuation/clarification chronology above; own-window semantic MCP input, all10 creation cores/all8 palette probes, local inspector and real backup/export. Latest `.opencode/tmp/stage8-clarification-check.json` preserves protected metadata/world/player/secret/canary bytes |
| Fresh final reviewed Nix package | **BUILD SUCCESS** — `.opencode/tmp/stage8-final-nix-build.log`; snapshot recorded in `.opencode/tmp/stage8-final-nix-snapshot-path`, result `.opencode/tmp/stage8-final-nix-result`. Actual successful build command: `sh_1a7e232a20011W9uehrIudK71F` |
| Frozen filtered source | **All173 input-file SHA256s match the reviewed worktree**, no caches/user data/credentials/legacy payload — `.opencode/tmp/stage8-final-source-audit.json`. Path snapshot includes untracked `app/`; no Git-add workaround. Flake/Cargo.lock unchanged |
| Actual packaged release native smoke | **PASS outside nix develop**, release ELF without MCP — `.opencode/tmp/stage8-gui-packaged-results.json`, `.opencode/tmp/stage8-packaged-audit.log`, own screenshot `.opencode/tmp/stage8-native-packaged.png` |

### Exact fresh package identity and payload

Canonical result:

```text
/nix/store/1cdil86xnh9dpr6nfimns8dyx4i5kmwi-mc-server-manager-1.1.7
binary SHA256: 68f3e44504f6c12128e1d4a737ff6855de64da495b3f58482f7a7cd4832e2c5d
README SHA256: 7a2263541eea21d4f42af759511b13f36595fdd6596f109b8ca0c216360e77f3
```

The **output store path differs from stage7**: README/test-tool inputs changed.
The release binary hash matches stage7 because stage8's production edits are
comments only (new regressions are test-only); equal ELF bytes do not mean the
old package was reused as final evidence. Version1.1.7, binary/library names,
app ID `dev.mcsm.manager`, GPL-3.0-only and user locations/formats remain unchanged.
Installed README/LICENSE match the frozen source (full GNU GPL text), all six
installed PNG hashes match source, and desktop Icon/StartupWMClass are correct.
The orchestrator independently repeated payload comparison/binary hash/diff-check.

Gui-tester launched the **actual final release ELF** with isolated fresh fixtures,
all autostart/watchdog/backup/schedules/notifications/tray off and no runtime JAR.
Initial process environment had no `LD_LIBRARY_PATH`, `XKB_CONFIG_ROOT`, `APPDIR`
or `SLINT_SCALE_FACTOR`; this was not a devShell-dependent wrapper smoke. Own
`/proc` mappings showed Wayland/libxkbcommon/EGL/fontconfig; RPATH and compiled XKB
closure supplied native runtime resources. The own window showed four stopped
Fabric/Paper/Vanilla/Velocity cards with the correct app ID. Own OS close removed
PID233300/window53; fixture check passed with all72 original protected hashes
unchanged and metadata-only runtime-cache reporting. No Java/game/core/network,
foreign panel or real user settings were involved.

This **release has no slint/mcp**: its scope is visual/metadata/native closure and
close, not a repeat of debug MCP functional workflows or measured runtime scale.
Debug native semantic evidence and release smoke therefore complement each other
without conflating their coverage. Native debug window946×1035 and visual Logs
limits remain as stated; EN/RU1280×820 and940×620 are automated presentation tests.
Stage6 native SNI/lifecycle evidence remains functional, not newly certified tray/
toast visuals. Live services/game/core installation, native choosers/opener,
standalone installers, Windows/macOS/PowerShell/remote CI/cache roundtrip remain
the explicit external delivery/platform checkpoints below, not incomplete Stage8
migration work.

### Documentation-only closure preservation

The final closure proof is `.opencode/tmp/stage8-final-closure-proof.json` and
accompanying log: it compares all173 frozen inputs and all153 application files,
installed README/LICENSE and binary identity, immutable PRE8 checksums/agent diff,
and current source inventory. Only the two excluded status documents intentionally
differ from their pre-closure freeze hashes; the original freeze/source-audit
JSONs and historical ledgers/baselines are not rewritten to hide this difference.
`git diff --check` passes. No README/app/scripts/packaging/Cargo/flake/lock/license/
icon/PO/agent/index change, compilation, GUI launch, upload or commit accompanies
this documentation-only closure.

## Still-open delivery/platform checkpoints (not migration implementation gaps)

Standalone AppImage/deb/**real** RPM payload builds, NSIS/MSI/native Windows,
PowerShell inspection/native macOS, cross-distro compatibility, remote CI and
Cachix roundtrip remain unexecuted. Private-bus Linux adapter tests do not certify
Windows/macOS; schema/dummy RPM tests do not certify real installers. No network
project upload/tool install/release/tag/cache push was performed. No MC/Java boot
or core/CDN/live catalog was attempted. Real tray/toast visuals can remain an
explicit manual item without fabricating a PASS or blocking unrelated code.
