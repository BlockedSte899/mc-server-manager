#!/usr/bin/env python3
"""Run pinned cargo-packager with an owned, correctly permissioned AppRun.

0.11.8 downloads AppRun with mode 0764, then plain `cp` creates AppDir/AppRun
with mode 0744 under the usual umask. appimagetool correctly rejects that.
Preseed ONLY that helper, from the exact same upstream HTTPS URL, as 0755.
Use a private per-run cache: never chmod or trust an ambient user cache.
The other bundling helpers are still downloaded by cargo-packager itself.
"""

from pathlib import Path
import os
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request


APPRUN_URL = (
    "https://github.com/tauri-apps/binary-releases/"
    "releases/download/apprun-old/AppRun-x86_64"
)
MAX_APPRUN_BYTES = 64 * 1024 * 1024


class HttpsOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        if urllib.parse.urlsplit(newurl).scheme != "https":
            raise ValueError("AppRun download redirected away from HTTPS")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


def download_apprun(destination):
    # No new URL/trust source compared with pinned packager. Upstream 0.11.8
    # supplies no AppRun checksum; do not pretend this adds content verification.
    opener = urllib.request.build_opener(HttpsOnly())
    with opener.open(APPRUN_URL, timeout=60) as response:
        if urllib.parse.urlsplit(response.geturl()).scheme != "https":
            raise ValueError("AppRun download must use HTTPS")
        length = response.headers.get("Content-Length")
        expected = None if length is None else int(length)
        if expected is not None and not 0 < expected <= MAX_APPRUN_BYTES:
            raise ValueError("Invalid AppRun download content length")
        with destination.open("xb") as output:
            remaining = MAX_APPRUN_BYTES
            while True:
                chunk = response.read(min(remaining + 1, 1024 * 1024))
                if not chunk:
                    break
                if len(chunk) > remaining:
                    raise ValueError("AppRun download exceeds size limit")
                output.write(chunk)
                remaining -= len(chunk)
            if remaining == MAX_APPRUN_BYTES:
                raise ValueError("AppRun download is empty")
            if expected is not None and MAX_APPRUN_BYTES - remaining != expected:
                raise ValueError("AppRun download content length mismatch")
            os.fchmod(output.fileno(), 0o755)


def package(config, cache_parent):
    cache_parent = Path(cache_parent)
    if cache_parent.is_symlink():
        raise ValueError("Packaging cache parent must not be a symlink")
    # A separate invocation or CARGO_TARGET_DIR need not have created target/.
    # Do not chmod an existing directory or replace any existing file.
    cache_parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    # TemporaryDirectory creates an exclusive 0700 root, even with a permissive
    # caller umask. Only the child packager sees this XDG_CACHE_HOME.
    with tempfile.TemporaryDirectory(prefix="packager-tools-", dir=cache_parent) as cache:
        tools = Path(cache) / ".cargo-packager" / "AppImage"
        tools.mkdir(parents=True)
        download_apprun(tools / "AppRun-x86_64")
        result = subprocess.run(
            # Set umask only in the child shell, without preexec_fn or a
            # version-specific Popen keyword. "$@" preserves argument boundaries.
            ["bash", "-c", 'umask 022; exec "$@"', "linux-packager",
             "cargo", "packager", "--release", "--config", str(config)],
            env={**os.environ, "XDG_CACHE_HOME": cache},
            # Plain cp must preserve all three execute bits even if the caller
            # uses umask 0077. This affects release staging, not user data.
            check=False,
        )
        return result.returncode if result.returncode >= 0 else 128 - result.returncode


def main():
    if len(sys.argv) != 2:
        raise ValueError("Usage: run-linux-packager.py GENERATED_CONFIG")
    root = Path(__file__).resolve().parent.parent
    return package(Path(sys.argv[1]).resolve(strict=True), root / "target")


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError) as error:
        print(f"Linux packaging: {error}", file=sys.stderr)
        sys.exit(1)
