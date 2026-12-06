#!/usr/bin/env bash
# Extraction only: never launches the GUI or package install scripts.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
stage="$PWD/target/package-inspection"
mkdir "$stage"
shopt -s nullglob
debs=(target/packages/linux/*.deb)
images=(target/packages/linux/*.AppImage)
rpms=(target/packages/linux/*.rpm)
test "${#debs[@]}" -eq 1 && test "${#images[@]}" -eq 1 && test "${#rpms[@]}" -eq 1
dpkg-deb -x "${debs[0]}" "$stage/deb"
mkdir "$stage/appimage"
image="$PWD/${images[0]}"
(cd "$stage/appimage" && chmod +x "$image" && "$image" --appimage-extract >/dev/null)
test -f "$stage/appimage/squashfs-root/AppRun"
test ! -L "$stage/appimage/squashfs-root/AppRun"
test "$(stat -c '%a' "$stage/appimage/squashfs-root/AppRun")" = 755
mkdir "$stage/rpm"
rpmfile="$PWD/${rpms[0]}"
(cd "$stage/rpm" && rpm2cpio "$rpmfile" | cpio -id --quiet)
for payload in "$stage/deb" "$stage/appimage/squashfs-root" "$stage/rpm"; do
  cmp LICENSE "$payload/usr/share/licenses/mc-server-manager/LICENSE"
  cmp README.md "$payload/usr/share/doc/mc-server-manager/README.md"
  grep -qx 'Exec=brassmc' "$payload/usr/share/applications/brassmc.desktop"
  grep -qx 'Icon=brassmc' "$payload/usr/share/applications/brassmc.desktop"
  grep -qx 'StartupWMClass=dev.mcsm.manager' "$payload/usr/share/applications/brassmc.desktop"
  grep -qx 'NoDisplay=true' "$payload/usr/share/applications/zincmc.desktop"
  grep -qx 'NoDisplay=true' "$payload/usr/share/applications/mc-server-manager.desktop"
  test -s "$payload/usr/bin/zincmc"
  test -s "$payload/usr/bin/brassmc"
  test -s "$payload/usr/bin/mc-server-manager"
  cmp app/icons/128x128.png "$payload/usr/share/icons/hicolor/128x128/apps/brassmc.png"
done
test -f "$stage/appimage/squashfs-root/usr/share/X11/xkb/rules/evdev"
for lib in libwayland-client.so.0 libwayland-cursor.so.0 libwayland-egl.so.1 libxkbcommon.so.0 libEGL.so.1 libGL.so.1 libGLdispatch.so.0 libGLX.so.0 libfontconfig.so.1 libfreetype.so.6 libdbus-1.so.3 libX11.so.6 libXcursor.so.1 libXi.so.6 libXrandr.so.2 libxcb.so.1; do
  test -n "$(find "$stage/appimage/squashfs-root" -name "$lib" -print -quit)"
done
