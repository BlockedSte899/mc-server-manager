#!/usr/bin/env python3
"""Add rename relationship fields to pinned cargo-packager0.11.8's generated DEB.

No extraction, installation or maintainer-script execution. Input is unchanged,
output must not exist. Only control.tar.gz changes; all other ar members are
copied byte-for-byte. Strictly reject unknown/duplicate archive layout/fields.
"""
import argparse
import gzip
import io
from pathlib import Path
import tarfile


def control_archive(data):
    with gzip.GzipFile(fileobj=io.BytesIO(data)) as stream:
        raw = stream.read(4 * 1024 * 1024 + 1)
    if len(raw) > 4 * 1024 * 1024:
        raise ValueError("Control archive too large")
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as archive:
        members = archive.getmembers()
        controls = [m for m in members if m.name.removeprefix("./") == "control"]
        if len(controls) != 1 or not controls[0].isfile():
            raise ValueError("Expected exactly one regular control file")
        control = controls[0]
        text = archive.extractfile(control).read().decode()
        fields = {}
        for line in text.splitlines():
            if line and not line[0].isspace():
                key, sep, value = line.partition(":")
                if not sep or key in fields:
                    raise ValueError("Duplicate/invalid control field")
                fields[key] = value.strip()
        if fields.get("Package") != "brassmc":
            raise ValueError("Not a BrassMC package")
        version = fields.get("Version", "")
        if len(version.split(".")) != 3 or not all(p.isascii() and p.isdecimal() for p in version.split(".")):
            raise ValueError("Expected numeric workspace version")
        if any(k in fields for k in ("Breaks", "Replaces", "Provides")):
            raise ValueError("Relationship fields already present")
        text = text.rstrip("\n") + (
            "\nBreaks: mc-server-manager (<= 2.0.0), zincmc (<= 2.0.0)"
            "\nReplaces: mc-server-manager (<= 2.0.0), zincmc (<= 2.0.0)"
            f"\nProvides: mc-server-manager (= {version}), zincmc (= {version})\n"
        )
        result = io.BytesIO()
        with tarfile.open(fileobj=result, mode="w", format=tarfile.GNU_FORMAT) as output:
            for member in members:
                body = text.encode() if member is control else (
                    archive.extractfile(member).read() if member.isfile() else None)
                if member is control:
                    member.size = len(body)
                output.addfile(member, io.BytesIO(body) if body is not None else None)
    return gzip.compress(result.getvalue(), mtime=0)


def rewrite(source, destination):
    source, destination = Path(source), Path(destination)
    # Parse sizes first; never extract filenames or follow archive links.
    entries = []
    with source.open("rb") as stream:
        if stream.read(8) != b"!<arch>\n":
            raise ValueError("Not a Debian ar archive")
        while header := stream.read(60):
            if len(header) != 60 or header[-2:] != b"`\n":
                raise ValueError("Invalid ar header")
            name = header[:16].decode("ascii").strip().removesuffix("/")
            size = int(header[48:58].decode("ascii").strip())
            if size < 0 or stream.tell() + size > source.stat().st_size:
                raise ValueError("Invalid ar size")
            entries.append((header, name, stream.tell(), size))
            stream.seek(size + size % 2, 1)
        if [e[1] for e in entries] != ["debian-binary", "control.tar.gz", "data.tar.gz"]:
            raise ValueError("Unsupported pinned DEB layout")
        stream.seek(entries[0][2])
        if stream.read(entries[0][3]) != b"2.0\n":
            raise ValueError("Invalid Debian format")
        _, _, offset, length = entries[1]
        if length > 4 * 1024 * 1024:
            raise ValueError("Control archive too large")
        stream.seek(offset)
        replacement = control_archive(stream.read(length))
        with destination.open("xb") as output:
            output.write(b"!<arch>\n")
            for header, name, offset, size in entries:
                if name == "control.tar.gz":
                    output.write(header[:48] + str(len(replacement)).encode().ljust(10) + header[58:])
                    output.write(replacement)
                    if len(replacement) % 2:
                        output.write(b"\n")
                else:
                    output.write(header)
                    stream.seek(offset)
                    remaining = size
                    while remaining:
                        part = stream.read(min(1024 * 1024, remaining))
                        if not part:
                            raise ValueError("Truncated input")
                        output.write(part)
                        remaining -= len(part)
                    if size % 2:
                        output.write(b"\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    rewrite(args.source, args.destination)
