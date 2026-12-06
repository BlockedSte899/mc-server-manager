# Prebuilt NORMAL distro cargo payload; never a Nix-store-RPATH binary.
%global _prefix /usr
%global _bindir /usr/bin
%global _datadir /usr/share
Name: brassmc
Version: %{mcsm_version}
Release: 1
Summary: BrassMC - Rust and Slint desktop manager for Minecraft servers
License: GPL-3.0-only
URL: https://github.com/BlockedSte899/mc-server-manager
BuildArch: x86_64
AutoReqProv: no
Provides: mc-server-manager = %{version}
Provides: zincmc = %{version}
Obsoletes: mc-server-manager <= 2.0.0
Obsoletes: zincmc <= 2.0.0
Requires: glibc >= 2.35, libgcc, libstdc++, dbus-libs
Requires: wayland-libs-client, wayland-libs-cursor, wayland-libs-egl
Requires: libxkbcommon, xkeyboard-config, libglvnd-egl, libglvnd-glx, libglvnd-opengl
Requires: fontconfig, freetype, dejavu-sans-fonts
Requires: libX11, libXcursor, libXi, libXrandr, libxcb, xdg-utils

%description
BrassMC manages local Minecraft servers with a native Slint desktop application.
Java is configured separately. Existing settings and server data are untouched.

%prep

%build

%install
install -Dm755 %{mcsm_payload}/mc-server-manager %{buildroot}%{_bindir}/mc-server-manager
install -Dm755 %{mcsm_payload}/zincmc %{buildroot}%{_bindir}/zincmc
install -Dm755 %{mcsm_payload}/brassmc %{buildroot}%{_bindir}/brassmc
install -Dm644 %{mcsm_payload}/brassmc.desktop %{buildroot}%{_datadir}/applications/brassmc.desktop
install -Dm644 %{mcsm_payload}/zincmc.desktop %{buildroot}%{_datadir}/applications/zincmc.desktop
install -Dm644 %{mcsm_payload}/dev.mcsm.manager.desktop %{buildroot}%{_datadir}/applications/dev.mcsm.manager.desktop
install -Dm644 %{mcsm_payload}/mc-server-manager.desktop %{buildroot}%{_datadir}/applications/mc-server-manager.desktop
for size in 16 24 32 48 64 128 256 512 1024; do
  install -Dm644 %{mcsm_payload}/icons/${size}x${size}.png %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/brassmc.png
  ln -s brassmc.png %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/zincmc.png
  ln -s brassmc.png %{buildroot}%{_datadir}/icons/hicolor/${size}x${size}/apps/mc-server-manager.png
done
install -Dm644 %{mcsm_payload}/LICENSE %{buildroot}%{_datadir}/licenses/mc-server-manager/LICENSE
install -Dm644 %{mcsm_payload}/README.md %{buildroot}%{_datadir}/doc/mc-server-manager/README.md

%files
%{_bindir}/mc-server-manager
%{_bindir}/zincmc
%{_bindir}/brassmc
%{_datadir}/applications/brassmc.desktop
%{_datadir}/applications/zincmc.desktop
%{_datadir}/applications/dev.mcsm.manager.desktop
%{_datadir}/applications/mc-server-manager.desktop
%{_datadir}/icons/hicolor/*/apps/zincmc.png
%{_datadir}/icons/hicolor/*/apps/brassmc.png
%{_datadir}/icons/hicolor/*/apps/mc-server-manager.png
%license %{_datadir}/licenses/mc-server-manager/LICENSE
%doc %{_datadir}/doc/mc-server-manager/README.md
