# Stage 3: isolated GUI checkpoint recipe

Run from the repository root **only as gui-tester**. This does not use the
default XDG directory, Java, Minecraft, downloads, or existing servers. Stage 3
is not marked complete in migration-map until the GUI checkpoint and review.

## Create disposable fixtures

```bash
mkdir -p .opencode/tmp
export FIXTURE="$(mktemp -d "$PWD/.opencode/tmp/stage3-gui-XXXXXX")"
python3 - <<'PY'
import json, os
from pathlib import Path
r = Path(os.environ['FIXTURE'])
config = r / 'xdg' / 'mc-server-manager'
servers = r / 'servers'
config.mkdir(parents=True)
servers.mkdir()
java = r / 'fake-java'
java.write_text('''#!/usr/bin/env sh
emit() { printf '%s\\n' "$1"; printf '%s\\n' "$1" >> logs/latest.log; }
emit "fixture started (not Minecraft)"
while IFS= read -r line; do
    emit "echo:$line"
    case "$line" in
        stop) emit "fixture stopped"; exit 0 ;;
        burst) i=0; while [ "$i" -lt 1000 ]; do emit "burst $i"; i=$((i+1)); done ;;
    esac
done
''')
java.chmod(0o755)
settings = dict(servers_dir=str(servers), console_max_lines=8000,
               ui_scale=100, theme='dark', tray_enabled=False,
               notify_desktop=False, notify_on_start=False, notify_on_stop=False,
               notify_on_crash=False, notify_on_backup=False)
(config / 'settings.json').write_text(json.dumps(settings))
for sid, name in [('alpha', 'Alpha fixture'), ('beta', 'Beta fixture')]:
    d = servers / sid
    (d / 'logs').mkdir(parents=True)
    meta = dict(id=sid, name=name, java=21, java_path=str(java), core='vanilla',
                mc_version='fixture', jar='server.jar', min_ram=32, max_ram=64,
                created_at='2026-10-31T00:00:00Z', is_proxy=False,
                auto_start_on_boot=False, auto_restart_on_crash=False,
                auto_backup_days=0, auto_backup_keep=0, schedule=[])
    (d / 'server.json').write_text(json.dumps(meta))
    (d / 'server.jar').write_text('fixture only; not a Java archive')
    content = ''.join(f'{sid} log {i}\n' for i in range(650)) if sid == 'alpha' else '\x1b[31mПривет 🌍<--[HERE]\x1b[0m\nplayers online: hidden\n'
    (d / 'logs' / 'latest.log').write_text(content)
    (d / 'server.log').write_text('fallback root log\n')
print('Fixture:', r)
print('XDG_CONFIG_HOME:', r / 'xdg')
PY
```

## Launch (gui-tester only)

```bash
XDG_CONFIG_HOME="$FIXTURE/xdg" SLINT_BACKEND=headless SLINT_MCP_PORT=9223 \
  nix develop -c -- cargo run -p mc-server-manager --features slint/mcp \
  > "$FIXTURE/app.log" 2>&1
```

Build.rs already embeds debug info. No XKB changes required. For screenshots
use the embedded Slint MCP backend; save one for Console and one for Logs under
`.opencode/tmp/`. All UI IDs/state probes are listed in `docs/ui-contract.md` §9.

## Functional checklist

1. Two stopped cards; open Alpha → ServerScreen, Console booted (tail empty,
   booted means loaded, not Java ready). Back works. Header shows name/status.
2. Start → fake shell child. Console gets `fixture started`, status running.
3. Input `ti`: two suggestions with hints. Ctrl+Down/Up selects; Tab accepts;
   Escape hides; click `Suggest say` accepts. Up/Down navigate only successful
   sends and restore draft. Enter and Send both work; leading `/` is removed
   by the service (`/say hi` → `echo:say hi`).
4. Send `burst`; search `BURST 999` finds plain text case-insensitively. Clearing
   search restores all buffered lines. Wheel up disables following, bottom or
   Follow reenables. Clear empties console but does not alter latest.log.
5. Logs loads 600 rows from Alpha's latest.log, total is a string ≥650,
   truncated=true. While running and Logs active, new commands appear within
   the 2 s poll. Follow and resize preserve readability; Copy uses native Slint
   clipboard (paste into the command field to check).
6. Beta Logs initially has one visible line `Привет 🌍`, total `2`, not
   truncated (ANSI/caret removed, list-summary filtered). Copy matches exactly.
   Beta Console must not show Alpha live lines. Rapid A→B→A never mixes tails.
7. Stopped manual Refresh works. Rename latest.log away to test fallback;
   remove all *.log/server.log only inside this fixture to test empty logs and
   disabled Copy. Invalid UTF-8 latest.log gives an in-tab error, no toast spam.
8. Alpha Restart asks confirmation; Cancel leaves process alone. Confirm does
   stop→start. Stop gives one stopped transition marker, EOF is plain text and
   does not erase prior lines. Leave stopped for >4 s: marker is not duplicated.

Finish by stopping fixture processes and exiting the app before removing its
fixture directory. Do not use broad pkill or touch default user data.

## Automated coverage

`cargo test --workspace` includes pure console/log/race tests and the
crate-private `server_view::tests::production_bridge_headless_server_console_logs`
test. It calls production `bridge::connect`, real element/key dispatch,
controlled in-flight barriers, native Copy/paste, a local shell child, and
disposable metadata. It does not call application run()/background schedulers.
The pre-existing `tests/ui_smoke.rs` remains a separate headless test process.

Constraints: v1 console/logs are plain text (no ANSI colours); giant individual
source lines still need memory proportional to that line. Log refresh scans
the file with bounded tail memory rather than maintaining a filesystem cursor.
Settings/New/Import and other server tabs remain later-stage placeholders.

## Checkpoint result (2026-11-01)

- Full functional MCP checklist: 8/8 passed with disposable, isolated fixtures.
- After fixing suggestion caret placement and duplicate EOF, the targeted MCP
  recheck passed: Tab/click acceptance followed by typing appends at the end;
  stopping the fixture child leaves one EOF and one stopped marker, with earlier
  output preserved. The output stayed unchanged for a further five seconds.
- Final automated checks: fmt, clippy (`-D warnings`), 44 library tests and
  1 integration test passed. MCP-enabled build passed.
- Review: no blockers or major findings. Full log-file scanning per refresh is
  a known non-blocking performance trade-off. History Up/Down caret placement
  remains unchanged; the suggestion-accept paths are fixed. EOF is emitted when
  stdout closes, not a guarantee that stderr has also finished.
- Ctrl-modified keys, clipboard round-trip and resize are covered by automated
  tests rather than MCP, whose input/window tools could not exercise them.
- Screenshots (ignored runtime artifacts): `.opencode/tmp/stage3-console-fixed.png`
  and `.opencode/tmp/stage3-logs.png`. Final check log:
  `.opencode/tmp/stage3-final-check.log`.
- Fixture children/application stopped and disposable fixture directories removed;
  default user settings, servers and windows were not touched.
