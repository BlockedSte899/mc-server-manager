# Third-party asset notices

## Active program artwork — user-approved improved Brass A

The user supplied the ingot (`icons/program-icon3.png`) and explicitly chose
improved A, with its slightly clearer edge/highlight, on2026-11-29.
Exact canonical copy `app/icons/approved-brass-a.png`, SHA256
`13886ec3650977e4d565c1d7ed565d295a48211f13c7fe3bb4b7c9f103ed4d90`.
Author originals, previous approved-program-icon2.png and approved-a.png are
preserved byte-for-byte; no third-party authorship/license is invented.
The deterministic local generator derives app/window/header/tray/PNG/ICO/ICNS/
SVG assets without downloading, inventing third-party provenance or redesigning
the mark. Historical concept A and all root user assets remain unchanged.
See `app/icons/README.md`. The Kanagawa Paper default changes UI chrome only;
the generator never recolors the approved canonical artwork.

## User-supplied core marks

The ten original `app/ui/brands/cores/<core>.svg` files embed unchanged
user-provided `icons/*.svg`. `purpur-small.svg` is a local small-size derivative
of Purpur: only stroke-width1.8→6.0 changes; its12 paths/transforms are identical.
The source paths and SHA256 are recorded in its `manifest.json`; see the adjacent
README for mapping and rendering. The project owner confirmed that they prepared
these SVG variants. The underlying project names and marks belong to their
respective owners; no trademark endorsement or third-party license is implied.
The Lucide/Feather and Simple Icons licenses do not cover these files.

## Lucide 0.460.1 icons (ISC; Feather portions MIT)

`app/ui/icons/*.svg` is a small subset of the official Lucide vector artwork.
Source: https://github.com/lucide-icons/lucide/tree/0.460.1/icons
Tag `0.460.1` resolves to commit `f238fe1b1858d4fbf6b24b1ef89d6822969712ea`.
The previous web UI used lucide-svelte 0.460.1. SquareTerminal and CloudDownload
are the canonical asset names for its TerminalSquare/DownloadCloud aliases.

Only whitespace and `stroke="currentColor"` → `stroke="#000"` were changed;
Slint colorizes the embedded monochrome assets with the selected theme.
Geometry/viewBox/round caps/joins/2px stroke are unchanged. No Lucide runtime or
package dependency is added. All icons are local build-embedded assets.

Full upstream ISC notice and the Feather MIT notice are retained in
[`app/ui/icons/LICENSE`](app/ui/icons/LICENSE), the canonical icon notice block,
and copied **verbatim** to the clearly separated "Third-party icon notices"
appendix in the already-distributed root [`LICENSE`](LICENSE). Existing
AppImage/DEB/RPM, Windows NSIS/both MSI, Nix and loose artifact mappings all carry
that root LICENSE, including these complete notices, without new resources.
This appendix applies only to the icon artwork: it does **not** relicense the
application, which remains **GPL-3.0-only**. The entire original GPL document
remains a byte-identical prefix. Packaging regression tests pin that prefix and
require the root appendix to exactly match the current canonical block, so edits
to upstream notices must be synchronized here before distribution.

The ISC text is from that Lucide commit's LICENSE; Feather MIT text is from
https://github.com/feathericons/feather/blob/v4.29.2/LICENSE.

## DejaVu Sans Mono 2.37 (Bitstream Vera license; DejaVu changes public domain)

`app/ui/fonts/DejaVuSansMono.ttf` is the unmodified regular Book face, embedded by
Slint for the code editor input/gutter only. No default application font changes.
Source/provenance/SHA and coverage limitations: [font README](app/ui/fonts/README.md).
Upstream: https://dejavu-fonts.github.io/ ; locally obtained from an already
installed DejaVu2.37 distribution, not downloaded or installed for this task.
Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved. DejaVu changes are in
public domain. [Canonical full notice](app/ui/fonts/LICENSE) reproduces the face's
own English name-ID13 license, with only final trailing whitespace normalized.
It is copied once into distributed root LICENSE, after the unchanged GPL prefix
and complete Lucide/Feather block, before the separate Monocraft block below.
All existing package LICENSE mappings
therefore include it; no separate runtime font-path/package dependency is needed.
## Monocraft 4.2.1

Unmodified Regular and Bold TTF faces by Idrees Hassan, SIL OFL-1.1.
Canonical full license: `app/ui/fonts/Monocraft-OFL.txt`; also embedded and
readable in Settings > Fonts > Font credits and licenses. No font is sold
separately, modified, renamed or relicensed under the application's GPL.
Official release source: https://github.com/IdreesInc/Monocraft/releases/tag/v4.2.1
The parent acquired the release with user permission; this stage uses only that
local archive. ZIP SHA256:
`897faffbef8cc27fadd0d5aa51872ab5f908e22a89bb8fa5b191366025d503e0`.
Parent acquisition URL:
https://github.com/IdreesInc/Monocraft/releases/download/v4.2.1/Monocraft-ttf.zip
The parent reported the matching GitHub API asset SHA256 above.
Canonical license acquisition URL:
https://raw.githubusercontent.com/IdreesInc/Monocraft/v4.2.1/LICENSE
License SHA256:
`f69c147003e052dbc9d96c40a9f73647e72766cfda95a597b94ed827fe25acb1`.
Both inputs were supplied locally; these URLs are provenance, not network
requests made by this implementation stage. The full canonical OFL is also
copied verbatim into distributed root LICENSE, after unchanged older notices.
Regular SHA256:
`c3906e842d1b7e99947abcc5ae3c8b409abf8cefd1006cbba1890f1096e132f2`;
Bold SHA256:
`423961fc22c64ec000990ef1059281ee818ceaf544e6348bf37a06181a690f17`.
These are optional typography choices, not a new default or an endorsement.
