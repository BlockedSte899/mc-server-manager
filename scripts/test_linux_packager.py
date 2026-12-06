"""Offline regressions; only inert helper bytes and a fixture cargo are used."""
import importlib.util
import io
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import urllib.error
import urllib.request

sys.dont_write_bytecode = True
ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location(
    "linux_packager", Path(__file__).with_name("run-linux-packager.py")
)
packager = importlib.util.module_from_spec(spec)
spec.loader.exec_module(packager)
PAYLOAD = b"inert AppRun fixture; never executed\n"


class Response(io.BytesIO):
    headers = {}

    def geturl(self):
        return packager.APPRUN_URL


@unittest.skipUnless(sys.platform == "linux", "Linux bundling helper")
class LinuxPackager(unittest.TestCase):
    def setUp(self):
        scratch = ROOT / ".opencode" / "tmp"
        scratch.mkdir(parents=True, exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(prefix="test-linux-packager-", dir=scratch)
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.opener = mock.Mock()
        self.opener.open.side_effect = lambda *a, **kw: Response(PAYLOAD)
        patch = mock.patch.object(
            packager.urllib.request, "build_opener", return_value=self.opener
        )
        patch.start()
        self.addCleanup(patch.stop)

    def test_reproduces_pinned_download_mode_and_plain_cp_failure(self):
        source = self.root / "AppRun-x86_64"
        source.write_bytes(PAYLOAD)
        source.chmod(0o764)  # Exact pinned upstream source mode.
        dest = self.root / "AppRun"
        subprocess.run(
            ["bash", "-c", 'umask 022; exec "$@"', "fixture",
             "cp", str(source), str(dest)],
            check=True,
        )
        self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o744)
        self.assertEqual(dest.read_bytes(), PAYLOAD)

    def test_download_uses_exact_upstream_https_bytes_and_exact_mode(self):
        dest = self.root / "AppRun"
        packager.download_apprun(dest)
        self.assertEqual(dest.read_bytes(), PAYLOAD)
        self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o755)
        self.opener.open.assert_called_once_with(packager.APPRUN_URL, timeout=60)

    def test_download_refuses_existing_regular_file_and_symlink(self):
        canary = self.root / "canary"
        canary.write_bytes(b"unchanged")
        dest = self.root / "AppRun"
        for linked in [False, True]:
            if linked:
                dest.symlink_to(canary)
            else:
                dest.write_bytes(b"existing")
            with self.assertRaises(FileExistsError):
                packager.download_apprun(dest)
            self.assertEqual(canary.read_bytes(), b"unchanged")
            self.assertEqual(dest.read_bytes(), b"unchanged" if linked else b"existing")
            dest.unlink()

    def test_empty_oversized_and_failed_downloads_do_not_launch_packager(self):
        for payload in [b"", b"too long"]:
            self.opener.open.side_effect = lambda *a, **kw: Response(payload)
            with mock.patch.object(packager, "MAX_APPRUN_BYTES", 4):
                with mock.patch.object(packager.subprocess, "run") as run:
                    with self.assertRaises(ValueError):
                        packager.package("config", self.root)
                    run.assert_not_called()
            self.assertEqual(list(self.root.iterdir()), [])
        self.opener.open.side_effect = urllib.error.URLError("offline fixture")
        with mock.patch.object(packager.subprocess, "run") as run:
            with self.assertRaises(urllib.error.URLError):
                packager.package("config", self.root)
            run.assert_not_called()
        self.assertEqual(list(self.root.iterdir()), [])

    def test_redirect_rejects_non_https_before_following(self):
        handler = packager.HttpsOnly()
        req = urllib.request.Request(packager.APPRUN_URL)
        for url in ["http://example.invalid/AppRun", "file:///owned", "ftp://invalid/a"]:
            with self.assertRaisesRegex(ValueError, "away from HTTPS"):
                handler.redirect_request(req, None, 302, "Found", {}, url)
        redirected = handler.redirect_request(
            req, None, 302, "Found", {}, "https://example.invalid/AppRun"
        )
        self.assertEqual(redirected.full_url, "https://example.invalid/AppRun")

    def test_non_https_response_is_rejected_without_staging(self):
        response = Response(PAYLOAD)
        response.geturl = lambda: "http://example.invalid/AppRun"
        self.opener.open.side_effect = None
        self.opener.open.return_value = response
        with self.assertRaisesRegex(ValueError, "must use HTTPS"):
            packager.download_apprun(self.root / "AppRun")
        self.assertEqual(list(self.root.iterdir()), [])

    def test_incomplete_or_invalid_content_length_never_reaches_packager(self):
        for length in ["1", str(len(PAYLOAD) + 1), "0", "-1", "invalid",
                       str(packager.MAX_APPRUN_BYTES + 1)]:
            response = Response(PAYLOAD)
            response.headers = {"Content-Length": length}
            self.opener.open.side_effect = None
            self.opener.open.return_value = response
            with mock.patch.object(packager.subprocess, "run") as run:
                with self.assertRaises(ValueError):
                    packager.package("config", self.root)
                run.assert_not_called()
            self.assertEqual(list(self.root.iterdir()), [])

    def test_exact_content_length_is_accepted(self):
        response = Response(PAYLOAD)
        response.headers = {"Content-Length": str(len(PAYLOAD))}
        self.opener.open.side_effect = None
        self.opener.open.return_value = response
        dest = self.root / "AppRun"
        packager.download_apprun(dest)
        self.assertEqual(dest.read_bytes(), PAYLOAD)
        self.assertEqual(stat.S_IMODE(dest.stat().st_mode), 0o755)

    def fixture_cargo(self):
        bindir = self.root / "fixture-bin"
        bindir.mkdir()
        cargo = bindir / "cargo"
        cargo.write_text("""#!/usr/bin/env python3
import json, os, pathlib, stat, subprocess, sys
assert sys.argv[1:4] == ["packager", "--release", "--config"]
config = pathlib.Path(sys.argv[4])
cache = pathlib.Path(os.environ["XDG_CACHE_HOME"])
source = cache / ".cargo-packager/AppImage/AppRun-x86_64"
assert stat.S_IMODE(cache.stat().st_mode) == 0o700
assert stat.S_IMODE(source.stat().st_mode) == 0o755
appdir = config.parent / "fixture.AppDir"
appdir.mkdir()
# Same operation/order as pinned appimage.sh; never execute the payload.
subprocess.run(["cp", str(source), str(appdir / "AppRun")], check=True)
assert stat.S_IMODE((appdir / "AppRun").stat().st_mode) == 0o755
assert (appdir / "AppRun").read_bytes() == source.read_bytes()
(config.parent / "observed.json").write_text(json.dumps({
    "cache": str(cache), "argv": sys.argv[1:], "arch": os.environ["ARCH_CANARY"]
}))
sys.exit(int(config.read_text()))
""")
        cargo.chmod(0o755)
        return bindir

    def test_cold_warm_and_symlink_ambient_caches_are_ignored_and_untouched(self):
        bindir = self.fixture_cargo()
        ambient = self.root / "ambient"
        helper = ambient / ".cargo-packager/AppImage/AppRun-x86_64"
        helper.parent.mkdir(parents=True)
        canary = self.root / "canary"
        canary.write_bytes(b"do not read or chmod")
        canary.chmod(0o600)
        for scenario in ["cold", "warm", "symlink"]:
            with self.subTest(scenario=scenario):
                if scenario == "warm":
                    helper.write_bytes(b"ambient invalid cache")
                    helper.chmod(0o744)
                elif scenario == "symlink":
                    helper.unlink()
                    helper.symlink_to(canary)
                work = self.root / scenario
                work.mkdir()
                config = work / "config with spaces.json"
                config.write_text("0")
                with mock.patch.dict(os.environ, {
                    "PATH": str(bindir) + os.pathsep + os.environ["PATH"],
                    "XDG_CACHE_HOME": str(ambient),
                    "ARCH_CANARY": "preserved",
                }):
                    previous = os.umask(0o077)
                    try:
                        self.assertEqual(packager.package(config, work), 0)
                    finally:
                        os.umask(previous)
                    self.assertEqual(os.environ["XDG_CACHE_HOME"], str(ambient))
                observed = json.loads((work / "observed.json").read_text())
                self.assertFalse(Path(observed["cache"]).exists(), "owned cache cleaned")
                self.assertEqual(observed["argv"], [
                    "packager", "--release", "--config", str(config)
                ])
                self.assertEqual(observed["arch"], "preserved")
                self.assertEqual(canary.read_bytes(), b"do not read or chmod")
                self.assertEqual(stat.S_IMODE(canary.stat().st_mode), 0o600)
                if scenario == "warm":
                    self.assertEqual(helper.read_bytes(), b"ambient invalid cache")
                    self.assertEqual(stat.S_IMODE(helper.stat().st_mode), 0o744)
                elif scenario == "symlink":
                    self.assertTrue(helper.is_symlink())
                else:
                    self.assertFalse(helper.exists())

    def test_failure_status_and_signal_are_propagated_and_cache_is_cleaned(self):
        for status, expected in [(42, 42), (-15, 143)]:
            with mock.patch.object(
                packager.subprocess, "run", return_value=subprocess.CompletedProcess([], status)
            ):
                self.assertEqual(packager.package("config", self.root), expected)
            self.assertEqual(list(self.root.iterdir()), [])
        with mock.patch.object(
            packager.subprocess, "run", side_effect=OSError("fixture launch failure")
        ):
            with self.assertRaises(OSError):
                packager.package("config", self.root)
        self.assertEqual(list(self.root.iterdir()), [])

    def test_missing_cache_parent_is_created_without_using_cargo_target_dir(self):
        parent = self.root / "missing" / "target"
        with mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": str(self.root / "elsewhere")}):
            with mock.patch.object(
                packager.subprocess, "run", return_value=subprocess.CompletedProcess([], 0)
            ) as run:
                self.assertEqual(packager.package("config", parent), 0)
        self.assertTrue(parent.is_dir())
        self.assertEqual(stat.S_IMODE(parent.stat().st_mode), 0o700)
        cache = Path(run.call_args.kwargs["env"]["XDG_CACHE_HOME"])
        self.assertEqual(cache.parent, parent)
        self.assertFalse(cache.exists())
        self.assertEqual(list(parent.iterdir()), [])
        self.assertFalse((self.root / "elsewhere").exists())

    def test_cache_parent_refuses_symlinks_and_existing_files(self):
        outside = self.root / "canary-directory"
        outside.mkdir()
        canary = outside / "unchanged"
        canary.write_bytes(b"unchanged")
        parent = self.root / "cache-parent"
        parent.symlink_to(outside, target_is_directory=True)
        with mock.patch.object(packager, "download_apprun") as download:
            with self.assertRaises(ValueError):
                packager.package("config", parent)
            download.assert_not_called()
        parent.unlink()
        parent.write_bytes(b"existing file")
        with self.assertRaises(FileExistsError):
            packager.package("config", parent)
        self.assertEqual(parent.read_bytes(), b"existing file")
        self.assertEqual(canary.read_bytes(), b"unchanged")
        self.assertEqual(list(outside.iterdir()), [canary])

    def test_child_launch_does_not_require_umask_or_preexec_popen_keywords(self):
        real_run = subprocess.run

        def portable_run(*args, **kwargs):
            self.assertNotIn("umask", kwargs)
            self.assertNotIn("preexec_fn", kwargs)
            return real_run(*args, **kwargs)

        # The real fixture child still must see AppRun0755 under caller umask0077.
        with mock.patch.object(packager.subprocess, "run", side_effect=portable_run):
            self.test_cold_warm_and_symlink_ambient_caches_are_ignored_and_untouched()


if __name__ == "__main__":
    unittest.main()
