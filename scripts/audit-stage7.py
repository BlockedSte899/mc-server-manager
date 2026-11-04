#!/usr/bin/env python3
"""Read-only baseline audit; writes reports only to .opencode/tmp/stage7-audit.

Optional maintainer tool, never a build/runtime dependency. Does not extract the
archive, touch Git's index, restore anything or read user configuration/secrets.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import tarfile

ROOT = Path(__file__).resolve().parent.parent
BASE = ROOT / ".opencode/tmp/stage7-baseline"
OUT = ROOT / ".opencode/tmp/stage7-audit"
EDITS = {
    "Cargo.toml": "inherit workspace GPL-only license/repository, add description",
    "build.rs": "capture optional build-time Nix XKB fallback; unchanged translation/UI compilation",
    "src/lib.rs": "startup environment priority adapter, retained approved XDG app ID, module declaration and stale introductory comment",
    "src/startup.rs": "new startup-only pure defaults and regression tests",
    "src/services/events.rs": "current Slint boundary documentation, no ABI changes",
    "src/services/server/process.rs": "remove definition-only StatusEvent/ConsoleLine/ExitEvent IPC DTOs",
    "src/services/server/players.rs": "remove definition-only PlayersEvent IPC DTO",
}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def agent_diff(data):
    return b"".join(
        b"diff --git " + chunk
        for chunk in data.split(b"diff --git ")[1:]
        if chunk.startswith(b"a/.opencode/agent/")
    )


def main():
    inventory = (BASE / "legacy-tracked-files.txt").read_text().splitlines()
    records, errors = [], []
    with tarfile.open(BASE / "source.tar", "r:") as archive:
        for entry in archive.getmembers():
            old = entry.name.removeprefix("./")
            if not entry.isfile() or not old.startswith("src-tauri/") or old in inventory:
                continue
            relative = old.removeprefix("src-tauri/")
            new = ROOT / "app" / relative
            source = archive.extractfile(entry)
            if source is None:
                raise ValueError(f"Cannot read archived file: {old}")
            before = sha(source.read())
            after = sha(new.read_bytes()) if new.is_file() else None
            reason = EDITS.get(relative, "") if before != after else "byte-identical relocation"
            if after is None or (before != after and not reason):
                errors.append(old)
            records.append({"old": old, "new": f"app/{relative}", "before_sha256": before,
                            "after_sha256": after, "reason": reason})
        logo = archive.extractfile("src/assets/logo.svg")
        if logo is None or sha(logo.read()) != sha((ROOT / "app/icons/source-logo.svg").read_bytes()):
            errors.append("preserved frontend logo")
        # Cargo.lock must be exactly the prior stages' lock, not HEAD's lock.
        lock = archive.extractfile("Cargo.lock")
        if lock is None or sha(lock.read()) != sha((ROOT / "Cargo.lock").read_bytes()):
            errors.append("Cargo.lock changed relative to stage7 baseline")
    for path in inventory:
        if (ROOT / path).exists():
            errors.append(f"legacy not deleted: {path}")
    current = subprocess.run(["git", "diff", "--binary", "--", ".opencode/agent"],
                             cwd=ROOT, check=True, capture_output=True).stdout
    if agent_diff((BASE / "tracked.diff").read_bytes()) != agent_diff(current):
        errors.append("user agent diff changed")
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "rename.json").write_text(json.dumps(records, indent=2) + "\n")
    (OUT / "deleted.json").write_text(json.dumps(inventory, indent=2) + "\n")
    summary = {"relocated_files": len(records), "identical": sum(r["before_sha256"] == r["after_sha256"] for r in records),
               "intentional_edits": [r["new"] for r in records if r["before_sha256"] != r["after_sha256"]],
               "deleted_legacy_files": len(inventory), "errors": errors}
    (OUT / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    if errors:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
