# Windows installer template

`installer.nsi` is derived from cargo-packager **0.11.8**,
`crates/packager/src/package/nsis/installer.nsi`:
https://github.com/crabnebula-dev/cargo-packager/tree/cargo-packager-v0.11.8

Copyright (c) 2023 - Present CrabNebula Ltd. Used under its MIT option;
see `LICENSE_MIT`, installed under that name by NSIS and both MSIs. The loose
Windows artifact copy is named `cargo-packager-LICENSE_MIT`; it is not the
installed filename. License bytes are unchanged in all copies.
The upstream template has no file-level copyright header.

Local changes: validate the previous NSIS uninstaller and restore/resolve its old root
before invoking it; keep `_?=` last and unquoted; report stale registrations
without running them; preserve a visible maintenance page on failure/cancel;
avoid treating MSI commands as file paths. English recovery messages are local
LangStrings; upstream English supplementary strings remain built in.
`Russian.nsh` supplies the complete missing Russian supplement.
`tests/English.nsh` is an unmodified upstream English supplement, used only as
the pinned inventory for translation regression tests (SHA256
`1421d5dff3dc4135a7579a33cc09ed7854290c0c9e210e2f42bfa3ebf05f1f52`).

The marked guard block is extracted verbatim for the isolated, silent Windows
NSIS regression harness. Its tests do not prove maintenance-page rendering.

BrassMC rebrand: display product_name changes, but legacy uninstall/manufacturer
registry keys remain pinned to MC Server Manager. Exact legacy/current names
are accepted by the same validated guard and MSI cross-detection. Main binary,
publisher and app identifier remain unchanged, preserving cargo-packager0.11.8's
binary-derived WiX UpgradeCode and identifier-derived component GUIDs.
The installed icon.ico resource is used by NSIS DisplayIcon and new shortcuts;
it does not rely on an icon resource embedded into the Rust executable.

Review fixes: nsis.installerIcon is separately configured/root-resolved. The
Windows main launcher retains its old name solely for hardcoded WiX UpgradeCode;
canonical brassmc.exe is included and used by both compatibility launchers.
Collected release filenames are brassmc. Exact prior ZincMC DisplayName is also
accepted by the same guarded resolver. Legacy .lnk files are retained without a reliable target/
reparse verifier; no filename-only cleanup is safe. No local PE resource compiler
was found, so RT_ICON/RT_GROUP_ICON/RT_VERSION integration is BLOCKED, not claimed.
