#!/usr/bin/env python3
"""Optional schema lint, using jsonschema from the locked Nix development shell.

Fetch only the public upstream schema pinned to the CLI source tag. No app
source or credential is transmitted. Also usable offline with --schema PATH.
"""
import argparse
import hashlib
import json
from pathlib import Path
from urllib.request import urlopen

import jsonschema

ROOT = Path(__file__).resolve().parent.parent
URL = "https://raw.githubusercontent.com/crabnebula-dev/cargo-packager/cargo-packager-v0.11.8/crates/packager/schema.json"
SCHEMA_SHA256 = "be2dacde535cf7f563791bb54967335006c3681641ec1bb8336eccc60511051b"


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--schema", type=Path)
    parser.add_argument("--generated", type=Path, action="append", default=[])
    args = parser.parse_args()
    if args.schema:
        raw = args.schema.read_bytes()
    else:
        with urlopen(URL, timeout=30) as response:
            raw = response.read(1_000_000)
    if hashlib.sha256(raw).hexdigest() != SCHEMA_SHA256:
        raise ValueError("Pinned upstream schema bytes changed")
    schema = json.loads(raw)
    jsonschema.Draft7Validator.check_schema(schema)
    validator = jsonschema.Draft7Validator(schema)
    print("cargo-packager 0.11.8 schema SHA256", hashlib.sha256(raw).hexdigest())
    for platform in ("linux", "windows"):
        template = json.loads((ROOT / f"packaging/packager-{platform}.json").read_text())
        validator.validate(template)
        generated = ROOT / f"target/package-config/{platform}.json"
        if generated.is_file():
            validator.validate(json.loads(generated.read_text()))
        print(platform, "template/generated-if-present: schema PASS (not bundle build)")
    for path in args.generated:
        value = json.loads(path.read_text())
        validator.validate(value)
        if "nsis" in value:
            icon = Path(value["nsis"]["installerIcon"])
            if not icon.is_absolute() or not icon.is_file():
                raise ValueError("Generated NSIS installerIcon must be an existing absolute path")
        print(path, "actual generated config: schema PASS (not native installer)")


if __name__ == "__main__":
    main()
