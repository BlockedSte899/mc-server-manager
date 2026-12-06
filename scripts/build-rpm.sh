#!/usr/bin/env bash
# An already built ordinary distro release binary. No source/userdata glob.
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
version=$(cargo run --quiet --locked --example package -- version)
binary="$root/target/release/brassmc"
test -s "$binary"
if readelf -d "$binary" | grep -q '/nix/store/'; then
  echo 'Refusing a Nix RPATH binary for a distro RPM' >&2
  exit 1
fi
stage="$root/target/rpm-stage"
mkdir "$stage"
mkdir -p "$stage/payload/icons" "$stage/rpmbuild" "$stage/tmp" "$root/target/packages/linux"
install -m755 "$binary" "$stage/payload/brassmc"
install -m755 "$root/target/release/zincmc" "$stage/payload/zincmc"
install -m755 "$root/target/release/mc-server-manager" "$stage/payload/mc-server-manager"
install -m644 LICENSE README.md packaging/brassmc.desktop packaging/zincmc.desktop packaging/mc-server-manager.desktop packaging/dev.mcsm.manager.desktop "$stage/payload/"
for size in 16 24 32 48 64 128 256 512 1024; do
  install -m644 "app/icons/${size}x${size}.png" "$stage/payload/icons/"
done
rpmbuild -bb packaging/mc-server-manager.spec \
  --define "_topdir $stage/rpmbuild" \
  --define "mcsm_payload $stage/payload" \
  --define "mcsm_version $version" \
  --define "_tmppath $stage/tmp" \
  --define '_build_id_links none' \
  --define '__os_install_post %{nil}'
rpmfile="$stage/rpmbuild/RPMS/x86_64/brassmc-$version-1.x86_64.rpm"
test -s "$rpmfile"
destination="$root/target/packages/linux/$(basename -- "$rpmfile")"
test ! -e "$destination"
cp -- "$rpmfile" "$destination"
rpm --dbpath "$stage/rpm-db" --initdb
rpm --dbpath "$stage/rpm-db" -qpl "$destination"
