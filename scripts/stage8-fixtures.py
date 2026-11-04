#!/usr/bin/env python3
"""Offline native acceptance data, never an application runtime/backend.

Python standard library only. Creates a NEW stage8-<label>-<uuid> artifact root;
there is deliberately no arbitrary output-directory/overwrite option.
"""
import argparse
from contextlib import contextmanager
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
import struct
import uuid
import zipfile
import zlib

REPO = Path(__file__).absolute().parent.parent
ARTIFACTS = REPO / ".opencode" / "tmp"
EDITABLE = {
    "xdg-config/mc-server-manager/settings.json",
    "servers/paper/server.properties", "servers/paper/notes.txt",
    "servers/proxy/velocity.toml",
}
# Observed native dependencies, not application/server data. Only fontconfig
# makes compatibility symlinks; Mesa's GPU shader cache remains link-free.
RUNTIME_CACHES = {
    "xdg-cache/fontconfig": True,
    "xdg-cache/mesa_shader_cache": False,
}


def rgba_png(width, height):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\0" + bytes([39, 201, 133, 255]) * width) * height)) + chunk(b"IEND", b""))


PNG = rgba_png(1, 1)


def no_links(path):
    for parent in reversed((path, *path.parents)):
        if parent.is_symlink():
            raise ValueError(f"Symlink path rejected: {parent}")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write(root, relative, data):
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as output:
        output.write(data.encode() if isinstance(data, str) else data)


def json_bytes(value):
    return json.dumps(value, ensure_ascii=False, indent=2).encode() + b"\n"


def zip_bytes(entries):
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in entries:
            # Stable fixture timestamps, regular-file modes, no executable code.
            info = zipfile.ZipInfo(name, (2026, 11, 4, 0, 0, 0))
            info.external_attr = 0o100644 << 16
            archive.writestr(info, content)
    return output.getvalue()


def nbt():
    def tag(kind, name, payload):
        name = name.encode()
        return bytes([kind]) + struct.pack(">H", len(name)) + name + payload
    def string(value):
        raw = value.encode()
        return struct.pack(">H", len(raw)) + raw
    rules = tag(8, "doDaylightCycle", string("true")) + tag(8, "keepInventory", string("false")) + b"\0"
    data = (tag(4, "RandomSeed", struct.pack(">q", 424242)) + tag(1, "Difficulty", b"\x02")
            + tag(1, "hardcore", b"\0") + tag(1, "allowCommands", b"\x01")
            + tag(10, "GameRules", rules) + b"\0")
    return tag(10, "", tag(10, "Data", data) + b"\0")


@contextmanager
def regular_file(path):
    """Open regular fixture files without following leaf/ancestor symlinks."""
    no_links(path.parent)
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError(f"Expected regular file, not symlink/special file: {path}")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    with os.fdopen(os.open(path, flags), "rb") as source:
        if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
            raise ValueError(f"Expected regular file: {path}")
        yield source


def read_regular(path):
    """Reject links/special files before reading, including ownership metadata."""
    with regular_file(path) as source:
        return source.read()


def cache_inventory(root, directory, allow_links):
    """Metadata only: never open cache files or resolve/traverse link targets."""
    result, pending = [], [directory]
    while pending:
        path = pending.pop()
        metadata = path.lstat()
        relative = path.relative_to(root).as_posix()
        mode = metadata.st_mode
        if stat.S_ISDIR(mode):
            result.append({"path": relative, "type": "directory"})
            with os.scandir(path) as entries:
                pending.extend(Path(entry.path) for entry in sorted(entries, key=lambda e: e.name, reverse=True))
        elif stat.S_ISLNK(mode) and allow_links:
            result.append({"path": relative, "type": "symlink",
                           "link_target_sha256": digest(os.fsencode(os.readlink(path)))})
        elif stat.S_ISREG(mode):
            result.append({"path": relative, "type": "file", "size_bytes": metadata.st_size})
        else:
            raise ValueError(f"Unexpected runtime-cache symlink/special file: {relative}")
    return result


def inventory(root, runtime_cache=None):
    no_links(root)
    result, pending = {}, [root]
    while pending:
        directory = pending.pop()
        with os.scandir(directory) as entries:
            for entry in sorted(entries, key=lambda e: e.name):
                path = Path(entry.path)
                relative = path.relative_to(root).as_posix()
                # lstat semantics throughout; no rglob/is_dir following links.
                mode = entry.stat(follow_symlinks=False).st_mode
                if relative == "xdg-cache" or relative in RUNTIME_CACHES:
                    if not stat.S_ISDIR(mode):
                        raise ValueError(f"Runtime-cache root must be a real directory: {relative}")
                    if relative in RUNTIME_CACHES:
                        records = cache_inventory(root, path, RUNTIME_CACHES[relative])
                        if runtime_cache is not None:
                            runtime_cache.extend(records)
                        continue
                elif path.parent == root / "xdg-cache":
                    raise ValueError(f"Unexpected runtime-cache namespace: {relative}")
                if stat.S_ISLNK(mode):
                    raise ValueError(f"Unexpected fixture symlink: {relative}")
                if stat.S_ISDIR(mode):
                    pending.append(path)
                elif stat.S_ISREG(mode):
                    # Still reject links/special files even for excluded marker names.
                    if relative not in {"manifest.json", "fixture-owner.json"}:
                        result[relative] = digest(read_regular(path))
                else:
                    raise ValueError(f"Unexpected special file in fixture: {relative}")
    return result


def create(label):
    if not re.fullmatch(r"[a-z0-9-]{1,32}", label):
        raise ValueError("Label must be 1..32 lowercase letters/digits/hyphens")
    no_links(ARTIFACTS)
    if not ARTIFACTS.is_dir():
        raise ValueError("Run from the existing repository artifact workspace")
    token = uuid.uuid4().hex
    root = ARTIFACTS / f"stage8-{label}-{token}"
    root.mkdir()  # create-new; never reuse or delete an existing root
    write(root, "fixture-owner.json", json_bytes({"format": 1, "root": str(root), "token": token}))
    for directory in ["home", "xdg-data", "xdg-cache", "servers", "packs", "canaries"]:
        (root / directory).mkdir()
    write(root, "canaries/outside-server.txt", "OUTSIDE ALL SERVER ROOTS — preserve exactly\n")
    write(root, "canaries/legacy-settings.json", json_bytes({"servers_dir": str(root / "servers"), "future_extension": {"keep": 7}}))
    settings = {"servers_dir": str(root / "servers"), "java_overrides": {}, "curseforge_api_key": None,
                "min_ram_default": 512, "max_ram_default": 1024, "console_max_lines": 2000,
                "ui_scale": 100, "theme": "dark", "lang": "en", "custom_theme": None,
                "tray_enabled": False, "notify_desktop": False, "notify_on_start": False,
                "notify_on_stop": False, "notify_on_crash": False, "notify_on_backup": False,
                "future_extension": {"keep": "stage8"}}
    write(root, "xdg-config/mc-server-manager/settings.json", json_bytes(settings))
    names = [("paper", "paper", "Stage8 Paper — Плагины"), ("fabric", "fabric", "Stage8 Fabric — Моды"),
             ("proxy", "velocity", "Stage8 Velocity — Прокси"), ("vanilla", "vanilla", "Stage8 Vanilla — Empty")]
    for server, core, name in names:
        # Old metadata intentionally omits optional/late fields. Their defaults
        # are all safe: no boot, watchdog, backup, or scheduled launch.
        meta = {"id": server, "name": name, "java": 21, "core": core, "mc_version": "1.21.1",
                "jar": "never-run.jar", "min_ram": 512, "max_ram": 1024,
                "created_at": "2026-11-04T00:00:00Z", "is_proxy": core == "velocity",
                "future_extension": {"preserve": [1, "старые данные"]}}
        if core == "fabric":
            # An exact installed loader is needed for a truthful Fabric export;
            # this is metadata only, never downloaded or executed.
            meta["loader_version"] = "0.16.10"
        write(root, f"servers/{server}/server.json", json_bytes(meta))
        write(root, f"servers/{server}/server.properties", "# Stage8 preserve comment\nmotd=\\u041F\\u0440\\u0438\\u0432\\u0435\\u0442 \\uD83D\\uDE00\nserver-port=25565\nmax-players=20\nwhite-list=true\nlevel-name=world\nfixture-unknown=preserve\n")
        write(root, f"servers/{server}/logs/latest.log", "\x1b[32mStage8 Привет 😀\x1b[0m\nThere are 1 of a max of 20 players online: OfflineGhost\nStopped fixture; never run\n")
        write(root, f"servers/{server}/logs/old.log.gz", gzip.compress(b"Historical compressed fixture log\n", mtime=0))
        write(root, f"servers/{server}/notes.txt", "Stage8 editable UTF-8 — Привет 😀\n" + "長いстрока" * 1000 + "\n")
        write(root, f"servers/{server}/preview.png", PNG)
        for filename in ["whitelist.json", "ops.json", "banned-players.json", "usercache.json"]:
            write(root, f"servers/{server}/{filename}", json_bytes([
                {"name": "FixtureAlice", "uuid": "11111111-1111-4111-8111-111111111111"},
                {"name": "FixtureBob", "uuid": "22222222-2222-4222-8222-222222222222"}]))
        write(root, f"servers/{server}/banned-ips.json", json_bytes([{"ip": "192.0.2.8"}]))
    jar = zip_bytes([("META-INF/MANIFEST.MF", "Manifest-Version: 1.0\n"),
                     ("fabric.mod.json", json_bytes({"schemaVersion": 1, "id": "stage8fixture", "version": "1", "name": "Offline Fixture", "icon": "icon.png"})),
                     ("icon.png", PNG), ("plugin.yml", "name: Stage8Fixture\nversion: 1\nmain: absent.Fixture\n")])
    for server, folder in [("paper", "plugins"), ("fabric", "mods")]:
        write(root, f"servers/{server}/{folder}/enabled.jar", jar)
        write(root, f"servers/{server}/{folder}/disabled.jar.disabled", jar)
    write(root, "servers/paper/plugins/bundle.zip.disabled", zip_bytes([("fixture.txt", "Artifact, not extracted")]))
    pack = zip_bytes([("pack.mcmeta", json_bytes({"pack": {"pack_format": 48, "description": "Stage8 datapack — offline"}})),
                      ("data/stage8/function/fixture.mcfunction", "# harmless fixture\n")])
    level = gzip.compress(nbt(), mtime=0)
    for server in ["paper", "fabric"]:
        write(root, f"servers/{server}/world/level.dat", level)
        write(root, f"servers/{server}/world/region/fixture.mca", b"Non-game canary region bytes\n")
        write(root, f"servers/{server}/world/datapacks/enabled.zip", pack)
        write(root, f"servers/{server}/world/datapacks/.disabled/disabled.zip", pack)
        write(root, f"servers/{server}/backups/world-20261104-000000.zip", zip_bytes([
            ("level.dat", level), ("region/fixture.mca", b"Non-game canary region bytes\n"),
            ("datapacks/enabled.zip", pack), ("datapacks/.disabled/disabled.zip", pack)]))
    write(root, "servers/proxy/velocity.toml", "config-version='2.7'\nbind='[::]:25577'\nmotd='Stage8 Native Proxy'\nshow-max-players=20\nonline-mode=true\nplayer-info-forwarding-mode='modern'\nforwarding-secret-file='forwarding.secret'\n[servers]\nlobby='127.0.0.1:25565'\ntry=['lobby']\n[forced-hosts]\n'fixture.invalid'=['lobby']\n[advanced]\nfixture-unknown=42\n")
    write(root, "servers/proxy/forwarding.secret", "constant-disposable-stage8-not-a-real-secret")
    # Valid 64x64 RGBA PNG for the optional native icon chooser (no Pillow).
    icon = rgba_png(64, 64)
    write(root, "canaries/icon-64.png", icon)
    write(root, "servers/paper/server-icon.png", icon)
    mr = {"formatVersion": 1, "game": "minecraft", "versionId": "stage8", "name": "Stage8 Offline MR", "dependencies": {"minecraft": "1.21.1", "fabric-loader": "0.16.10"}, "files": []}
    write(root, "packs/ordinary.mrpack", zip_bytes([("modrinth.index.json", json_bytes(mr)), ("server-overrides/config/fixture.txt", "offline inspector")]))
    cf = {"name": "Stage8 Offline CF", "minecraft": {"version": "1.20.1", "modLoaders": [{"id": "forge-1.20.1-47.2.0", "primary": True}]}, "files": [], "overrides": "overrides"}
    write(root, "packs/ordinary-cf.zip", zip_bytes([("manifest.json", json_bytes(cf)), ("overrides/config/fixture.txt", "offline inspector")]))
    cf["files"] = [{"projectID": 1, "fileID": 1}]
    write(root, "packs/required-cf.zip", zip_bytes([("manifest.json", json_bytes(cf))]))
    mr["files"] = [{"path": "mods/embedded.jar", "fileSize": len(jar), "hashes": {"sha1": "0" * 40}, "downloads": [], "env": {"server": "required", "client": "unsupported"}}]
    write(root, "packs/bad-hash.mrpack", zip_bytes([("modrinth.index.json", json_bytes(mr)), ("mods/embedded.jar", jar)]))
    write(root, "packs/unsafe.zip", zip_bytes([("../canaries/outside-server.txt", "must not publish")]))
    write(root, "packs/invalid.zip", b"This is not a ZIP\n")
    write(root, "manifest.json", json_bytes({"format": 1, "before_sha256": inventory(root), "editable": sorted(EDITABLE)}))
    return root


def owned_root(value):
    root = Path(value).absolute()
    no_links(root)
    if root.parent != ARTIFACTS or not re.fullmatch(r"stage8-[a-z0-9-]{1,32}-[0-9a-f]{32}", root.name):
        raise ValueError("Only own stage8 artifact roots are accepted")
    owner = json.loads(read_regular(root / "fixture-owner.json"))
    if owner != {"format": 1, "root": str(root), "token": root.name[-32:]}:
        raise ValueError("Fixture ownership marker mismatch")
    return root


def check(root):
    root = owned_root(root)
    manifest = json.loads(read_regular(root / "manifest.json"))
    runtime_cache = []
    before, after = manifest["before_sha256"], inventory(root, runtime_cache)
    changes = []
    for name, original in before.items():
        if after.get(name) == original:
            continue
        if name in EDITABLE:
            if name not in after:
                raise ValueError(f"Editable file was deleted: {name}")
            changes.append(name)
        elif re.fullmatch(r"servers/(paper/plugins|fabric/mods)/.+\.(jar|zip)(\.disabled)?", name):
            alternate = name.removesuffix(".disabled") if name.endswith(".disabled") else name + ".disabled"
            if after.get(alternate) != original:
                raise ValueError(f"Artifact lost/modified, not just toggled: {name}")
            changes.append(name + " (toggled)")
        else:
            raise ValueError(f"Protected canary changed/deleted: {name}")
    for name in after.keys() - before.keys():
        if not (re.fullmatch(r"servers/(paper|fabric)/backups/[^/]+\.zip", name)
                or re.fullmatch(r"servers/exports/[^/]+\.mrpack", name)
                or name in {n + ".disabled" for n in before if "/plugins/" in n or "/mods/" in n}
                or name in {n.removesuffix(".disabled") for n in before if "/plugins/" in n or "/mods/" in n}):
            raise ValueError(f"Unexpected newly written file: {name}")
    for server in ["paper", "fabric", "proxy", "vanilla"]:
        if (root / "servers" / server / "never-run.jar").exists():
            raise ValueError("A fixture runtime must never be materialized")
    # Report only paths/hashes, never secret bytes or settings contents.
    return {"root": str(root), "protected_ok": True, "intentional_edits": changes,
            "new_files": sorted(after.keys() - before.keys()), "after_sha256": after,
            "runtime_cache": {"metadata_only": True, "excluded_roots": sorted(RUNTIME_CACHES),
                              "entry_count": len(runtime_cache),
                              "entries": sorted(runtime_cache, key=lambda entry: entry["path"])}}


def artifact_sources(root, server, folder):
    """Top-level eligible regular artifacts, matching production export suffixes."""
    directory = root / "servers" / server / folder
    no_links(directory)
    if not stat.S_ISDIR(directory.lstat().st_mode):
        raise ValueError("Artifact source folder must be a real directory")
    result = {}
    with os.scandir(directory) as entries:
        for entry in sorted(entries, key=lambda value: value.name):
            metadata = entry.stat(follow_symlinks=False)
            if stat.S_ISLNK(metadata.st_mode) or not (stat.S_ISREG(metadata.st_mode) or stat.S_ISDIR(metadata.st_mode)):
                raise ValueError("Artifact source symlinks/special files are not supported")
            # Production ignores non-artifact entries and preserves exact case.
            if not entry.name.lower().endswith((".jar", ".jar.disabled", ".zip", ".jar.disabled.zip", ".zip.disabled")):
                continue
            if not stat.S_ISREG(metadata.st_mode) or metadata.st_nlink != 1:
                raise ValueError("Artifact sources must be regular, non-hard-linked files")
            if not re.fullmatch(r"[^\x00-\x1f\x7f/\\:]+", entry.name):
                raise ValueError("Unsafe artifact source name")
            result[f"{folder}/{entry.name}"] = read_regular(Path(entry.path))
    return result


def verify_export(root, archive_path):
    root = owned_root(root)
    archive_path = Path(archive_path).absolute()
    no_links(archive_path)
    if archive_path.parent != root / "servers" / "exports" or archive_path.suffix != ".mrpack":
        raise ValueError("Only exports in this fixture root may be read")
    with regular_file(archive_path) as archive_source, zipfile.ZipFile(archive_source) as archive:
        if archive.testzip() is not None:
            raise ValueError("ZIP CRC failure")
        names = archive.namelist()
        if len(names) != len(set(names)):
            raise ValueError("Duplicate ZIP members")
        index = json.loads(archive.read("modrinth.index.json"))
        if index["formatVersion"] != 1 or index["game"] != "minecraft" or index["files"] != []:
            raise ValueError("Invalid embedded-artifact MR index")
        core = index["mcsm"]["core"]
        server, folder = {"paper": ("paper", "plugins"), "fabric": ("fabric", "mods")}[core]
        artifacts = index["mcsm"]["artifacts"]
        sources = artifact_sources(root, server, folder)
        indexed = set()
        for artifact in artifacts:
            relative = artifact["path"]
            if not isinstance(relative, str) or relative not in sources:
                raise ValueError("Unexpected artifact path not in actual source inventory")
            if relative in indexed:
                raise ValueError("Duplicate indexed artifact path")
            indexed.add(relative)
        if indexed != sources.keys():
            raise ValueError("Export index omitted an artifact from actual source inventory")
        expected = {"modrinth.index.json"} | {"server-overrides/" + relative for relative in sources}
        if set(names) != expected:
            raise ValueError("Export ZIP differs from exact source artifact inventory")
        for artifact in artifacts:
            relative = artifact["path"]
            member = "server-overrides/" + relative
            data = archive.read(member)
            if data != sources[relative] or len(data) != artifact["fileSize"]:
                raise ValueError("Export differs from actual fixture artifact bytes")
            for algorithm in ["sha1", "sha512"]:
                if hashlib.new(algorithm, data).hexdigest() != artifact["hashes"][algorithm]:
                    raise ValueError("Export index digest mismatch")
    return {"archive": str(archive_path), "core": core, "artifacts": len(artifacts), "crc_hash_bytes_ok": True}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--label", default="native")
    parser.add_argument("--check", metavar="OWN_ROOT")
    parser.add_argument("--verify-export", nargs=2, metavar=("OWN_ROOT", "ARCHIVE"))
    args = parser.parse_args()
    if args.check and args.verify_export:
        parser.error("Choose one verification mode")
    if args.check:
        result = check(args.check)
    elif args.verify_export:
        result = verify_export(*args.verify_export)
    else:
        root = create(args.label)
        result = {"root": str(root), "home": str(root / "home"), "settings_ready": True,
                  "servers": str(root / "servers"), "network_or_java_started": False}
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
