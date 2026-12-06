# User-supplied core artwork

These **ten SVG files were copied byte-for-byte from the user's root `icons/`**
for this task. Filename → core ID is one-to-one:
`bukkit`, `fabric`, `forge`, `neoforge`, `paper`, `purpur`, `quilt`, `spigot`,
`vanilla`, `velocity`. SHA256 and source-relative paths are in `manifest.json`.
`Icons.core(kind)` explicitly maps each ID; unknown values keep the generic
server fallback. No core data value, order, label or capability changes.

## Purpur optical small-size variant

`purpur.svg` AND root `icons/purpur.svg` remain byte-for-byte originals.
`purpur-small.svg` is a local derivative used by the existing14/16px
`Icons.core("purpur")` slots: **only stroke-width1.8 →6.0** changes. All12 tile
paths, transforms,512px viewBox and transparent background are identical.
The original stroke projects to about0.20/0.23px at14/16px; the derivative to
about0.68/0.78px, retaining the tiled cube instead of substituting another mark.
The manifest pins both hashes. The exact text transform, resvg alpha gain,
strong ink coverage, transparency and light/dark compositing are tested.
Other nine marks, UiIcon colors, slot sizes and layout are unchanged.

This addresses actual weak Purpur captures reported by the GUI tester; a raw
asset comparison is not a native visual PASS. Narrow repeat checkpoint:
`wizard-purpur` popup/selected16px and `dashboard-header-purpur` badge14px in
EN/dark1280×820, RU/light940×620, EN/light1280×820, RU/dark940×620.
Gallery presets are synthetic memory-only; no catalog/chooser/server IO.

All inputs have a 512×512 viewport. Wizard selected/option glyphs use a fixed
16×16 contain box, the dashboard badge uses 14×14; UiIcon colorizes their
monochrome alpha with the existing theme foreground. White in the files is
artwork, not an opaque square background. Masks (notably Vanilla) are retained.
No external assets, CSS, fonts, requests or image dependencies were added.

**Provenance/license limitation:** the project owner confirmed they prepared
these SVG variants. The filename association is the owner's, not an independently
authenticated “official logo” or a license claim for the underlying marks.
Forge retains its embedded “Created by potrace1.11, written by Peter Selinger
2001–2013” tool credit; that identifies tracing software, not the artwork's
author, upstream source or redistribution permission.
Do not apply the neighboring Simple Icons CC0 or Lucide license to these files.
The underlying project names and marks belong to their respective owners.
This statement neither invents sources nor grants trademark rights.

Keep root `icons/` until a separate owner decision: it contains these original
inputs and the unused `program-icon.png`; runtime/build now uses only the
embedded copies here. No runtime dependency on that input directory exists.
