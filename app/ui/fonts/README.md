# Editor font only: DejaVu Sans Mono 2.37 Book

## Optional Monocraft 4.2.1 / typography preferences

The unmodified official Regular and Bold release faces are included alongside
DejaVu, with their full independent OFL-1.1 copyright/license in
`Monocraft-OFL.txt`. Exact source/face SHA256 and provenance are recorded in
`THIRD_PARTY_NOTICES.md`. Monocraft is **not** a default. Existing system UI and
DejaVu code typography remain the defaults; preferences apply after restart.

Both bundled families cover the complete Russian alphabet including Ё/ё,
ASCII letters, digits and the preview's symbols. Monocraft's sample advance is
720/1080 em; DejaVu's is1233/2048 em. Other scripts/emoji use platform fallback;
coverage or fixed columns for arbitrary fallback glyphs is not promised.
Monocraft has97/1080 em of leading (including in its USE_TYPO_METRICS path).
The code viewers explicitly include that leading in the Slint1.18 line-height
factor to retain the existing20px row and Rust anchor math. Real backend
measurements/selection tests, not just font metadata, gate this choice.

The historical DejaVu provenance below remains valid; its bytes/license are
unchanged. Its family now also serves an explicit optional UI choice.

`DejaVuSansMono.ttf` is the unmodified 343096-byte DejaVu 2.37 TrueType face,
SHA256 `9d9bfebceb1c3f6f4ad383ded568a6926086208f43f7f92f92f7e93a1383fa38`.
Upstream: https://dejavu-fonts.github.io/ (formerly dejavu.sourceforge.net).
Copied locally from the already-installed `dejavu-fonts-2.37` distribution;
no font download, installation, font subsetting or renaming was performed.
Full local source path and exact byte/name/license validation are recorded in
`.opencode/tmp/editor-redesign-fix1-font-provenance.log`.

Copyright (c) 2003 by Bitstream, Inc. All Rights Reserved.
DejaVu changes are in public domain. The complete font's own English name-ID13
license is retained in `LICENSE` (including historical spelling/spacing, except
final trailing whitespace normalized to one newline).
The same canonical notice is appended once to the distributed root LICENSE,
after the unchanged GPL and icon notices. This does not relicense the application.

Slint imports/embed-registers this face. Only CodeEditor input, gutter and digit
measurement request its explicit family. Other UI/default fonts are unchanged.
Latin/Cyrillic/Greek glyphs and equal advances are tested, not assumed from a
generic `monospace` alias. CJK/emoji remain native system fallback; their coverage
and equal column widths are not guaranteed. Windows/macOS native rendering still
requires platform testing; embedding avoids relying on system family availability.
