"""Safety checks for the optional offline fixture tool; no GUI or Internet."""
import importlib.util
import copy
import hashlib
import json
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("stage8", Path(__file__).with_name("stage8-fixtures.py"))
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


class Fixtures(unittest.TestCase):
    def setUp(self):
        self.root = fixture.create("tool-test")

    def tearDown(self):
        # Only a root created by this test and validated by the ownership guard.
        shutil.rmtree(fixture.owned_root(self.root))

    def test_defaults_archives_nbt_and_before_digest(self):
        self.assertTrue(fixture.check(self.root)["protected_ok"])
        settings = json.loads((self.root / "xdg-config/mc-server-manager/settings.json").read_text())
        self.assertFalse(settings["tray_enabled"] or settings["notify_desktop"])
        self.assertEqual(json.loads((self.root / "servers/fabric/server.json").read_text())["loader_version"], "0.16.10")
        self.assertTrue(all(not value for key, value in settings.items() if key.startswith("notify_")))
        for server in ["paper", "fabric", "proxy", "vanilla"]:
            meta = json.loads((self.root / f"servers/{server}/server.json").read_text())
            self.assertNotIn("auto_start_on_boot", meta)
            self.assertFalse((self.root / f"servers/{server}/never-run.jar").exists())
        for path in self.root.rglob("*.zip"):
            if path.name in {"invalid.zip", "unsafe.zip"}:
                continue
            with fixture.zipfile.ZipFile(path) as archive:
                self.assertIsNone(archive.testzip())
        self.assertEqual(fixture.gzip.decompress((self.root / "servers/paper/world/level.dat").read_bytes()), fixture.nbt())

    def test_canary_and_unexpected_write_fail_closed(self):
        outside = self.root / "canaries/outside-server.txt"
        original = outside.read_bytes()
        outside.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Protected canary"):
            fixture.check(self.root)
        outside.write_bytes(original)
        (self.root / "servers/paper/unexpected.txt").write_text("unexpected")
        with self.assertRaisesRegex(ValueError, "Unexpected newly written"):
            fixture.check(self.root)

    def test_only_label_and_owned_non_symlink_targets(self):
        with self.assertRaises(ValueError):
            fixture.create("../../elsewhere")
        with self.assertRaises(ValueError):
            fixture.owned_root(self.root.parent)
        link = self.root / "bad-link"
        link.symlink_to(self.root / "canaries/outside-server.txt")
        with self.assertRaisesRegex(ValueError, "symlink"):
            fixture.check(self.root)
        link.unlink()

    def test_edits_and_artifact_toggle_preserve_bytes(self):
        notes = self.root / "servers/paper/notes.txt"
        notes.write_text("intentional acceptance edit 😀\n")
        source = self.root / "servers/paper/plugins/enabled.jar"
        source.rename(source.with_name("enabled.jar.disabled"))
        result = fixture.check(self.root)
        self.assertEqual(len(result["intentional_edits"]), 2)
        with source.with_name("enabled.jar.disabled").open("ab") as output:
            output.write(b"corruption")
        with self.assertRaises(ValueError):
            fixture.check(self.root)

    def test_png_crc_and_pixel_stream(self):
        for relative, width in [("servers/paper/preview.png", 1), ("servers/paper/server-icon.png", 64)]:
            data = (self.root / relative).read_bytes()
            offset = 8
            while offset < len(data):
                size = fixture.struct.unpack_from(">I", data, offset)[0]
                kind, raw = data[offset + 4:offset + 8], data[offset + 8:offset + 8 + size]
                crc = fixture.struct.unpack_from(">I", data, offset + 8 + size)[0]
                self.assertEqual(fixture.zlib.crc32(kind + raw), crc)
                if kind == b"IDAT":
                    self.assertEqual(len(fixture.zlib.decompress(raw)), (1 + width * 4) * width)
                offset += 12 + size

    def fontconfig(self):
        cache = self.root / "xdg-cache/fontconfig"
        cache.mkdir()
        (cache / "CACHEDIR.TAG").write_text("Signature: 8a477f597d28d172789f06886806bc55\n")
        (cache / "81d2a4f31cdac6f64daf4cb236910c86-x86_64.cache-12").write_bytes(b"disposable cache bytes")
        return cache

    def test_fontconfig_links_metadata_only_never_followed_or_read(self):
        cache = self.fontconfig()
        with tempfile.TemporaryDirectory(prefix="stage8-cache-target-", dir=fixture.ARTIFACTS) as target:
            target = Path(target)
            sentinel = target / "outside-sentinel"
            sentinel.write_bytes(b"owned outside target must not be read via cache links")
            (cache / "81d2a4f31cdac6f64daf4cb236910c86-x86_64.cache-9").symlink_to("81d2a4f31cdac6f64daf4cb236910c86-x86_64.cache-12")
            (cache / "outside-file").symlink_to(sentinel)
            (cache / "outside-directory").symlink_to(target, target_is_directory=True)
            (cache / "dangling").symlink_to(target / "absent")
            (cache / "cycle").symlink_to("cycle")
            before = fixture.inventory(self.root)
            read = fixture.read_regular
            scandir = fixture.os.scandir

            def protected_reads_only(path):
                self.assertNotIn(cache, path.parents, "cache content must not be read")
                self.assertNotIn(target, path.parents, "link target must not be read")
                return read(path)

            def owned_directories_only(path):
                path = Path(path)
                self.assertFalse(path.is_symlink(), "never traverse a symlink directory")
                self.assertNotEqual(path, target)
                return scandir(path)

            with mock.patch.object(fixture, "read_regular", protected_reads_only), mock.patch.object(fixture.os, "scandir", owned_directories_only):
                result = fixture.check(self.root)
            self.assertEqual(result["after_sha256"], before)
            records = result["runtime_cache"]
            self.assertTrue(records["metadata_only"])
            self.assertEqual(records["entry_count"], 8)  # root, tag, data, five links
            links = [entry for entry in records["entries"] if entry["type"] == "symlink"]
            self.assertEqual(len(links), 5)
            self.assertEqual(next(entry for entry in links if entry["path"].endswith("outside-file"))["link_target_sha256"], fixture.digest(fixture.os.fsencode(str(sentinel))))
            self.assertEqual(sentinel.read_bytes(), b"owned outside target must not be read via cache links")

    def test_valid_cache_cannot_mask_changed_protected_canary(self):
        cache = self.fontconfig()
        (cache / "compatibility-link").symlink_to("nonexistent-target")
        (self.root / "canaries/outside-server.txt").write_text("modified protected data")
        with self.assertRaisesRegex(ValueError, "Protected canary changed"):
            fixture.check(self.root)

    def test_cache_roots_and_noncache_namespaces_reject_symlinks(self):
        for relative in ["xdg-cache", "xdg-cache/fontconfig", "xdg-cache/mesa_shader_cache"]:
            with self.subTest(relative=relative):
                path = self.root / relative
                if relative == "xdg-cache":
                    path.rmdir()  # empty directory owned by this test only
                path.symlink_to(self.root / "canaries", target_is_directory=True)
                try:
                    with self.assertRaisesRegex(ValueError, "real directory"):
                        fixture.check(self.root)
                finally:
                    path.unlink()
                    if relative == "xdg-cache":
                        path.mkdir()
        for relative in ["home/link", "canaries/link", "servers/paper/world/link", "xdg-config/link"]:
            with self.subTest(relative=relative):
                path = self.root / relative
                path.symlink_to(self.root / "canaries/outside-server.txt")
                try:
                    with self.assertRaisesRegex(ValueError, "symlink"):
                        fixture.check(self.root)
                finally:
                    path.unlink()

    def test_special_files_and_unknown_runtime_cache_rejected(self):
        for relative in ["servers/paper/unsafe-fifo", "xdg-cache/fontconfig/unsafe-fifo"]:
            with self.subTest(relative=relative):
                path = self.root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                fixture.os.mkfifo(path)
                try:
                    with self.assertRaisesRegex(ValueError, "special file"):
                        fixture.check(self.root)
                finally:
                    path.unlink()
        unknown = self.root / "xdg-cache/unknown-cache"
        unknown.mkdir()
        with self.assertRaisesRegex(ValueError, "namespace"):
            fixture.check(self.root)

    def test_observed_mesa_cache_is_metadata_only_and_link_free(self):
        cache = self.root / "xdg-cache/mesa_shader_cache"
        (cache / "b4").mkdir(parents=True)
        (cache / "index").write_bytes(b"test GPU index")
        (cache / "b4/33cf019b04d1d47ffccf1e580ee1d4d0c838a21a9c694398fc8ec6e457b876").write_bytes(b"shader fixture")
        self.assertEqual(fixture.check(self.root)["runtime_cache"]["entry_count"], 4)
        (cache / "bad-link").symlink_to(self.root / "canaries/outside-server.txt")
        with self.assertRaisesRegex(ValueError, "runtime-cache symlink"):
            fixture.check(self.root)

    def test_marker_and_manifest_links_are_rejected_before_read(self):
        for name in ["fixture-owner.json", "manifest.json"]:
            with self.subTest(name=name):
                path = self.root / name
                original = path.read_bytes()
                path.unlink()
                path.symlink_to(self.root / "canaries/outside-server.txt")
                try:
                    with self.assertRaisesRegex(ValueError, "symlink/special"):
                        fixture.check(self.root)
                finally:
                    path.unlink()
                    path.write_bytes(original)

    def export_inputs(self, core):
        # Independent tiny MR index + exact fixture bytes, no Rust writer and
        # no call to the verifier's source-enumeration algorithm.
        server, folder, names = {
            "paper": ("paper", "plugins", ["enabled.jar", "disabled.jar.disabled", "bundle.zip.disabled"]),
            "fabric": ("fabric", "mods", ["enabled.jar", "disabled.jar.disabled"]),
        }[core]
        payloads, artifacts = {}, []
        for name in names:
            relative = f"{folder}/{name}"
            data = (self.root / "servers" / server / relative).read_bytes()
            payloads["server-overrides/" + relative] = data
            artifacts.append({"path": relative, "fileSize": len(data),
                              "hashes": {algorithm: hashlib.new(algorithm, data).hexdigest() for algorithm in ["sha1", "sha512"]}})
        return {"formatVersion": 1, "game": "minecraft", "files": [],
                "mcsm": {"core": core, "artifacts": artifacts}}, payloads

    def export_archive(self, index, payloads):
        name = f"servers/exports/test-{fixture.uuid.uuid4().hex}.mrpack"
        fixture.write(self.root, name, fixture.zip_bytes([
            ("modrinth.index.json", json.dumps(index)), *payloads.items()]))
        return self.root / name

    def test_export_verifier_valid_paper_three_fabric_two_and_nonartifacts_ignored(self):
        for core, expected, folder in [("paper", 3, "plugins"), ("fabric", 2, "mods")]:
            with self.subTest(core=core):
                directory = self.root / "servers" / core / folder
                (directory / "README.txt").write_text("Not an export artifact")
                (directory / "configs").mkdir()
                index, payloads = self.export_inputs(core)
                result = fixture.verify_export(self.root, self.export_archive(index, payloads))
                self.assertEqual(result["artifacts"], expected)
                self.assertTrue(result["crc_hash_bytes_ok"])

    def test_export_verifier_rejects_duplicate_index_with_omission_same_list_length(self):
        index, payloads = self.export_inputs("paper")
        artifacts = index["mcsm"]["artifacts"]
        omitted = artifacts[-1]["path"]
        artifacts[-1] = copy.deepcopy(artifacts[0])
        del payloads["server-overrides/" + omitted]
        self.assertEqual(len(artifacts), 3)  # Reviewer repro: count is unchanged.
        archive = self.export_archive(index, payloads)
        with fixture.zipfile.ZipFile(archive) as check:
            self.assertEqual(len(check.namelist()), len(set(check.namelist())))
            self.assertIsNone(check.testzip())
        with self.assertRaisesRegex(ValueError, "Duplicate indexed artifact"):
            fixture.verify_export(self.root, archive)

    def test_export_verifier_rejects_dropped_source_artifact(self):
        index, payloads = self.export_inputs("fabric")
        omitted = index["mcsm"]["artifacts"].pop()["path"]
        del payloads["server-overrides/" + omitted]
        with self.assertRaisesRegex(ValueError, "omitted an artifact"):
            fixture.verify_export(self.root, self.export_archive(index, payloads))

    def test_export_verifier_rejects_foreign_paths_and_extra_zip_members(self):
        for relative in ["plugins/../server.properties", "mods/enabled.jar", "plugins/absent.jar"]:
            with self.subTest(relative=relative):
                index, payloads = self.export_inputs("paper")
                index["mcsm"]["artifacts"][0]["path"] = relative
                with self.assertRaisesRegex(ValueError, "actual source inventory"):
                    fixture.verify_export(self.root, self.export_archive(index, payloads))
        index, payloads = self.export_inputs("paper")
        payloads["server-overrides/server.properties"] = b"must not leak"
        with self.assertRaisesRegex(ValueError, "ZIP differs from exact"):
            fixture.verify_export(self.root, self.export_archive(index, payloads))

    def test_export_verifier_rejects_substitution_even_with_matching_crc_index_hashes(self):
        index, payloads = self.export_inputs("paper")
        artifact = index["mcsm"]["artifacts"][0]
        data = b"substituted bytes with internally consistent index and CRC"
        payloads["server-overrides/" + artifact["path"]] = data
        artifact["fileSize"] = len(data)
        artifact["hashes"] = {algorithm: hashlib.new(algorithm, data).hexdigest() for algorithm in ["sha1", "sha512"]}
        with self.assertRaisesRegex(ValueError, "actual fixture artifact bytes"):
            fixture.verify_export(self.root, self.export_archive(index, payloads))

    def test_export_verifier_never_follows_source_folder_or_file_links(self):
        index, payloads = self.export_inputs("paper")
        archive = self.export_archive(index, payloads)
        with tempfile.TemporaryDirectory(prefix="stage8-export-target-", dir=fixture.ARTIFACTS) as target:
            target = Path(target)
            (target / "enabled.jar").write_bytes(payloads["server-overrides/plugins/enabled.jar"])
            for relative in ["plugins", "plugins/enabled.jar"]:
                with self.subTest(relative=relative):
                    source = self.root / "servers/paper" / relative
                    saved = source.with_name(source.name + ".test-owned-original")
                    source.rename(saved)
                    destination = target if relative == "plugins" else target / "enabled.jar"
                    source.symlink_to(destination, target_is_directory=relative == "plugins")
                    read = fixture.read_regular

                    def no_external_read(path):
                        self.assertNotIn(target, path.parents)
                        self.assertNotEqual(path, destination)
                        return read(path)

                    try:
                        with mock.patch.object(fixture, "read_regular", no_external_read):
                            with self.assertRaisesRegex(ValueError, "[Ss]ymlink"):
                                fixture.verify_export(self.root, archive)
                    finally:
                        source.unlink()
                        saved.rename(source)

    def test_export_verifier_rejects_archive_links_and_nonregular_archives(self):
        index, payloads = self.export_inputs("paper")
        original = self.export_archive(index, payloads)
        link = original.with_name("linked.mrpack")
        link.symlink_to(original)
        with self.assertRaisesRegex(ValueError, "[Ss]ymlink"):
            fixture.verify_export(self.root, link)
        fifo = original.with_name("special.mrpack")
        fixture.os.mkfifo(fifo)
        with self.assertRaisesRegex(ValueError, "regular file"):
            fixture.verify_export(self.root, fifo)


if __name__ == "__main__":
    unittest.main()
