#!/usr/bin/env python3
"""Derive assets from the exact user-approved app/icons/approved-brass-a.png.

python3 scripts/gen_icons.py [output-directory] [--check]
Default output: app/icons. --check never writes. Pixel coverage is area sampled
in premultiplied space at non-integral scales, then stored as straight RGBA.
Transparent pixels are black, never white-matted. Source-logo.svg is historical
and is deliberately not generated/overwritten.
"""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import zlib

SOURCE = Path(__file__).resolve().parent.parent / "app/icons/approved-brass-a.png"
SOURCE_SHA = "13886ec3650977e4d565c1d7ed565d295a48211f13c7fe3bb4b7c9f103ed4d90"


def read_source():
    raw = SOURCE.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SOURCE_SHA:
        raise ValueError("Approved Brass A changed; do not silently reinterpret")
    at, compressed = 8, bytearray()
    palette, alpha, depth, color = b"", b"", 0, 0
    while at < len(raw):
        length = struct.unpack(">I", raw[at:at+4])[0]
        tag, data = raw[at+4:at+8], raw[at+8:at+8+length]
        if zlib.crc32(tag + data) & 0xffffffff != struct.unpack(">I", raw[at+8+length:at+12+length])[0]:
            raise ValueError("PNG CRC mismatch")
        if tag == b"IHDR":
            width, height, depth, color, compression, filtering, interlace = struct.unpack(">IIBBBBB", data)
            if (width, height, depth, color, compression, filtering, interlace) != (16, 16, 4, 3, 0, 0, 0):
                raise ValueError("Expected approved 16x16 indexed4 input")
        if tag == b"PLTE":
            palette = data
        if tag == b"tRNS":
            alpha = data
        if tag == b"IDAT":
            compressed.extend(data)
        at += length + 12
    data = zlib.decompress(compressed)
    stride, bpp = 8, 1
    rows, previous, at = [], [0] * stride, 0
    def paeth(a, b, c):
        p = a + b - c
        return min((a, b, c), key=lambda x: abs(p - x))
    for _ in range(16):
        kind = data[at]
        row = list(data[at+1:at+1+stride])
        at += stride + 1
        for i in range(stride):
            a, b, c = row[i-bpp] if i >= bpp else 0, previous[i], previous[i-bpp] if i >= bpp else 0
            predictor = [0, a, b, (a+b)//2, paeth(a, b, c)][kind]
            row[i] = (row[i] + predictor) % 256
        indices = [n for byte in row for n in (byte >> 4, byte & 15)]
        pixels = []
        for index in indices:
            rgb = tuple(palette[index*3:index*3+3])
            a = alpha[index] if index < len(alpha) else 255
            pixels.append((*rgb, a) if a else (0, 0, 0, 0))
        rows.append(tuple(pixels))
        previous = row
    return raw, tuple(rows)


SOURCE_BYTES, GRID = read_source()
SIZES = (16, 20, 24, 32, 48, 64, 128, 256, 512, 1024)


def rgba(size, grid=GRID):
    cells = len(grid)
    pixels = bytearray()
    # Exact integer area weights avoid white/dark halos and float instability.
    for y in range(size):
        for x in range(size):
            total = 0
            channels = [0, 0, 0]
            for sy in range(y * cells // size, min(cells, (y * cells + cells - 1) // size + 1)):
                wy = max(0, min((y + 1) * cells, (sy + 1) * size) - max(y * cells, sy * size))
                for sx in range(x * cells // size, min(cells, (x * cells + cells - 1) // size + 1)):
                    wx = max(0, min((x + 1) * cells, (sx + 1) * size) - max(x * cells, sx * size))
                    pixel = grid[sy][sx]
                    if pixel[3]:
                        weight = wx * wy * pixel[3]
                        total += weight
                        for c, value in enumerate(pixel[:3]):
                            channels[c] += value * weight
            pixels.extend([*(round(c / total) if total else 0 for c in channels),
                           round(total / (cells * cells))])
    return bytes(pixels)


def png(size, pixels):
    def chunk(tag, data):
        return (struct.pack(">I", len(data)) + tag + data
                + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF))
    raw = b"".join(b"\0" + pixels[y*size*4:(y+1)*size*4] for y in range(size))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))


def svg():
    lines = ['<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 16 16" shape-rendering="crispEdges">',
             '<title>BrassMC — exact approved A pixels</title>']
    for y, row in enumerate(GRID):
        x = 0
        while x < 16:
            symbol = row[x]
            end = x + 1
            while end < 16 and row[end] == symbol:
                end += 1
            if symbol[3]:
                color = "#%02x%02x%02x" % symbol[:3]
                opacity = "" if symbol[3] == 255 else f' fill-opacity="{symbol[3]/255:.9f}"'
                lines.append(f'<rect x="{x}" y="{y}" width="{end-x}" height="1" fill="{color}"{opacity}/>')
            x = end
    return ("\n".join(lines) + "\n</svg>\n").encode()


def assets():
    images = {s: png(s, rgba(s)) for s in SIZES}
    output = {f"{s}x{s}.png": data for s, data in images.items()}
    output.update({"icon.svg": svg(), "icon.png": images[512],
                   "128x128@2x.png": images[256], "approved-brass-a.png": SOURCE_BYTES})
    # Crop ONLY provably transparent margins. The approved source is unchanged;
    # the panel still owns the final display size. Resample in premultiplied
    # space then encode straight RGBA / network-order ARGB as before.
    occupied = [(x, y) for y, row in enumerate(GRID) for x, p in enumerate(row) if p[3]]
    left, right = min(x for x, y in occupied), max(x for x, y in occupied) + 1
    top, bottom = min(y for x, y in occupied), max(y for x, y in occupied) + 1
    assert right - left == bottom - top
    assert all(not p[3] for y, row in enumerate(GRID) for x, p in enumerate(row)
               if not (left <= x < right and top <= y < bottom))
    tray_pixels = rgba(64, tuple(row[left:right] for row in GRID[top:bottom]))
    output["tray.png"] = png(64, tray_pixels)
    ico_sizes = (16, 24, 32, 48, 64, 128, 256)
    header = struct.pack("<HHH", 0, 1, len(ico_sizes))
    entries = bytearray()
    offset = 6 + 16 * len(ico_sizes)
    for s in ico_sizes:
        entries.extend(struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(images[s]), offset))
        offset += len(images[s])
    output["icon.ico"] = header + entries + b"".join(images[s] for s in ico_sizes)
    icns_types = ((b"icp4", 16), (b"icp5", 32), (b"icp6", 64),
                  (b"ic07", 128), (b"ic08", 256), (b"ic09", 512),
                  (b"ic10", 1024), (b"ic11", 32), (b"ic12", 64),
                  (b"ic13", 256), (b"ic14", 512))
    body = b"".join(tag + struct.pack(">I", len(images[s]) + 8) + images[s]
                    for tag, s in icns_types)
    output["icon.icns"] = b"icns" + struct.pack(">I", len(body) + 8) + body
    pixels = tray_pixels
    output["tray.argb"] = bytes(c for r, g, b, a in zip(*[iter(pixels)]*4) for c in (a, r, g, b))
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", nargs="?", type=Path, default=Path("app/icons"))
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    output = assets()
    manifest = {name: hashlib.sha256(data).hexdigest() for name, data in sorted(output.items())}
    output["SHA256SUMS.json"] = (json.dumps(manifest, indent=2) + "\n").encode()
    for name, data in output.items():
        path = args.output.parent / "tray.argb" if name == "tray.argb" else args.output / name
        if args.check:
            if not path.is_file() or path.read_bytes() != data:
                raise ValueError(f"Asset differs: {path}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
    print(f"BrassMC approved A: {len(output)} assets {'verified' if args.check else 'written'}")


if __name__ == "__main__":
    main()
