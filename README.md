# BrassMC

Native **Rust + Slint** desktop manager for local Minecraft servers. Version
**2.1.0**, binary `brassmc`, app ID `dev.mcsm.manager`.
Licensed **GPL-3.0-only**; see [LICENSE](LICENSE).

Formerly **MC Server Manager / ZincMC**. BrassMC uses the `brassmc` executable and Linux
package/desktop/icon/release names. `mc-server-manager` remains an adjacent-only
compatibility launcher. App ID, configuration/server paths, startup and installer
registry identities remain stable. No user data is moved, merged or deleted.
Current repository: [BlockedSte899/BrassMC](https://github.com/BlockedSte899/BrassMC).
The GitHub rename does not rename the existing `mc-server-manager` Cachix cache
or its public key.
Both `zincmc` and `mc-server-manager` remain adjacent-only compatibility launchers.
New instances use **Kanagawa Paper**. Explicit saved themes (including Zinc and
custom colors) are never overwritten; old files without a theme retain Dark.
Choose Settings → Interface → Kanagawa Paper to opt in on an existing profile.
See [current compatibility and safe checkpoint](docs/brassmc-rebrand.md).
The embedded core SVG variants were prepared by the project owner. The
corresponding project names and marks remain those of their respective owners.
See [asset notices](THIRD_PARTY_NOTICES.md).

## Features and limits

- Servers/proxies, start/stop/restart/kill, bounded console with command history,
  log tails, Java selection, launch settings, scheduler and watchdog.
- Files and text/image preview, worlds/backups/datapacks, Mods/Plugins catalogs,
  Players actions, Java Properties/MOTD/icon and Velocity configuration.
- Ten-core creation wizard, MRPACK/CurseForge ZIP imports, artifact export,
  English/Russian, seven themes/custom palette, settings, tray and notifications.
- Catalog requests are explicit/offline-first in creation. Custom exact versions
  remain editable. CurseForge catalog/import downloads need a permitted API key;
  required unavailable pack files fail, optional files warn, restricted downloads
  are not bypassed. Import never runs scripts supplied by the pack.
- Export is **mods/plugins artifacts, not a whole-server backup**. Worlds and
  configuration are not exported. Use world backups for worlds.
- Native Wayland file drag-and-drop is unsupported by the pinned winit backend.
  Use the Choose/Upload buttons or editable import path. Linux choosers need a
  running, desktop-appropriate `xdg-desktop-portal` service/backend.
- Text editing/console are native plain text, not CodeMirror/xterm; MOTD preview
  is bounded plain text, not HTML/MiniMessage. Scale changes require restart.
- Close hides only with a confirmed usable, enabled tray. Otherwise it gracefully
  quits. Quit waits for owned server/job cleanup; an already-running installer
  can take up to its **900-second timeout**, followed by kill/reap. There is no
  unsafe global force-exit deadline. Notifications are bounded/best effort and
  require desktop services; failures never fail server operations.

## Platform coverage

| Platform | Status |
|---|---|
| Linux, NixOS niri/Wayland | Stage-8 native offline all-screen acceptance + production/headless tests; stage-6 native SNI functional and stage-7 packaged Nix checkpoints passed. Tray/toast **visual** presentation remains manual/unconfirmed |
| Linux AppImage/deb/rpm | Stage-7 standalone build recipes; new bundles are **not yet locally built/smoke-tested** |
| Windows | Native check/release + NSIS/WiX recipes in CI; not locally compiled or run |
| macOS | Source has native adapters; no stage-7 installer or native verification |

**Rust + Slint migration implementation and agreed offline acceptance are
complete (2026-11-04):** all planned native screens/service equivalents,
cross-screen and legacy-data regressions, and native Wayland semantic workflows
are covered. This is not platform certification or a release. Native screenshots
used one 946×1035 window; the EN/RU 1280×820 and 940×620 matrix is automated headless
presentation coverage, not native proof. Live Minecraft/core installs/catalogs,
portal choosers and other external delivery/platform checks remain unverified.

The [final coverage and exact build evidence](docs/stage8-check.md) distinguish
production tests, injected external I/O, native observations and remaining
delivery gates; earlier checkpoints remain in [stage7](docs/stage7-check.md) and
the stage3–6 ledgers. Existing GitHub Releases may still contain **old Tauri**
installers; this change publishes no replacement assets.

## Run / install

Unreleased source iteration: [local CLI commands and security/verification
limits](docs/cli.md) (`list`, `status`, `start`, `stop`, `--json`).
Linux-only IPC requires an already-running GUI/tray instance; no manager
autolaunch or direct CLI access to application settings/data. Existing release
assets/version are unchanged; this implementation is not yet compiled/tested.
**Linux now acquires one production authority per UID/network namespace before
loading settings or creating a manager.** A repeat GUI launch requests Show of
the existing window and exits only after acknowledgement; unavailable, starting,
quitting or incompatible owners produce an error, never another manager.
Windows/macOS GUI behavior is unchanged; their CLI remains unsupported.
**CLI `restart` remains disabled.** Older nonparticipating builds, other
namespaces/users, shared trees and orphaned Java processes are not globally
excluded. Close old builds before upgrading; this is not a global server lock
or a complete last-intent-wins solution. See the scope and tests in the CLI docs.

### Linux renderer default / override

When `SLINT_BACKEND` is **absent**, the application defaults to
`winit-software` on Linux, before creating the window or background threads.
This is in the executable, not an installer wrapper: Nix, AppImage, deb/rpm,
desktop/autostart and direct launches of the product binary `brassmc` (including
source-built binaries) use the same policy. The adjacent `zincmc` and
`mc-server-manager` compatibility entrypoints forward to `brassmc`.
The development-only `ui_gallery` example bypasses production startup and does
not apply this default; set `SLINT_BACKEND` explicitly there when needed.
Windows/macOS selection is unchanged.

GPU rendering remains available; for example:

```sh
SLINT_BACKEND=winit-femtovg brassmc
# AppImage: SLINT_BACKEND=winit-femtovg ./brassmc_amd64.AppImage
```

Every explicitly supplied value is left untouched, including empty, invalid or
non-Unicode values. Slint interprets it; a requested renderer that is unknown or
not built in may fall back, so the variable alone does not prove the active
renderer. To restore the Linux default, **unset** the variable (do not set it
to an empty string). Cargo features, GPU support and saved settings are unchanged.
Testing-backend tests still initialize their own platform without production
startup. A rebuilt native GUI checkpoint is required for this default change;
earlier native acceptance does not verify the new binary.

### Nix (recommended on NixOS)

```sh
nix run github:BlockedSte899/BrassMC
nix build github:BlockedSte899/BrassMC
```

The Linux flake builds Rust/Slint without Node or a webview. It installs icons,
desktop entry, license and README, adds native dlopen libraries to the binary's
RPATH and embeds an XKB-data fallback in its closure. No WebKit/AppIndicator or
GSettings wrapper is needed. Desktop services are still required; GPU rendering
overrides additionally need working system graphics drivers. The default package
**does not bundle Java**. The optional
`packages.<system>.withJava` adds **OpenJDK 17**, not a promise that it suits every
server: modern Minecraft needs Java 21/25 depending on version. Choose the
appropriate installed Java in Settings; Java is never silently installed.

Optional public Cachix configuration (public key, **not** a secret):

```nix
nix.settings.substituters = [ "https://mc-server-manager.cachix.org" ];
nix.settings.trusted-public-keys = [ "mc-server-manager.cachix.org-1:Hsl2QiUTpR2soBiVT3OMX+whjLoGkMooh05O0dGMbiI=" ];
```

Cache availability depends on an authorized CI build and configured token; an
absent cache falls back to building. No upload was performed for this checkpoint.

### Planned standalone artifacts

The workflow collects a stable `brassmc_amd64.AppImage` (with deprecated
`zincmc_amd64.AppImage` and `mc-server-manager_amd64.AppImage` compatibility aliases),
versioned `.AppImage`, `.deb`, `.rpm`, NSIS `.exe` and localized `.msi` files.
Only use these commands **after the new assets actually exist**:

```sh
chmod +x brassmc_amd64.AppImage
./brassmc_amd64.AppImage
# Without FUSE: ./brassmc_amd64.AppImage --appimage-extract-and-run
sudo apt install ./brassmc_2.1.0_amd64.deb
sudo dnf install ./brassmc-2.1.0-1.x86_64.rpm
```

Linux release binaries are built on Ubuntu 22.04 (glibc 2.35 baseline). AppImage
explicitly includes Wayland/XKB/EGL/GL/font/DBus/X11 dlopen libraries and XKB data;
GPU drivers remain system-provided. AppImage compatibility across distributions,
especially NixOS/nixGL, is **unverified**, not “zero setup.” FUSE or extraction
may be needed. Deb/RPM declare native library/font/XKB requirements. Running a
portal, tray host and notification daemon remains the desktop's responsibility.
Windows installers are unsigned, offer English/Russian, and do not bundle Java.
NSIS uses per-user installation. Its Russian maintenance-page strings are
supplied locally (cargo-packager 0.11.8 lacks that supplement); the upgrade
guard validates the previous uninstaller and its original install directory.
Native Windows interactive upgrade/rendering still requires verification.
Use a newly built CI artifact and its **same-run `SHA256SUMS`**: the filename and
version alone do not authenticate `brassmc_2.1.0_x64-setup.exe`.
Windows includes canonical `brassmc.exe` plus legacy launchers to retain the
pinned WiX UpgradeCode. Legacy shortcuts are conservatively retained unless
their exact target can be verified; no filename-based deletion is performed.
**Windows PE icon/version resource integration is BLOCKED**: no supported local
resource compiler is available in this offline environment. The installed ICO
and installer icon are configured, but they do not brand raw PE files.
If removal of a previous installation fails, cancel setup. If you choose to
remove it through **Windows Settings → Apps**, back up your servers/settings
first, keep application data, then retry. Do not delete server/config folders
or bypass installer integrity/security checks. MSI remains a separate option.

## Development

Lightweight offline repository-link/cache-identity check (no Rust/Nix build):

```sh
bash scripts/test-repository-links.sh
```

This grep-based check verifies expected source text only. It does not parse
workflow expressions or prove token isolation/security in GitHub Actions.

```sh
nix develop -c cargo run -p mc-server-manager --bin brassmc
nix develop -c cargo fmt --all -- --check
nix develop -c cargo clippy --workspace --all-targets --locked -- -D warnings
nix develop -c cargo test --workspace --locked
# Embedded MCP (GUI launch is reserved for the GUI checkpoint):
SLINT_EMIT_DEBUG_INFO=1 SLINT_MCP_PORT=9223 nix develop -c cargo run -p mc-server-manager --bin brassmc --features slint/mcp
```

Rust dependencies are locked; Slint/testing backend are pinned to 1.18.1. Unit and
headless GUI integration tests run without a display. Linux adapter tests use
private `dbus-run-session` instances, not the user's real notification panel.
Non-Nix builders need Rust, pkg-config and native Slint/DBus development libraries
(see the Ubuntu dependency list in `.github/workflows/build.yml`). No npm/pnpm,
Svelte, TypeScript or Tauri CLI is part of development/build/runtime.

The build script runs Slint compilation and translation generation on a named
worker with an explicit 16 MiB stack on every host. This avoids relying on the
small Windows/MSVC main-thread stack (`STATUS_STACK_OVERFLOW`, `0xc00000fd`);
`RUST_MIN_STACK` does not change that main-thread stack. No environment override
or global linker flags are required. Native Windows CI must still validate the
fix; this is not a Windows build/runtime PASS claim.

**Uncommitted rename caveat:** Git flakes omit untracked `app/` and packaging
files. Until the owner commits them, use the clean **path snapshot** recipe in
[stage7-check](docs/stage7-check.md), not `git add` as a workaround. `nix develop`
can then target that snapshot while commands still run in the working tree.

```text
app/src/           UI-independent services + Rust Slint controllers
app/ui/            Slint presentation
app/tests/         headless GUI + build-contract regressions
app/translations/  gettext catalogs
app/icons/         approved improved Brass A asset set; old originals are historical
packaging/         packager templates, shared Rust helper, desktop entry, RPM spec
scripts/           package drivers and optional maintenance/test tools
docs/              UI contracts and checkpoint coverage
```

`scripts/stage5e-fixtures.mjs` is an **optional standalone Node builtins-only test
fixture/verifier**, not a frontend/runtime/build dependency. `gen_icons.py` is an
optional stdlib Python maintenance tool; normal builds use existing icon bytes.
`scripts/stage8-fixtures.py` is an optional **stdlib Python test-only** generator
and independent archive/canary verifier. It creates fresh owned artifact roots,
never real user settings, starts no Java/Minecraft and adds no runtime dependency.
Smoke/safety checks: `python3 -B -m unittest discover -s scripts -p 'test_stage8_fixtures.py'`.

## Build standalone packages

Run at repository root, in a **fresh build workspace**, on the target platform:

```sh
cargo install cargo-packager --version 0.11.8 --locked
# Ubuntu 22.04 with workflow dependencies (not a Nix-RPATH release binary):
bash scripts/package-linux.sh
# Windows PowerShell:
./scripts/package-windows.ps1
```

The helper reads the workspace version, generates absolute-path configs under
`target/package-config/`, invokes `cargo packager --release --config ...`, and
collects only required package formats in `target/release-assets/<platform>/`.
It refuses stale/missing/empty/colliding artifacts and overwrites; use a fresh
workspace for a repeat build. RPM is a separate `rpmbuild` spec/script because
cargo-packager **does not support RPM**. No source/user data/credential globs go
into binary packages. GPL text and README are installed; exact tag source/build
scripts remain available with a release. See [packaging contract](docs/ui-contract.md#18-build-layout-and-delivery-stage-7).

PRs run checks without secrets; pushes to `main`, `master` and `slint`, or manual
dispatch, can build artifacts. The `slint` branch runs CI for version 2.1.0;
it neither publishes a release nor receives the Cachix authentication token.
Only a successful, version-matching `vVERSION` **push** can publish a release;
only that job gets `contents: write`. These workflow definitions have not been
run remotely for this checkpoint. No release/tag/cache push is implied here.

## Data compatibility

The source rename changes **no** user location or file format:
`<config_dir>/mc-server-manager/settings.json`, configured `servers_dir`, each
`server.json`, Java Properties, Velocity TOML, player lists, worlds, backups and
exports are read in place. No directory migration/alias or uninstall data cleanup
is introduced. Environment defaults are set **before window creation**:

- Linux only: absent `SLINT_BACKEND` → `winit-software`; any explicit value wins
  (see [renderer overrides](#linux-renderer-default--override)). Other platforms
  retain their previous backend/renderer selection.
- An explicitly set `SLINT_SCALE_FACTOR` wins, including an empty/invalid value
  (Slint decides its meaning). Otherwise `Settings.ui_scale` supplies a clamped
  50–300% factor; default 100% leaves native DPI detection intact.
- Explicit `XKB_CONFIG_ROOT` wins. Otherwise a valid AppImage `$APPDIR` XKB tree
  wins, then the Nix build-time data path; distro builds use system XKB defaults.

## License

**GPL-3.0-only**, selected by the project owner for this migration on 2026-11-04.
The full GNU GPL v3 text is [LICENSE](LICENSE). Dependency licenses remain their
respective owners' licenses. The former MIT declaration is superseded for this
version; this is not a grant to relicense third-party dependencies.
