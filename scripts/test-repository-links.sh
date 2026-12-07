#!/usr/bin/env bash
# Read-only source-policy checks, not YAML/Nix parsing or endpoint validation.
# Grep checks only expected text, not expression semantics or token isolation.
# Run from any directory in this checkout; no network, builds or user data.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

repository='BlockedSte899/BrassMC'
homepage="https://github.com/$repository"
legacy_owner='BlockedSte899'
legacy="$legacy_owner/mc-server-manager"
cache_key='mc-server-manager.cachix.org-1:Hsl2QiUTpR2soBiVT3OMX+whjLoGkMooh05O0dGMbiI='
workflow='.github/workflows/build.yml'

require() {
  if ! grep -Fq -- "$2" "$1"; then
    printf 'FAIL: %s must contain %s\n' "$1" "$2" >&2
    exit 1
  fi
}

require Cargo.toml "repository = \"$homepage\""
require app/Cargo.toml 'repository.workspace = true'
require flake.nix "homepage = \"$homepage\";"
require packaging/mc-server-manager.spec "URL: $homepage"
for platform in linux windows; do
  require "packaging/packager-$platform.json" "\"homepage\": \"$homepage\""
done
require README.md "nix run github:$repository"
require README.md "nix build github:$repository"
printf 'PASS: current metadata and Nix instructions\n'

guards=$(grep -Fc "github.repository == '$repository'" "$workflow")
if [[ "$guards" != 2 ]]; then
  printf 'FAIL: expected both cache and publish repository guards\n' >&2
  exit 1
fi
require "$workflow" "github.event_name != 'pull_request' && github.repository == '$repository'"
require "$workflow" "github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') && github.repository == '$repository'"
require "$workflow" "Nix: nix run github:$repository/\${{ github.ref_name }}"
require "$workflow" 'run: bash scripts/test-repository-links.sh'
printf 'PASS: expected repository guard text and release instructions (not token isolation)\n'

require "$workflow" 'name: mc-server-manager'
for file in README.md "$workflow"; do
  require "$file" 'https://mc-server-manager.cachix.org'
  require "$file" "$cache_key"
done
require app/Cargo.toml 'name = "mc-server-manager"'
require app/Cargo.toml 'name = "zincmc"'
require app/Cargo.toml 'name = "brassmc"'
for platform in linux windows; do
  require "packaging/packager-$platform.json" '"identifier": "dev.mcsm.manager"'
done
printf 'PASS: existing Cachix identity/key and launcher/app identities\n'

for file in docs/brassmc-rebrand.md docs/zincmc-rebrand.md; do
  require "$file" "$homepage"
  require "$file" "Historical repository: \`$legacy\`"
done
printf 'PASS: historical and current repository identities separated\n'

# Search every tracked file, including hidden files and binary contents.
# Only the explicitly labelled historical lines in the two ledgers are exempt.
if matches=$(git grep -a -n -i -F "$legacy" -- .); then
  while IFS= read -r match; do
    case "$match" in
      docs/brassmc-rebrand.md:[0-9]*:"Historical repository: "* | \
      docs/zincmc-rebrand.md:[0-9]*:"Historical repository: "*) ;;
      *)
        printf 'FAIL: stale repository identity: %s\n' "$match" >&2
        exit 1
        ;;
    esac
  done <<< "$matches"
else
  status=$?
  if [[ "$status" != 1 ]]; then
    printf 'FAIL: git grep exited %s\n' "$status" >&2
    exit "$status"
  fi
fi
printf 'PASS: all tracked files checked for stale repository identities\n'
