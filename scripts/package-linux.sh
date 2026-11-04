#!/usr/bin/env bash
# Ubuntu 22.04 release runner; cargo-packager downloads its bundling helpers.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
pin=$(cargo run --quiet --locked --example package -- packager-version)
test "$(cargo packager --version)" = "cargo-packager $pin"
cargo build --release --locked -p mc-server-manager
config=$(cargo run --quiet --locked --example package -- config linux)
cargo packager --release --config "$config"
bash scripts/build-rpm.sh
bash scripts/inspect-linux-packages.sh
cargo run --quiet --locked --example package -- collect linux
