#!/usr/bin/env bash
# Ubuntu 22.04 release runner; cargo-packager downloads its bundling helpers.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
pin=$(cargo run --quiet --locked --example package -- packager-version)
test "$(cargo packager --version)" = "cargo-packager $pin"
cargo build --release --locked -p mc-server-manager
config=$(cargo run --quiet --locked --example package -- config linux)
# Preseed AppRun as 0755 in a private per-run cache before pinned packager's
# first download/copy. Keep appimagetool's permission checks fully enabled.
python3 -B scripts/run-linux-packager.py "$config"
# Pinned packager lacks Debian relationship fields. Preserve its original
# generated package; never edit an installed package/database/user directory.
mkdir target/deb-transition
shopt -s nullglob
debs=(target/packages/linux/*.deb)
test "${#debs[@]}" -eq 1
original="target/deb-transition/$(basename -- "${debs[0]}")"
mv -- "${debs[0]}" "$original"
python3 -B scripts/deb-transition.py "$original" "${debs[0]}"
bash scripts/build-rpm.sh
bash scripts/inspect-linux-packages.sh
cargo run --quiet --locked --example package -- collect linux
