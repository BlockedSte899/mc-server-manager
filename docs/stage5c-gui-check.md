# Stage5c — Mods / Plugins: isolated checkpoint recipe

Final independent gate **PASS:114 lib +6 integration**, fmt/clippy `-D warnings`,
MCP-feature build and `git diff --check`. Offline Slint MCP checkpoint and review
also **PASS**, including both review fixes and their rechecks. MCP ran with
`SLINT_BACKEND=headless`, not native Wayland. **No live Modrinth/CurseForge or
system portal interaction is claimed.** Final Nix source snapshot build also
**PASS**; stage 5c is complete, without a commit.
Preserve all stage3/4/5a/5b modified/untracked files and user agent model settings.
Read-only review baseline: `.opencode/tmp/stage5c-baseline/source.tar`, never restore.

## Disposable fixtures (shell + Node, no Python/Java/network)

Build with ordinary HOME, then launch **only** with the fresh printed fixture
HOME/XDG. Preserve session DBus/XDG_RUNTIME_DIR/Wayland. Do not start a server:
`never-run.jar` is intentionally absent. No OS autostart requested.

```sh
nix develop -c -- cargo build --features slint/mcp
ROOT=$(mktemp -d "$PWD/.opencode/tmp/stage5c-gui.XXXXXX")
export ROOT
printf 'Fixture root: %s\n' "$ROOT"
mkdir -p "$ROOT/home" "$ROOT/config/mc-server-manager" "$ROOT/data" \
 "$ROOT/cache" "$ROOT/servers" "$ROOT/uploads"
cat > "$ROOT/config/mc-server-manager/settings.json" <<EOF
{"servers_dir":"$ROOT/servers","lang":"en","theme":"dark","ui_scale":100,
 "tray_enabled":false,"notify_desktop":false,"notify_on_start":false,
 "notify_on_stop":false,"notify_on_crash":false,"notify_on_backup":false}
EOF
node <<'JS'
const fs=require('node:fs'), path=require('node:path');
const root=process.env.ROOT;
// Minimal valid Stored ZIP/JAR writer. No zip executable, downloaded code or
// generated giant decompression bomb. JAR fixtures contain no executable class.
function crc(bytes) { let n=0xffffffff; for(const b of bytes){n^=b;for(let k=0;k<8;k++)n=(n>>>1)^((n&1)?0xedb88320:0);}return (n^0xffffffff)>>>0; }
function zip(file,entries) {
 let off=0,local=[],central=[];
 for(const [name,value] of entries) {
  const n=Buffer.from(name),b=Buffer.isBuffer(value)?value:Buffer.from(value),c=crc(b);
  const h=Buffer.alloc(30);h.writeUInt32LE(0x04034b50);h.writeUInt16LE(20,4);h.writeUInt32LE(c,14);h.writeUInt32LE(b.length,18);h.writeUInt32LE(b.length,22);h.writeUInt16LE(n.length,26);
  const d=Buffer.alloc(46);d.writeUInt32LE(0x02014b50);d.writeUInt16LE(20,4);d.writeUInt16LE(20,6);d.writeUInt32LE(c,16);d.writeUInt32LE(b.length,20);d.writeUInt32LE(b.length,24);d.writeUInt16LE(n.length,28);d.writeUInt32LE(off,42);
  local.push(h,n,b);central.push(d,n);off+=h.length+n.length+b.length;
 }
 const cd=Buffer.concat(central),end=Buffer.alloc(22);end.writeUInt32LE(0x06054b50);end.writeUInt16LE(entries.length,8);end.writeUInt16LE(entries.length,10);end.writeUInt32LE(cd.length,12);end.writeUInt32LE(off,16);
 fs.writeFileSync(file,Buffer.concat([...local,cd,end]));
}
// Generated public fixture: valid 1x1 transparent RGBA PNG, no media requests.
function chunk(type,data) {const t=Buffer.from(type),out=Buffer.alloc(12+data.length);out.writeUInt32BE(data.length);t.copy(out,4);data.copy(out,8);out.writeUInt32BE(crc(Buffer.concat([t,data])),8+data.length);return out;}
const ihdr=Buffer.alloc(13);ihdr.writeUInt32BE(1);ihdr.writeUInt32BE(1,4);ihdr[8]=8;ihdr[9]=6;
const icon=Buffer.concat([Buffer.from([137,80,78,71,13,10,26,10]),chunk('IHDR',ihdr),chunk('IDAT',require('node:zlib').deflateSync(Buffer.from([0,0,0,0,0]))),chunk('IEND',Buffer.alloc(0))]);
for(const [id,core] of [['alpha','fabric'],['beta','paper'],['plain','vanilla'],['proxy','velocity']]) {
 const dir=path.join(root,'servers',id);fs.mkdirSync(dir,{recursive:true});
 fs.writeFileSync(path.join(dir,'server.json'),JSON.stringify({id,name:`Fixture ${id}`,core,java:21,mc_version:'1.21.1',jar:'never-run.jar',min_ram:512,max_ram:1024,is_proxy:core==='velocity',created_at:'2026-11-02T00:00:00Z',auto_start_on_boot:false,auto_restart_on_crash:false,auto_backup_days:0,auto_backup_keep:0,schedule:[]}));
 fs.writeFileSync(path.join(dir,'server.properties'),'level-name=world\n');
 fs.mkdirSync(path.join(dir,'world','datapacks','preserve-pack'),{recursive:true});
 fs.writeFileSync(path.join(dir,'world','datapacks','preserve-pack','pack.mcmeta'),'{"pack":{"pack_format":48,"description":"DO NOT MODIFY"}}\n');
 if(!['alpha','beta'].includes(id))continue;
 const folder=core==='paper'?'plugins':'mods';fs.mkdirSync(path.join(dir,folder));
 zip(path.join(dir,folder,'icon-fixture.jar'),[['fabric.mod.json','{"id":"isolated","version":"1","icon":{"128":"icon.png"}}'],['icon.png',icon]]);
 zip(path.join(dir,folder,'no-icon.jar.disabled'),[['META-INF/MANIFEST.MF','Manifest-Version: 1.0\n']]);
 fs.writeFileSync(path.join(dir,folder,'config.yml'),'unrelated config MUST stay\n');
}
zip(path.join(root,'uploads','local.jar'),[['fabric.mod.json','{"icon":"icon.png"}'],['icon.png',icon]]);
zip(path.join(root,'uploads','artifact.zip'),[['not-a-world.txt','Copy this ZIP unchanged. Do not extract.']]);
fs.writeFileSync(path.join(root,'uploads','bad.jar'),'not a ZIP');
fs.writeFileSync(path.join(root,'uploads','icon.png'),icon);
JS
find "$ROOT/servers" -path '*/world/*' -type f -exec sha256sum '{}' + > "$ROOT/datapacks.before"
env HOME="$ROOT/home" XDG_CONFIG_HOME="$ROOT/config" XDG_DATA_HOME="$ROOT/data" \
 XDG_CACHE_HOME="$ROOT/cache" SLINT_MCP_PORT=9223 SLINT_EMIT_DEBUG_INFO=1 \
 ./target/debug/mc-server-manager
```

GUI only gui-tester launches. MCP endpoint `/mcp`, existing stable IDs and
`AppWindow::probe-mods-*` in ui-contract§14. `SLINT_BACKEND=headless` is a valid
functional fallback but **not** native Wayland/portal smoke. Fixture files only;
never user HOME/config/server data. Keep own PID/root and clean only those.

## Offline MCP checklist (no Internet; distinguish headless from Wayland)

1. Alpha→Mods: label Mods, folder `mods`, MC1.21.1, installed2, ready=true,
   loading/refreshing false after settle. Icon and placeholder initial visible.
   Beta→Plugins: label Plugins, folder `plugins`, own files2. Plain/proxy have no
   Mods tab (no new proxy feature). Back→Alpha correctly reset query/default MC.
2. Wait >8s active/visible: list stays accurate, no focus/model reset or loading
   spam. Switch Console/Files/Worlds/Launch and ensure old navigation/drafts work;
   Files dirty editor still guards selecting Mods/Back (save/discard fixture only).
3. Toggle `icon-fixture.jar` off/on: exactly `.jar`↔`.jar.disabled`, bytes unchanged.
   Confirm source file disappeared, other server unchanged, `config.yml` preserved.
   Set up collision **only in fixture root** by copying the JAR to the disabled
   name, retry toggle: explicit error, both byte-identical, no overwrite. Optional
   dangling-link destination fixture: must reject, never follow. Remove only the
   collision fixture afterwards.
4. Delete exact disabled target: `ModDeleteDialog::cancel` first, no byte/path
   change. Request again, `confirm` removes **only that filename**, never config,
   dirs, unrelated enabled variant or the other server. Probe target exact suffix.
5. Local file: portal if available, choose `$ROOT/uploads/local.jar` then repeat
   while existing local.jar remains: `local (1).jar`, no overwrite. Choose ZIP:
   `artifact.zip` copied byte-identically, displayed row; no not-a-world.txt
   extraction. Invalid bad.jar must report error and not publish. Portal cancel
   leaves files unchanged. If MCP cannot drive OS portal, mark **NOT TESTED
   NATIVE**; production picker/late-cancellation path is automated, don't invent
   a successful picker interaction or replace handlers with test-only code.
6. Empty/whitespace query disables search. Enter on blank no request. Enter
   `fixture` on **CF** button with the fixture missing key: local localized Settings
   hint, count0/searching=false/no HTTP. Clear resets errors/results/gallery.
   **Do not trigger MR search or Update** in native offline recipe (they use real
   APIs, no hidden fixture backend). No Settings key value in logs/probes/screenshots.
7. RU/EN themes, long fixture filename,940×620 and1280×820. Row names elide;
   full accessible action target survives, visible verbs short. Check actual text
   bounds and no overlap, not only button rectangles. One screenshot per screen
   at checkpoint: Mods/Plugins as needed, not per click.
8. After CRUD, prove datapacks unchanged:
   `sha256sum --check "$ROOT/datapacks.before"`. Never Start/Restart/real Java.
   Stop only own app PID and remove only the newly-created fixture root.

## Honest coverage split / external seams

| Scenario | Automated production headless | Offline MCP checkpoint (headless) |
|---|---|---|
| Mods/Plugins routing, lists, icon/placeholder, refresh, toggle/delete confirm | yes | PASS, checklist1–4 |
| local portal selection/cancel/stale A→B→A/epoch | injected external chooser, real FS | **not tested** through system portal |
| MR/CF search, Enter source selection, gallery≤6/collapse/empty, stale gallery/icon/query | injected external catalog/media, real controller/models | **not tested** without live network |
| install, client-only recheck, disabled hash-update, unknown-hash error | fake catalog + **production loopback HTTP download**, real SHA1/staging/ZIP/publish | **not tested** live |
| partial/status/bad checksum/collision/old-unlink rollback/external file conflict | pure service production tests | no real downloads |
| CF missing key | no backend call assertion | yes, safe offline |
| CF403/malformed/8MiB/redirect credential trap | loopback HTTP API tests | not live |
| hostile ZIP64/icon and existing SVG protections | limited-memory children + real readers | don't open hostile native fixture |

No dev-only fixture binary/example/env backend swap was added. External seams
are `mods_view::ModsDependencies` (Catalog, pick, fetch, image, before_work,
after_list snapshot barrier) and
`bridge::connect_with_mods_dependencies`, crate-private, used by unified
`mods_view::tests::checks` after Worlds and before final completion marker.
For deterministic repeat:

```sh
nix develop -c -- cargo test --lib server_view::tests::production_bridge_headless_server_console_logs -- --nocapture
nix develop -c -- cargo test --test mods_ui
nix develop -c -- cargo test --lib services::server::mods::tests
```

## Safety / intentional legacy differences

Update identifies installed SHA1 via official hash-update endpoint, **never
filename fuzzy search**. 404 unknown leaves original. Explicit MC override is
search/install-only; update uses actual server MC. Require matching SHA1/size and
valid complete JAR before atomic commit, preserve disabled state. CF catalog
only (as old cards); source ZIP copied, not world/modpack extraction. One preview
expanded at a time keeps total decoded memory bounded; no auto dependencies.
Mutations while running retain old allowed policy, but open JAR locks can fail;
no automatic reload, restart needed. Toggle requires filesystem hard links;
unsupported filesystems fail safely with no overwrite. Not a sandbox against
hostile external path swaps. Pending cancellation cannot undo an already
committed atomic transaction. Exact limits: ui-contract§14.

Final independent gate: `.opencode/tmp/stage5c-final-check.log`;
production/geometry diagnostics: `.opencode/tmp/stage5c-production.log` /
`stage5c-ui.log`. Nix source snapshot build log:
`.opencode/tmp/stage5c-nix-build.log` — **PASS**, successful background command
completion received. The snapshot includes the final source and review fixes;
only documentation/tracker updates followed it.
The final gate retained all98 baseline lib tests plus16 new service/security
tests and extended the existing unified controller chain; integration5→6.
An earlier parallel run hit the existing fake-Java `ETXTBSY` fixture race in
`forge_installer_emits_server_scoped_stage`; isolated repeat and final full gate
passed without changing that unrelated test/installer.

## Stage 5c review fixes — deterministic automated coverage

Two minor controller races fixed without changing the Slint interface.
`mods_view::tests::review_regressions` extends the
existing production-controller testing-backend chain, with its 8 s poll stopped:

- Held real old/fresh listing snapshots across committed toggle/delete and a
  collision failure: stale-only rows never apply, immediate retry matches disk,
  unchanged VecModel/query focus survives. Failed reads retain last-good rows,
  stale errors cannot replace a successful delete; old-server results cannot
  reset the current server's model or refreshing admission.
- Slow injected trusted 1×1 media (no Internet): 20 completed listing refreshes
  retain one icon batch and three HTTP futures, not 20 batches/queues. New query
  cancels all three old futures and starts its current image without releasing
  the fake old replies; a reused project key cannot receive the old image.
  Cache hit adds zero requests; 40 identical URLs share one failed request and
  one refresh-triggered retry. Error/explicit cancel/server switch release batch admission
  and all media permits; remote VecModel/order and field focus stay stable.

Gate log for these fixes: `.opencode/tmp/stage5c-review-fixes.log` (fmt, workspace
clippy/tests and MCP-feature build), independently repeated in the final gate.
Read-only review found no BLOCKER/MAJOR; both MINOR findings are resolved.
The reviewer independently reran production regressions with polling disabled:
`.opencode/tmp/review5c-minor-recheck.log` — PASS.
Accepted limits remain CF catalog-only, filesystem hard-link toggle requirement,
one gallery, no claimed native portal or live-network coverage.

## Completed offline MCP checkpoint

- Routing: Alpha Fabric → Mods/`mods`, Beta Paper → Plugins/`plugins`, two initial
  artifacts each. Vanilla/proxy have no Mods tab; returning resets query/default MC.
- Toggle off/on preserves SHA-256; a colliding destination fails without overwrite.
  Delete Cancel changes nothing; Confirm removes only the exact `.disabled` target.
- Blank search is disabled; missing CF key produces a localized Settings hint
  without HTTP. Clear resets search state. Dirty-editor navigation remains guarded.
- Actual RU/EN labels and theme preview/discard passed. Long row names elide while
  accessible actions retain full names. At 1280×820 controls do not overlap.
  RU/EN geometry at both 940×620 and 1280×820 is covered by `tests/mods_ui.rs`;
  a final targeted repeat passed (`.opencode/tmp/stage5c-toolbar-recheck.log`).
  The RU screenshot's search placeholder is intentionally elided; the Clear button
  is fully visible, not clipped. No toolbar layout fix was needed.
- After review fixes, a fresh-fixture MCP recheck confirmed immediate toggle/delete
  results and no deleted-row resurrection after manual refresh and the >8 s poll.
  Query `keep → keepz` succeeds without refocusing; both key events are Accepted,
  toast count remains zero and error empty. Beta/configs/metadata/datapacks retain
  their hashes. Testers stopped only their own app processes/fixtures.

Evidence under `.opencode/tmp/`: `stage5c-results.json`,
`stage5c-results-rest.json`, `stage5c-fixed-results.json`;
screenshots `stage5c-mods-ru.png`, `stage5c-plugins-ru.png`,
`stage5c-confirm.png`. Initial harness errors in the rest-results file are marked
SUPERSEDED; corrected retries contain the successful evidence.
Portal/live catalog/install/update and slow remote-icon concurrency were not
exercised via MCP; the production-controller/loopback coverage above is separate.

```sh
nix develop -c -- bash -c 'set -euo pipefail; cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo build --features slint/mcp' > .opencode/tmp/stage5c-check.log 2>&1
git diff --check
```
