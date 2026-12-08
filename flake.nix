{
  description = "BrassMC — Slint desktop app for managing Minecraft servers";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (
      system:
      let
        pkgs = import nixpkgs { inherit system; };
        lib = pkgs.lib;

        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;

        # An explicit allowlist prevents credentials/artifacts/build caches from
        # entering the derivation. Path snapshots include untracked app sources;
        # Git flakes only include files tracked by the caller (see README).
        source = lib.cleanSourceWith {
          src = ./.;
          filter = path: type:
            let
              relative = lib.removePrefix (toString ./. + "/") (toString path);
              parts = lib.splitString "/" relative;
              top = builtins.head parts;
            in
            (builtins.elem top [ "app" "packaging" "scripts" "Cargo.toml" "Cargo.lock" "LICENSE" "README.md" ])
            && !(builtins.any (part: builtins.elem part [ "target" "gen" "node_modules" "dist" ".git" ".opencode" "releases" ]) parts);
        };

        # Runtime libraries for the Slint window (Linux defaults to winit-software;
        # GPU renderer overrides remain supported).
        # wayland-client/x11-dl/fontconfig dlopen() most of these at run time,
        # so they must be on the RPATH even though the build itself
        # links almost nothing from them. The X11 client libs stay as a
        # fallback for winit's x11 backend on non-Wayland sessions.
        slintDeps = with pkgs; [
          wayland
          libxkbcommon
          libGL
          fontconfig
          freetype
          dbus
          libx11
          libxcursor
          libxi
          libxrandr
          libxcb
        ];

        # The Slint binary. Bundling (AppImage/deb/rpm) is deliberately NOT
        # done here (unchanged policy from the tauri era). Release bundles are
        # produced outside the sandbox (see README).
        #
        # `java` is a parameter rather than a fixed dependency: a full JDK adds
        # ~770 MiB to the runtime closure. The app detects Java itself
        # (settings screen, PATH, JAVA_HOME, Nix store), so the default
        # package ships without one — anyone who wants it bundled uses the
        # `withJava` variant below.
        mcsmFor =
          java:
          pkgs.rustPlatform.buildRustPackage {
            pname = "brassmc";
            inherit version;

            src = source;
            MCSM_XKB_CONFIG_ROOT = "${pkgs.xkeyboard_config}/share/X11/xkb";

            cargoLock.lockFile = ./Cargo.lock;

            nativeBuildInputs = [
              pkgs.pkg-config
              pkgs.makeWrapper
              pkgs.patchelf
            ];

            buildInputs = slintDeps;

            # Tests are run in the dev shell (`cargo test`), not in the
            # sandboxed package build.
            doCheck = false;

            postFixup =
              ''
                # wayland-client/x11-dl/fontconfig dlopen() their libraries at
                # run time, so they never appear in NEEDED — the linker cannot
                # put them on the RPATH for us. Add the whole dep set (this
                # replaces the LD_LIBRARY_PATH wrapper of the webview era).
                patchelf --add-rpath "${lib.makeLibraryPath slintDeps}" $out/bin/brassmc

                # XDG desktop entry + icons so the app shows up in Wayland
                # launchers (niri + noctalia-shell, GNOME, KDE, …). The launcher
                # discovers it through XDG_DATA_DIRS ($out/share/applications is
                # picked up when the package is installed into a profile).
                mkdir -p $out/share/applications
                for size in 16 24 32 48 64 128 256 512 1024; do
                  install -Dm644 ${./app/icons}/''${size}x''${size}.png $out/share/icons/hicolor/''${size}x''${size}/apps/brassmc.png
                  ln -s brassmc.png $out/share/icons/hicolor/''${size}x''${size}/apps/zincmc.png
                  ln -s brassmc.png $out/share/icons/hicolor/''${size}x''${size}/apps/mc-server-manager.png
                done
                install -Dm644 ${./packaging/zincmc.desktop} $out/share/applications/zincmc.desktop
                install -Dm644 ${./packaging/brassmc.desktop} $out/share/applications/brassmc.desktop
                install -Dm644 ${./packaging/dev.mcsm.manager.desktop} $out/share/applications/dev.mcsm.manager.desktop
                install -Dm644 ${./packaging/mc-server-manager.desktop} $out/share/applications/mc-server-manager.desktop
                install -Dm644 ${./LICENSE} $out/share/licenses/mc-server-manager/LICENSE
                install -Dm644 ${./README.md} $out/share/doc/mc-server-manager/README.md
              ''
              + lib.optionalString (java != null) ''
                wrapProgram $out/bin/brassmc \
                  --prefix PATH : "${java}/bin" \
                  --set JAVA_HOME "${java}"
              '';

            meta = {
              description = "BrassMC — Slint desktop app for managing Minecraft servers";
              longDescription = ''
                Desktop application for managing Minecraft servers: start, stop and
                watch servers, pick Java runtimes, schedule restarts and backups,
                browse worlds/mods/logs and watch the console. Built with Rust +
                Slint (winit window, software renderer by default on Linux;
                GPU rendering remains available via SLINT_BACKEND) instead of a webview.
              '';
              homepage = "https://github.com/BlockedSte899/BrassMC";
              license = lib.licenses.gpl3Only;
              mainProgram = "brassmc";
              platforms = lib.platforms.linux;
            };
          };

        # Default: no bundled JDK, smaller download and closure.
        mcsm = mcsmFor null;

        # Opt-in: ships an OpenJDK 17 and puts it on PATH for the app.
        mcsmWithJava = mcsmFor pkgs.openjdk17;
      in
      {
        packages = {
          default = mcsm;
          zincmc = mcsm;
          brassmc = mcsm;
          mc-server-manager = mcsm;
          withJava = mcsmWithJava;
        };

        apps.default = {
          type = "app";
          program = "${mcsm}/bin/brassmc";
        };

        devShells.default = pkgs.mkShell {
          name = "brassmc-dev";

          buildInputs = slintDeps;

          nativeBuildInputs = with pkgs; [
            pkg-config
            cargo
            rustc
            rustfmt
            clippy
            rust-analyzer
            (python3.withPackages (python: [ python.jsonschema ]))
            actionlint
            shellcheck
            rpm
          ];

          shellHook = ''
            export RUST_BACKTRACE=1
            # Native Wayland keyboard data (not a system-wide configuration).
            export XKB_CONFIG_ROOT="''${XKB_CONFIG_ROOT-${pkgs.xkeyboard_config}/share/X11/xkb}"
            # Debug binaries dlopen the same runtime set as the packaged RPATH.
            export LD_LIBRARY_PATH="${lib.makeLibraryPath slintDeps}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
            # Source of the standard library for rust-analyzer.
            export RUST_SRC_PATH="${pkgs.rustPlatform.rustLibSrc}"
            echo "BrassMC devShell ready (cargo + slint)"
          '';
        };

        checks = {
          build = mcsm;
        };

        formatter = pkgs.nixpkgs-fmt;
      }
    );
}
