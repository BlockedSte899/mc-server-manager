# Prebuilt NORMAL distro cargo payload; never a Nix-store-RPATH binary.
%global _prefix /usr
%global _bindir /usr/bin
%global _datadir /usr/share
Name: mc-server-manager
Version: %{mcsm_version}
Release: 1
Summary: Rust and Slint desktop manager for Minecraft servers
License: GPL-3.0-only
URL: https://github.com/BlockedSte899/mc-server-manager
BuildArch: x86_64
AutoReqProv: no
Requires: glibc >= 2.35, libgcc, libstdc++, dbus-libs
Requires: wayland-libs-client, wayland-libs-cursor, wayland-libs-egl
Requires: libxkbcommon, xkeyboard-config, libglvnd-egl, libglvnd-glx, libglvnd-opengl
Requires: fontconfig, freetype, dejavu-sans-fonts
Requires: libX11, libXcursor, libXi, libXrandr, libxcb, xdg-utils

%description
Manage local Minecraft servers with a native Slint desktop application.
Java is configured separately. Existing settings and server data are untouched.

%prep

%build

%install
install -Dm755 %{mcsm_payload}/mc-server-manager %{buildroot}%{_bindir}/mc-server-manager
install -Dm644 %{mcsm_payload}/mc-server-manager.desktop %{buildroot}%{_datadir}/applications/mc-server-manager.desktop
for size in 32 64 128 256 512 1024; do
  install -Dm644 %{mcsm_payload}/icons/${size}x${size}.png %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/mc-server-manager.png
done
install -Dm644 %{mcsm_payload}/LICENSE %{buildroot}%{_datadir}/licenses/mc-server-manager/LICENSE
install -Dm644 %{mcsm_payload}/README.md %{buildroot}%{_datadir}/doc/mc-server-manager/README.md

%files
%{_bindir}/mc-server-manager
%{_datadir}/applications/mc-server-manager.desktop
%{_datadir}/icons/hicolor/*/apps/mc-server-manager.png
%license %{_datadir}/licenses/mc-server-manager/LICENSE
%doc %{_datadir}/doc/mc-server-manager/README.md
