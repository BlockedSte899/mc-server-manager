# ZincMC rebrand: compatibility and checkpoint

**Historical2026-11-26/28 stage. Superseded for current display/defaults/artwork
and canonical executable by [BrassMC rebrand](brassmc-rebrand.md).**
Prior compatibility, review evidence and paths below are retained as history;
current name is BrassMC, canonical brassmc, approved improved Brass A, new theme
Kanagawa Paper. No prior native visual result is carried forward to new pixels.

**Current repository:** [`BlockedSte899/BrassMC`](https://github.com/BlockedSte899/BrassMC),
following the owner's later GitHub rename. Nix repository references and CI
guards now use that name. Cachix remains `mc-server-manager` with the same key;
the rename changes no compatibility/data identity.

Historical repository: `BlockedSte899/mc-server-manager` (2026-11-26/28 checkpoint only).

IMPLEMENTER = builder. Display name is **ZincMC** in EN and RU. Approved artwork
is concept A; see `app/icons/README.md`. User core SVGs were integrated only
after the branding assets; `app/ui/brands/cores/README.md` records the licensing
gap. No input `icons/` file was changed or removed.

## Deliberately stable identifiers

| Surface | Preserved identity / reason |
|---|---|
| Canonical binary / Cargo default-run | **`zincmc`**. Legacy `mc-server-manager` is an adjacent-only launcher, not a second UI implementation. Unix exec preserves PID/signals; Windows waits and forwards exit status. Cargo package/gettext domain and library `mc_server_manager_lib` remain internal build identities |
| App ID / StartupWMClass | `dev.mcsm.manager`; existing launcher/task grouping and MSI identity |
| Linux package / desktop / icon | **`zincmc`**, `zincmc.desktop`, `zincmc.png`; legacy executable + NoDisplay desktop alias preserve old entry points; NoDisplay `dev.mcsm.manager.desktop` matches the unchanged window app ID without another menu entry |
| Config/default servers | `<config_dir>/mc-server-manager/settings.json` and `servers/`; no migration, discovery or writing a new competing namespace |
| Linux autostart / Windows Run | `autostart/mc-server-manager.desktop`, `MCServerManager`; avoids duplicate login launch; new desktop contents say ZincMC |
| NSIS uninstall and manufacturer keys | `…Uninstall\MC Server Manager`, `Software\<manufacturer>\MC Server Manager`; exact old/new DisplayName accepted, same validated binary/path guard |
| MSI | Canonical `zincmc.exe` is included. **Only the configured main launcher** remains `mc-server-manager.exe`: pinned cargo-packager0.11.8 hardcodes UpgradeCode `ff3152c9-c959-5081-ab91-c1502f03742c` from that name. Changing it without a verified custom WiX template silently starts a new upgrade family. Identifier/publisher stay unchanged; native upgrade still unverified |
| Translation catalog | `mc-server-manager.po`; compiled domain filename, strings/header now ZincMC |
| Backup/export/import | all `mcsm*` JSON keys, archive layouts, markers, directories and integrity formats |
| HTTP user agents / environment vars | existing integration identifiers; no API identity reset |
| GitHub / Nix / Cachix | At this historical checkpoint, GitHub/Nix used the historical repository above and the existing cache/key. The later GitHub rename is noted above; Cachix service/key remain unchanged |
| Release filenames | canonical **`zincmc_*`** / `zincmc-*`; collector normalizes the pinned Windows tool's legacy-generated filename, checks collisions before writing, retains only an explicit deprecated stable AppImage alias |

NSIS pins registry keys separately from current display branding and scans MSI
DisplayName for exact legacy/current name plus existing publisher. Guard still
requires validated `uninstall.exe`, its non-root absolute parent and the actual
legacy binary before invocation. No recursive deletion, settings migration or
foreign-key merge was introduced. The isolated Windows harness includes legacy
and current display-name cases; it must run on Windows, not the real machine's
application keys. Two independently existing data directories remain untouched:
the legacy namespace is still authoritative; a hypothetical ZincMC directory is
neither silently imported nor overwritten.

No native executable resource tool/dependency was introduced: window icon comes
from Slint's `Window.icon`, installers/launchers from configured ICO/PNGs.
Windows installs an additional `icon.ico` resource; NSIS Apps DisplayIcon and
both shortcuts explicitly use it (MSI also receives the configured icon).
Windows Explorer's raw executable icon and Windows/macOS delivery still require native
verification. ICNS is prepared, not a new macOS package/support promise.

### Review-fix constraints and Linux package transition

`nsis.installerIcon` is explicitly set and resolved to an absolute path by the
real config generator, independently of generic `icons`. Generated JSON is
schema-tested offline; this is **not** a native Windows installer execution.

**Legacy shortcut cleanup is deferred, not claimed fixed by deleting names.**
No supported local shortcut target/reparse-point verifier is available. An old
`MC Server Manager.lnk` may be foreign, relocated or point somewhere unsafe.
It is retained; the legacy launcher keeps legitimate adjacent old targets
functional when the old target names this same installation. Absolute links to
retired/moved installations (including immutable old Nix store paths) are not
silently redirected. Safe cleanup requires independently verified exact target ownership
and native isolated tests, and must preserve foreign/ambiguous links. NSIS
refuses maintenance while canonical `zincmc.exe` is running instead of adding a
name-based kill for it. Native execution of this guard remains unverified.

**Raw PE icon/version integration is BLOCKED, not merely visually unverified.**
The offline devShell/store probe found no rc/llvm-rc/windres/lld-link tool.
No unverified resource writer, dependency, tool download or cross-platform build
change was introduced. ICO payload/Window.icon/NSIS installerIcon do not embed
PE RT_ICON/RT_GROUP_ICON/RT_VERSION. A supported Windows SDK/resource compiler
and a native integration checkpoint are still required before release.

Linux DEB/RPM use `zincmc`, provide the old package name and replace/obsolete
only legacy releases through2.0.0, without maintainer scripts or data migration.
Pinned packager lacks Debian relationship fields, so `deb-transition.py`
rewrites only its generated control.tar.gz into a **new exclusive** output,
preserving the original package and data.tar.gz bytes. Synthetic tests verify
this real transformation; native apt/dnf upgrade execution is not claimed.
Nix exposes `zincmc` and retains the `mc-server-manager` attribute as an alias.

The inspected cached `wix.rs` SHA256 is
`ccfe542f08b7c1cc77a76b706c922d780ab5962858c8e0e45057ccb7ebbf5fc2`
(lines489–505); no upstream file was downloaded during this task.

## Safe GUI checkpoint — gui-tester only

Use the **gallery**, never production `run()`: it loads synthetic in-memory
models, no settings, servers, scheduler, Java, network or native chooser.
Build offline with the existing devShell; launch only in the tester session:

```sh
nix develop --offline -c cargo build --offline --locked --example ui_gallery --features slint/mcp
# tester chooses a free owned MCP port, tracks only its PID
SLINT_MCP_PORT=<owned-port> nix develop --offline -c target/debug/examples/ui_gallery PRESET LANG THEME SIZE
```

`normal` = **1280×820**, `small` = **940×620**. Exact matrix (every row in
both sizes; no scale override beyond 100%):

| Preset | LANG/THEME | Expected |
|---|---|---|
| `servers-empty` | en/dark, ru/light | ZincMC native title/icon, 32px transparent A logo, translated logo a11y, empty actions remain reachable |
| `servers-reference` | en/light, ru/dark | branded header, existing card/grid/control bounds unchanged |
| `wizard` | en/dark, ru/light | open core dropdown, inspect all ten entries/scroll; select each ID and inspect 16px glyph and unchanged labels |
| `wizard-loader`, `wizard-velocity` | ru/dark, en/light | Fabric and Velocity selection; no loading/request action |
| `dashboard-header-loader`, `dashboard-header-proxy`, `dashboard-header-vanilla`, `dashboard-header-running` | en/dark, ru/light | Fabric/Velocity/Vanilla/Bukkit 14px badge; title stable, theme ink visible |

The wizard gallery's select callback only edits in-memory models. For every core
(`vanilla,fabric,paper,purpur,spigot,bukkit,forge,neoforge,quilt,velocity`) check
mapping against source artwork, contain geometry and contrast, especially fine
Fabric/Forge details and Vanilla's mask. Never press Load versions/Choose/Install
against production. Gallery-only demo may simulate lookups without external IO.

Observable state: `AppWindow::probe-app-name` = ZincMC, root `get_app_name()`;
`ServersScreen::brand-logo` label = `ZincMC logo` / `Логотип ZincMC`;
existing `WizardCombo::core-glyph|option-glyph` and
`ServerScreen::badge-icon|badge-label`. Existing properties/callbacks/IDs remain.
Slint 1.18.1 has no property `@testable`; no unsupported attribute added.

Gallery has **no native tray**. A separate tray checkpoint is optional/NOT RUN:
use only an approved private DBus/SNI fixture or separately authorized isolated
desktop; never launch production just for tray. Check title/menu ZincMC and
transparent edges over light/dark panels; Windows/macOS separate native coverage.
Headless byte/alpha/render tests are not panel, visual or native-platform PASS.

### Narrow Purpur follow-up checkpoint

The tester observed faint Purpur in
`.opencode/tmp/zinc-gui-restart/wizard-en-dark-normal.png` and
`wizard-ru-light-small.png`; these input screenshots were actually viewed by
the implementer. The original1.8-unit stroke is subpixel at14–16px. Only Purpur
uses a separately hashed derivative with6.0-unit stroke and identical12 tile
paths/viewBox/transforms. Originals/root icons/ and all other cores stay intact.

Use `wizard-purpur` (open core dropdown, also inspect selected16px glyph) and
`dashboard-header-purpur` (14px badge), each with these exact combinations:

| LANG | THEME | SIZE |
|---|---|---|
| en | dark | normal1280×820 |
| ru | light | small940×620 |
| en | light | normal1280×820 |
| ru | dark | small940×620 |

Check the tiled cube is recognizable/not a pale mesh or filled blob, selected/
hovered popup appearance, actual14px badge on its accent-tinted fill, and that
neighboring marks/labels/layout remain unchanged. Existing element IDs remain
`WizardCombo::core-glyph|option-glyph` and `ServerScreen::badge-icon|badge-label`.
Optional headless raw asset proof has dark/light rows and original14/adapted14/
original16/adapted16 columns, each actual-size plus4× nearest. It is NOT a GUI
capture and cannot establish native visual PASS.

### Core popup state-only repeat

The tester's `zinc-purpur-gui-repeat` dark1280 and light940 hover captures were
actually viewed: selected Paper and hovered Purpur had the same fill. The Core
popup now distinguishes committed selection with an accent-tinted row plus a
right-side check; unselected hover gets a neutral tint/no check. The selection
check and checked semantics follow only current-value, not pointer or keyboard
highlight. No original/core assets or other screens changed.

Narrow GUI repeat: gallery `wizard` (Paper initially selected), in
en/dark/normal1280×820, ru/light/small940×620, en/light/normal1280×820 and
ru/dark/small940×620. Open Core, hover Purpur then Paper: exactly one selection
check, clearly different selected/hover-only fills, unchanged16px icons/labels.
Choose Purpur, reopen, verify one check moves to Purpur; Escape, Home/Down and
Enter retain the existing authoritative selection/focus behavior. Check mark
must not collide with text or scrollbar; no lookup/chooser/install is needed.
This repeat does not require dashboard/other-screen changes or a tray launch.
Actual post-fix native visual remains NOT VERIFIED until the independent tester.

### Core popup window-edge repeat

Actually viewed failure input:
`.opencode/tmp/zinc-popup-final-rerun/wizard-purpur-ru-light-small-popup-hover.png`
(940×620): the open Core popup reaches the window bottom and clips its last
visible row. Core popup placement now uses the form's visible scrollport bounds,
chooses below/above the live anchor and budgets whole 32px rows with an edge
gap/inset. The inner ScrollView retains all ten cores and clips at its own
viewport, so reducing the visible height does not remove the final entries.
The production minimum and all existing preset/element/test names are retained.

Separate small GUI handoff (do not launch as part of implementation):

- Gallery `wizard`, RU/light/940×620 and EN/dark/1280×820; also swap theme.
- Open Core at its initial position, then after expanding custom version input
  and after scrolling the form to move Core near the scrollport top/middle.
  The popup should open on the available side, stay inset from the window and
  never lose its bottom edge/row to window clipping.
- Wheel to the end: `forge` and `neoforge` must each be fully visible/reachable;
  choose neoforge, reopen, verify its check/checked state. Wheel back to velocity.
  All ten entries remain; selected Paper versus hovered Purpur stays distinct.
- Resize with the popup open between 1280×820, 940×620 and a different height
  such as 940×740; repeat bottom reachability. Test Escape/Home/End/Down/Enter,
  focus, scrollbar/check spacing and unchanged icons.

No catalog/chooser/server/clipboard operation, dashboard or other-screen
expansion is needed. Post-fix native capture/visual remains NOT RUN /
NOT VERIFIED until this independent check.
