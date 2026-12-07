# BrassMC — compatibility and safe checkpoint (2026-11-29)

IMPLEMENTER=builder. User explicitly confirmed **ZincMC → BrassMC**, despite the
known unrelated GitHub organization with the same name, and chose improved
Brass ingot **A**. This is not a trademark/name-clearance claim. No external
account/repository/cache was created or renamed **during that checkpoint**.
Previous stage/evidence stays
in [zincmc-rebrand.md](zincmc-rebrand.md).

## Current repository — later follow-up

The owner has since renamed the GitHub repository to
[`BlockedSte899/BrassMC`](https://github.com/BlockedSte899/BrassMC).
Current Cargo/packaging metadata, Nix instructions and CI repository guards use
that identity. The existing Cachix service remains `mc-server-manager`, with
the same public key; publisher `BlockedSte899` is unchanged. The GitHub rename
does not change binaries, app ID, file/data paths or installer identities.
This link-only follow-up does not publish assets, run hosted CI or verify cache
availability.

Historical repository: `BlockedSte899/mc-server-manager` (2026-11-29 checkpoint only).

## Active surfaces and stable compatibility

- Display EN/RU: **BrassMC**; window/header/a11y, tray title/open item/tooltip,
  test notification/app name, fonts preview/restart hint, new startup contents,
  backup display summary and packaging/docs/CI artifact names.
- Canonical executable/default-run: **brassmc**. Both **zincmc** and
  **mc-server-manager** are adjacent-only launchers, never PATH lookup or shell
  argument interpolation. Unix exec preserves PID/signals; Windows waits and
  forwards exit status. They do not load settings or run another UI.
- Linux package/desktop/icon: **brassmc**. Old desktop aliases are NoDisplay;
  dev.mcsm.manager.desktop remains NoDisplay for the unchanged app ID. Nix
  exposes brassmc and keeps zincmc/mc-server-manager attributes. RPM/DEB provide
  both old package names and replace/obsolete only versions≤2.0.0. No scripts
  migrate settings or run installed launchers.
- Release names brassmc_* / brassmc-*; pinned Windows filename normalization
  keeps its legacy main binary. Deprecated stable AppImage aliases zincmc and
  mc-server-manager remain explicit. Collector refuses collisions/existing output.
- **Unchanged**: Cargo package/gettext domain mc-server-manager, library
  mc_server_manager_lib, app ID/StartupWMClass dev.mcsm.manager, config/default
  servers namespace mc-server-manager, autostart filename and Windows Run value
  MCServerManager, NSIS uninstall/manufacturer registry paths, backup/archive/
  export/import JSON keys/layouts, existing environment identifiers/user agents.
- **Unchanged MSI main launcher** mc-server-manager.exe preserves pinned
  cargo-packager0.11.8 UpgradeCode ff3152c9-c959-5081-ab91-c1502f03742c. Included
  brassmc.exe is the real UI; zincmc.exe is also packaged. NSIS accepts only the
  exact legacy MC Server Manager, intermediate ZincMC or current BrassMC display
  name under the same validated path/binary/publisher ownership guard. No broad
  key search/deletion or foreign shortcut cleanup. Canonical and intermediate
  running processes cause maintenance refusal, not a new name-based kill.
- The original checkpoint kept the then-current GitHub repository, Cachix
  cache/key and publisher unchanged. The later GitHub rename is recorded above;
  cache/key and publisher still remain unchanged.
  Existing competing data directories are neither imported nor overwritten.
  Paths in old absolute shortcuts to retired installations cannot be redirected
  safely; target-verifiable shortcut cleanup remains deferred.

## Theme preferences

**New instances use Kanagawa Paper** (`kanagawa-paper`), as do disconnected
Theme/SettingsModel defaults and gallery CLI default. Kanagawa is the first
swatch; Zinc remains selectable with its old ID/colors. Palette IDs/order used
by persistence, custom colors, hidden Midnight and unknown-ID→Dark fallback are
unchanged. A separate derived Paper control-outline token #92968f supplies≥3:1
against its four surfaces; it changes no saved palette color/schema.

Explicit saved choices are **never overwritten**. The prior serde missing-theme
compatibility explicitly meant Dark, so legacy files without the field still
use Dark, not a silent migration. To opt in: Settings → Interface → Kanagawa
Paper → Save (Настройки → Интерфейс → Kanagawa Paper → Сохранить).
No real settings file was opened or changed for this task. UI/font choices and
unknown settings fields survive normal persistence.

## Approved pixels and platform limits

Canonical `app/icons/approved-brass-a.png` is an exact copy of selected A,
SHA25613886ec3650977e4d565c1d7ed565d295a48211f13c7fe3bb4b7c9f103ed4d90.
See [asset manifest/provenance](../app/icons/README.md). All author `icons/`
originals and previous approved inputs stay unchanged. Generator is offline,
stdlib-only, with pinned source; exact pixel SVG, RGBA PNGs, ICO/ICNS and
tray.argb preserve transparency. Tray64px retains56×56 occupied bounds.
No white tile, new outline or shadow is added. Tests compare decoded containers,
source identity, alpha, integer/fractional scaling and actual shared controls.

**Raw Windows EXE icon/version embedding remains BLOCKED**: the existing offline
toolchain lacks a supported resource compiler. Window.icon, installed ICO,
installerIcon and shortcut icons are not RT_ICON/RT_GROUP_ICON/RT_VERSION inside
the PE. Native Windows/macOS/desktop package upgrade/appearance is NOT VERIFIED.
ICNS is prepared, not a new macOS support promise.

Previously agreed Windows CI work was deferred until a commit; this local task
does not run hosted CI or perform that commit/push. CI definitions/harness remain
source-only until separately authorized and run. Native guard harness adds an
intermediate-name case but is NOT RUN here.

## GUI handoff — gui-tester only

Use synthetic `ui_gallery`, never production run(). It seeds in-memory models;
no production controllers/settings/server/runtime/scheduler/Java/network/picker/
OS clipboard are connected. Do not launch installed app to inspect tray.

```sh
nix develop --offline -c cargo build --locked --offline --example ui_gallery --features slint/mcp
# Tester chooses/owns a free MCP port and tracks only its PID:
SLINT_MCP_PORT=<owned-port> nix develop --offline -c target/debug/examples/ui_gallery PRESET LANG THEME SIZE
```

Both **normal1280×820** and **small940×620**, EN/RU,100% scale:

| Presets | Themes | Check |
|---|---|---|
| servers-empty, servers-reference | kanagawa-paper, light, dark | BrassMC native title/icon/probe; transparent40px contain pixel logo, compact wordmark, no overlap with Servers/actions/cards |
| settings-interface, settings-general, settings-fonts | kanagawa-paper; Zinc/light regression | Paper first and selected, Zinc selectable; preview/restart translations; text/focus/hover/disabled/selected outline and unchanged density |
| wizard, wizard-purpur | kanagawa-paper; light/dark | ten unchanged core marks,16px; selected vs hover check; popup fully inset at940×620, scroll to Forge/NeoForge, Escape/Home/End/Enter |
| dashboard-header-running, dashboard-header-purpur | kanagawa-paper | unchanged14px core badge, stable header/title/actions |
| core-change, core-change-uncertain, launch | kanagawa-paper, light, dark | Paper dashboard identity and modal source agree; UNCERTAIN text/actions retain semantics; no actual apply/runtime action |

Gallery “confirm” is presentation-only; no real core/MC/loader operation is
authorized. Check controls normal/hover/focus/pressed/disabled; RU long strings,
scroll/reachability in both sizes. Saved custom/light/dark/Zinc must remain
unchanged except the new explicit Paper-derived outline.

Observable unchanged IDs: AppWindow::probe-app-name/theme-id/settings-language;
get_app_name() = BrassMC; ServersScreen::brand-logo a11y BrassMC logo /
Логотип BrassMC, brand-name; SettingsScreen::theme-kanagawa/theme-zinc; existing
core/window/UNCERTAIN probes. Slint/testing backend1.18.1 still uses TestProbe,
**no unsupported @testable**.

Gallery has **no native tray**. A tray checkpoint requires an approved private
DBus/SNI synthetic fixture or separately authorized isolated desktop; inspect
title/open menu BrassMC and64px source at panel16/24/32 on Kanagawa/light/dark,
transparent edges and56px source occupancy. Native launcher/installer/window
icon sizing is separate from raw-asset contact sheets. Capture each required
PNG and actually Read it; report functional/structural/capture/visual separately.
No visual/native PASS follows merely from source/alpha tests or saved PNGs.
