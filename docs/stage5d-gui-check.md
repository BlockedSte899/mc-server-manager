# Stage 5d — isolated Players / Config / Velocity checkpoint

Final independent gate **PASS: 142 lib + 7 integration**, fmt/clippy `-D warnings`,
MCP-feature build and `git diff --check`. Offline headless MCP checkpoint and
independent review/rechecks also **PASS**. **Final Nix source snapshot build PASS;
stage 5d is complete, without a commit.** Native Wayland, real Minecraft/Velocity,
Java, system portal and live external HTTPS were not exercised.
Read-only baseline: `.opencode/tmp/stage5d-baseline/source.tar` and tracked.diff;
never restore it over the dirty working tree. Stages 3/4/5abc and user agent
model/variant edits are preserved. No commit.

Final independent log: `.opencode/tmp/stage5d-final-check.log` (fmt, clippy all targets with
`-D warnings`, workspace tests and `cargo build --features slint/mcp`). Tests use
disposable roots; actual commands use a harmless fake stdin process, avatar and
chooser I/O are injected at production boundaries. They are not live coverage.
The headless MCP UI checkpoint (`stage5d-fixed-results.json`, 11 checks PASS)
used the post-first-fix binary. The final console-only follow-up does not change
UI properties/callbacks and does not claim another native console MCP run.
Its independent review repeated six production-reader tests, the production
headless bridge and the original delayed-stdout proof — all PASS:
`.opencode/tmp/review5d-console-recheck.log` and accompanying report.
Earlier builder logs `stage5d-check.log`, `stage5d-review-fixes.log` and
`stage5d-console-fix.log` remain historical evidence. Nix source snapshot log:
`.opencode/tmp/stage5d-nix-build.log` — **PASS**, successful background command
completion received. The snapshot includes all final source/review fixes;
only documentation/tracker updates followed it.

## Completed offline MCP checkpoint

All actions used disposable HOME/XDG/server roots. Testers stopped only their
own app processes and removed only their newly-created fixtures. No real game
process, server download or user configuration was used.

| Area | Observed result |
|---|---|
| Routing / labels | Alpha/Beta: Players + Config, no Velocity. Proxy: Players + Velocity, no Config/Worlds/Mods or game-player action cards. Actual RU/EN labels and old-tab navigation passed; two tab rows fit 1280×820. |
| Stopped Players | Historical logs do not create ghosts: online/cache 0, whitelist/ops/banned 1 each, IP bans 2. Actions disabled; `keep → keepz` without refocusing after >5 s, Accepted keys, no errors/toasts. |
| Config draft | Quick/raw/MOTD stay synchronized. Invalid `\\uD800` retains raw/error/dirty and cannot publish. Reload/Back/tab Cancel retains edits; Discard follows the original target. Files-editor dirty guard still works. |
| Config actual Save | Port 25566/max players 37 and fixture MOTD saved; comment and unknown key survive. External edit conflicts leave disk unchanged and dirty draft intact. |
| Encoding / MOTD | Post-fix Latin-1 café and literal Cyrillic/emoji display correctly and persist as ASCII UTF-16 escapes. Second Save and Reload succeed. Formatting insertion at the end works; plaintext preview strips codes, displays HTML literally and does not rewrite stored ampersands. |
| Native Velocity | Add/address/save/remove unreferenced Beta works, native key/address/array shapes and unknown sections survive, backend properties unchanged. Referenced lobby removal fails without disk writes. Native enabled toggle is explicitly unavailable. |
| Legacy Velocity | Enabled false/true persists, unknown backend extension survives; Generate remains draft-only, Save retains inline secret without creating a secret file. |
| Sparse native / secret | Missing forwarding mode is displayed as none. MOTD-only Save leaves absent mode/flags/servers/secret-file fields absent. Explicit modern without a secret fails; Generate changes only draft, then explicit Save creates a confined secret file with mode 0600. Secret bytes were not queried/reported. |
| Protected files | Metadata, player JSON, unrelated mods/config and datapack hashes remain unchanged across intentional Config/Velocity changes. |

Evidence under `.opencode/tmp/`: `stage5d-results.json` (initial),
`stage5d-results-rest.json` (remaining pre-fix scenarios),
`stage5d-fixed-results.json` (11 post-fix checks).
Harness errors in the rest-results are marked SUPERSEDED by successful retries.
Final representative screenshots: `stage5d-players-ru.png`,
`stage5d-config-fixed-ru.png`, `stage5d-velocity-fixed.png` (masked secret only).

MCP could not resize to 940×620 or set the UTF-8 selection/caret: these are
automated presentation/selection coverage only, not MCP PASS. Disabled UI
navigation cannot directly exercise repeated Rust callbacks; production tests
cover that bypass. Running commands, avatar/network limits, chooser cancellation,
root/session barriers and final console drain are separately automated with
fake process/external I/O seams, not live server/API or portal verification.

## Review outcome

Initial scoped review identified three MAJOR issues (player-update loss under
running-lock contention, Java Properties encoding, native forwarding defaults)
and one MINOR missing tab text-fit assertion. All were fixed and independently
rechecked (`review5d-fixes-recheck.log`). That recheck caught a console-tail
regression introduced by the first fix; the final follow-up and independent
recheck resolved it. Final verdict: **no unresolved BLOCKER/MAJOR**.
Human-friendly translated quick-setting labels were also restored.

## Console-retirement follow-up proofs (focused fix 2)

Console ownership no longer depends on live-player retirement. It survives a
normal Stop/exit until both captured pipes finish, but not process-buffer/root
replacement or deletion. A monotonic token travels with native console events;
the actual ServerBridge rechecks it and the target ID on delivery. Obsolete idle
readers are cancellation-woken rather than accumulating across restarts. There
is no reader await of the global running mutex and no per-line task/queue.

- `stopped_current_process_keeps_delayed_stdout_stderr_and_one_final_eof`:
  real harmless child receives production Stop, prints final stdout/stderr and
  exits. Only external readiness is paused until **after** Stop/player retirement.
  Stdout is released first: its diagnostic is retained with **no** premature EOF.
  Stderr is released later: both diagnostics and one final EOF appear in
  `console_snapshot` and the actual forwarded scoped-event sequence. A late
  join remains console text but cannot repopulate the retired player cache.
- `normally_exited_current_process_keeps_delayed_stdout_stderr_and_one_final_eof`:
  same assertions after production spontaneous-exit monitor retirement, not a
  substituted lifecycle handler. No restart, Java, network or notification daemon.
- Strengthened `graceful_stop_drains_both_real_child_pipes_without_running_lock_deadlock`:
  real stdout **and** stderr exceed pipe capacity; asserts retained final
  diagnostics and exactly-once last EOF among all 4099 console records, and
  equality of snapshot/forwarded sequences, not merely Stop completion/size.
- `directory_root_aba_revokes_queued_events_and_delayed_old_pipes`: real settings
  transactions A→B→A after Stop permanently invalidate a previously queued
  native record. Obsolete paused readers finish without needing their I/O gate
  released; no old tail/events/cache appear under the reused ID/root.
  Same-ID/same-root restart rejection and Beta join/list/leave under the held
  running mutex remain exercised by their original reader regressions.
- Unified production headless bridge additionally accepts current scoped late
  records and rejects already-queued obsolete/wrong-ID scoped records.

All waits use readiness/event/EOF barriers plus bounded timeout, not timing sleeps.
The two reader tasks retain the existing bounded ring. EOF can legitimately wait
for an inherited FD held by a descendant; Stop does not wait on that pipe, and
replacement/root invalidation cancels obsolete readers. The 34 probes and all
UI properties/callbacks/IDs are unchanged. No native GUI run was made in this fix.

## Focused review-fix proofs

- `process::reader_tests::other_server_running_lock_does_not_drop_join_list_or_leave`:
  production stdout/stderr readers publish exact Beta join/list/leave cache and
  root/session-qualified events while the global running mutex stays held through
  publication and EOF. `obsolete_reader_cannot_publish_after_same_id_same_root_restart`
  rejects old cache/console/player/EOF publications after identity replacement.
  `graceful_stop_drains_both_real_child_pipes_without_running_lock_deadlock` runs
  actual production Stop against a harmless child emitting >pipe capacity on
  both pipes. Receive/EOF barriers and bounded timeouts, no arbitrary sleeps or
  per-line tasks. No Java/system service involved.
- `config::tests::latin1_unrelated_quick_edit_preserves_java_inputstream_values_and_actual_snapshot`:
  pre-existing `café` with byte E9 survives an unrelated max-players edit as read
  by the independent old Java Properties byte parser, including second Save and
  external conflict. Raw Unicode test validates actual ASCII bytes, known UTF-16
  surrogate units with std, then the independent Java parser for BMP/grammar,
  unknown keys, continuations, leading spaces and literal `\\u...`. Save retains
  the UI draft but snapshots serialized bytes; explicit Reload normalizes escapes.
  Serialized expansion over 2 MiB fails without publication.
- Velocity tests `minimal_native_motd_edit_preserves_absent_settings_and_does_not_create_secret`,
  `enabling_modern_requires_explicit_secret_without_rotating_existing_missing_secret`,
  and `sparse_legacy_patch_keeps_omissions_while_manager_creation_keeps_explicit_defaults`
  compare the complete semantic TOML tree, not just selected fields. Native omitted
  forwarding mode means **none**. A MOTD-only save preserves every absent flag,
  servers/try omission and absent secret file. Explicit modern activation without
  a secret fails clearly; existing modern/missing-secret files are not silently
  repaired. Manager creation still writes explicit modern defaults plus its secret.
- `stage5d_ru_en_tabs_editors_probes_and_secret_mask`: actual font-width fit for
  all tab descriptions at 940×620/1280×820, RU/EN, Mods/Plugins; row and two-row
  non-overlap; human-friendly translated port/max/online/whitelist quick labels,
  stable key-bearing ARIA, and no duplicated boolean raw-key label.

Public global properties/callbacks and the 34 state probes are unchanged.
New presentation IDs: `ConfigTab::body`, `QuickPropertyRow::{label,toggle,value}`.
Known limits remain: TOML comment formatting normalization, native enabled-toggle
unavailable, no native DnD; portal/live HTTPS/real game response and native rendering
are not covered by these automated checks. No MCP/review/Nix PASS is inferred.

## Fixture recipe (shell only, no Node/Python/Java/network)

Build with ordinary HOME. Only gui-tester launches the resulting GUI with the
fresh HOME/XDG below; preserve DBus/XDG_RUNTIME_DIR and the actual display env.
Use headless only as an explicitly recorded fallback, not a native Wayland claim.
All `never-run.jar` files are intentionally **absent**; never press Start/Restart.

```sh
ROOT=$(mktemp -d "$PWD/.opencode/tmp/stage5d-gui.XXXXXX")
export ROOT
printf 'Fixture root: %s\n' "$ROOT"
mkdir -p "$ROOT/home" "$ROOT/config/mc-server-manager" "$ROOT/data" \
 "$ROOT/cache" "$ROOT/servers"
cat > "$ROOT/config/mc-server-manager/settings.json" <<EOF
{"servers_dir":"$ROOT/servers","lang":"en","theme":"dark","ui_scale":100,
 "tray_enabled":false,"notify_desktop":false,"notify_on_start":false,
 "notify_on_stop":false,"notify_on_crash":false,"notify_on_backup":false}
EOF
for id in alpha beta proxy; do
 core=fabric; proxy=false
 if [ "$id" = beta ]; then core=paper; fi
 if [ "$id" = proxy ]; then core=velocity; proxy=true; fi
 dir="$ROOT/servers/$id"
 mkdir -p "$dir/logs" "$dir/mods" "$dir/world/datapacks/preserve"
 cat > "$dir/server.json" <<EOF
{"id":"$id","name":"Fixture $id","core":"$core","java":21,
 "mc_version":"1.21.1","jar":"never-run.jar","min_ram":512,"max_ram":1024,
 "is_proxy":$proxy,"created_at":"2026-11-02T00:00:00Z",
 "auto_start_on_boot":false,"auto_restart_on_crash":false,
 "auto_backup_days":0,"auto_backup_keep":0,"schedule":[]}
EOF
 cat > "$dir/server.properties" <<'EOF'
# Unrelated comment must survive quick edits.
server-port=25565
motd=Fixture \u041F\u0440\u0438\u0432\u0435\u0442 \uD83D\uDE00
max-players=20
online-mode=true
white-list=true
view-distance=10
simulation-distance=10
difficulty=normal
gamemode=survival
pvp=true
hardcore=false
spawn-protection=16
enable-command-block=false
spawn-monsters=true
spawn-animals=true
allow-nether=true
enforce-secure-profile=true
sync-chunk-writes=true
prevent-proxy-connections=false
max-tick-time=60000
fixture-unknown=must-survive
EOF
 for file in whitelist ops banned-players usercache; do
  printf '%s\n' '[{"name":"Alice","uuid":"12345678123412341234123456781234"}]' > "$dir/$file.json"
 done
 printf '%s\n' '[{"ip":"127.0.0.1"},{"ip":"::1"}]' > "$dir/banned-ips.json"
 printf '%s\n' 'There are 1 of a max of 20 players online: HistoricalGhost' > "$dir/logs/latest.log"
 printf 'DO NOT MODIFY\n' > "$dir/mods/preserve.yml"
 printf '%s\n' '{"pack":{"pack_format":48,"description":"DO NOT MODIFY"}}' > "$dir/world/datapacks/preserve/pack.mcmeta"
done
cat > "$ROOT/servers/proxy/velocity.toml" <<'EOF'
# This comment may be normalized away; unknown semantic values must survive.
config-version = "2.7"
bind = "[::]:25577"
motd = "Native fixture"
show-max-players = 500
online-mode = true
force-key-authentication = true
prevent-client-proxy-connections = false
player-info-forwarding-mode = "modern"
forwarding-secret-file = "forwarding.secret"
[servers]
lobby = "127.0.0.1:25565"
try = ["lobby"]
[forced-hosts]
"fixture.example" = ["lobby"]
[advanced]
fixture-unknown = 42
[query]
enabled = false
port = 25577
EOF
# Harmless disposable fixture only. Do not read/echo it through MCP or reports.
printf '%s' 'disposable-fixture-not-a-real-secret' > "$ROOT/servers/proxy/forwarding.secret"
chmod 600 "$ROOT/servers/proxy/forwarding.secret"
find "$ROOT/servers" \( -name server.json -o -name '*-players.json' \
 -o -name whitelist.json -o -name ops.json -o -name banned-ips.json \
 -o -name usercache.json -o -name preserve.yml -o -name pack.mcmeta \) \
 -type f -exec sha256sum '{}' + > "$ROOT/preserve.before"
sha256sum "$ROOT/servers/proxy/forwarding.secret" > "$ROOT/secret.before"
sha256sum "$ROOT/servers/alpha/server.properties" > "$ROOT/properties.before"
```

Optional legacy proxy: copy only disposable proxy metadata into `legacy`,
replace **both** JSON id/name with `legacy` (e.g. `sed 's/proxy/legacy/g'`), and
replace velocity.toml with this independent legacy fixture; no secret file:

```toml
bind = "0.0.0.0:25578"
motd = "Manager legacy fixture"
online_mode = false
show_max_players = 100
player_info_forwarding_mode = "modern"
forwarding-secret = "disposable-inline-fixture"
[servers.lobby]
address = "127.0.0.1:25565"
enabled = true
future-extension = "keep"
[advanced]
fixture-unknown = 42
```

Launch command for gui-tester only:

```sh
env HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/config" XDG_DATA_HOME="$ROOT/data" \
 XDG_CACHE_HOME="$ROOT/cache" SLINT_MCP_PORT=9223 SLINT_EMIT_DEBUG_INFO=1 \
 ./target/debug/mc-server-manager
```

## Offline MCP checklist

Use element IDs in ui-contract §15; booleans/counts through its 34 permanent
probes. Do not query/dump VelocityModel.secret, raw TOML or password text.
One screenshot per screen, only masked secret input; never report actual secret.

1. Alpha/Beta: two tab rows, ordinary Config and Players, no Velocity. Proxy:
   six tabs including Players/Velocity, no Config/Worlds/Mods. Check 940×620 and
   1280×820, RU and EN; tabbar, toolbar and row actions readable, scroll to lower
   controls. No clipping/offscreen buttons. Keep unrelated navigation functional.
2. Stopped Alpha Players: ready true, online count **0** despite historical log;
   whitelist/ops/bans count 1, IP bans count 2. Inputs/action cards shown, actions
   disabled. Refresh repeatedly and wait >5 seconds: no online ghosts/toasts,
   input focus/text survives, zero avatars/console requests. Proxy only online
   and command input; no kick/whitelist cards. Never start the fixture.
3. Config: edit MOTD and a quick value, observe dirty immediately and raw sync.
   Edit raw, observe quick/MOTD sync. Test `motd=\uD800`: raw/error retained and
   Save refuses to write. Dirty Reload: Cancel keeps text; Discard reloads.
   Back/tab/open-other server: Cancel retains draft; Discard navigates to the
   original target. Repeated navigation cannot retarget the open confirmation.
4. Actual Config Save using fixture values only. Read file through shell and
   compare properties.before; values change, unknown property/comment survive,
   no unrelated hash changes. For a conflict: make a dirty UI edit, then append
   `# external fixture edit` through shell to this fixture's properties, Save:
   explicit external-change error, disk unchanged, draft still dirty; Reload
   asks confirmation. Do not write a file while a save is busy.
5. MOTD code buttons `&0..f`, `l/o/n/m/k/r`: insert with a Cyrillic/emoji caret.
   Preview is explicitly **plain text**, recognizes `&`, `§`, literal `\u00A7`,
   displays `<html>` literally and never rewrites `&` into `§` on disk.
6. Native Velocity: inspect bind/MOTD/max/booleans/mode, secret masked (only
   has-secret probe). Generate: dirty true; `sha256sum -c "$ROOT/secret.before"`
   still succeeds until explicit Save. Cancel a dirty navigation, then Save:
   secret hash may change, but never print bytes. Native root keys stay hyphenated,
   servers stay strings, try/forced-host arrays and advanced/query stay present.
   Add Beta, edit address, Save; backend properties remain unchanged. Native
   enable switch disabled with hint. Removing referenced lobby must fail without
   changing disk; removing unreferenced Beta works. Optional legacy fixture:
   toggle persists enabled, quoted/Unicode key serialization stays valid,
   Generate remains draft-only and Save keeps inline style, no secret file.
7. `sha256sum -c "$ROOT/preserve.before"` must pass after intentional Config/
   Velocity changes (baseline excludes those two editable files and the secret).
   No Java PID, JAR download, remote request or user HOME mutation.

## Automated versus native coverage

Automated production chain covers disk/actions, exact fake-process stdin bytes,
vanilla and proxy list, IP bans, wrong process-session rejection, event-vs-old
snapshot, bounded/cancelled avatar batch and A→B→A, properties Unicode/invalid
raw/conflict/save-edit revision, picker completion plus directory A→B→A, native
and legacy actual saves, masked secret draft/save, candidates/add/address/toggle/
remove/references, and newer edits during Velocity Save. Pure tests cover Java
grammar/surrogates/comments, bounded JSON, parser/name/IP injection, symlinks/
hardlinks/size limits, icon IHDR/decode, native/legacy TOML preservation, secret
path/mode/conflict and injected two-file rollback. Existing decoder hostile
media tests use memory-limited subprocesses.

**Not inferred from automated checks:** live mc-heads availability, live
Minecraft/Velocity command dialect response, OS portal interaction, native
Wayland rendering, or final Nix full source build. Offline MCP and independent
review/rechecks are recorded separately above. Native
DnD unsupported; explicit chooser only. If portal cannot be driven, mark it
NOT TESTED NATIVE and do not replace production handlers with a hidden harness.
