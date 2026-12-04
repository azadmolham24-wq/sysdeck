{
  description = "SysDeck — Tauri v2 + Rust Linux configuration manager";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;

      # Systems that ship the packaged desktop application.
      packageSystems = [ "x86_64-linux" ];

      perSystem = system:
        let
          pkgs = import nixpkgs { inherit system; };
          lib = pkgs.lib;

          runtimeLibs = with pkgs; [
            webkitgtk_4_1
            libsoup_3
            gtk3
            glib
            cairo
            pango
            gdk-pixbuf
            librsvg
            openssl
            dbus
          ];

          sysdeck = pkgs.rustPlatform.buildRustPackage {
            pname = "sysdeck";
            version = "0.1.0";
            src = ./.;

            cargoLock = {
              lockFile = ./Cargo.lock;
            };

            npmDeps = pkgs.fetchNpmDeps {
              name = "sysdeck-npm-deps";
              src = ./.;
              hash = "sha256-bInqydRAasT3h6MrPd6BMBt7FkhaeCUrcbmSq1AFju4=";
            };

            nativeBuildInputs = with pkgs; [
              pkg-config
              wrapGAppsHook3
              imagemagick
              nodejs
              npmHooks.npmConfigHook
            ];

            buildInputs = runtimeLibs ++ (with pkgs; [
              glib-networking
              gsettings-desktop-schemas
            ]);

            npmFlags = [ "--no-audit" "--no-fund" ];

            # Build the Vite frontend before cargo runs, so that the release
            # binary embeds ../dist (the --no-bundle behavior of `tauri build`).
            preBuild = ''
              export HOME="$TMPDIR"
              npm ci --offline
              patchShebangs node_modules
              npm run build
            '';

            # Match `tauri build --no-bundle`: embed the built frontend
            # instead of starting the dev server on localhost.
            cargoBuildFlags = [
              "-p" "sysdeck"
              "--features" "tauri/custom-protocol"
            ];

            doCheck = false;

            # Tauri's window needs this at runtime; bake it into the gapps
            # wrapper so `nix run` works without `nix develop`.
            preFixup = ''
              gappsWrapperArgs+=(--set WEBKIT_DISABLE_DMABUF_RENDERER 1)

              # Debug: echo paths
              echo "postFixup: \$out is $out"
              echo "postFixup: cwd is $(pwd)"
              ls -la "$out" 2>/dev/null || echo "\$out does not exist yet"
            '';

            # Post-fixup hook to install desktop entry and icons
            postFixup = ''
              echo "postFixup running, \$out = $out"
              mkdir -p "$out/share/applications"
              cat > "$out/share/applications/sysdeck.desktop" << EOFDESKTOP
[Desktop Entry]
Name=SysDeck
Exec=sysdeck
Categories=System;Settings;
StartupWMClass=sysdeck
Terminal=false
Type=Application
Icon=sysdeck
EOFDESKTOP

              mkdir -p "$out/share/icons/hicolor/32x32/apps"
              cp src-tauri/icons/icon.png "$out/share/icons/hicolor/32x32/apps/sysdeck.png"
              echo "copied icon to $out/share/icons/hicolor/32x32/apps/sysdeck.png"
            '';

            meta = with lib; {
              description = "Tauri v2 + Rust Linux configuration manager";
              homepage = "https://github.com/azadmolham24-wq/sysdeck";
              license = licenses.mit;
              platforms = packageSystems;
              mainProgram = "sysdeck";
            };
          };
        in
        {
          packages = {
            default = sysdeck;
            sysdeck = sysdeck;
          };

          apps.default = {
            type = "app";
            program = "${sysdeck}/bin/sysdeck";
          };

          devShell.default = pkgs.mkShell {
            nativeBuildInputs = with pkgs; [
              pkg-config
              gobject-introspection
              cargo-tauri
              rustc
              cargo
              clippy
              rustfmt
              rust-analyzer
              nodejs
            ];

            buildInputs = runtimeLibs ++ (with pkgs; [
              glib-networking
              gsettings-desktop-schemas
            ]);

            RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";

            shellHook = ''
              export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:$XDG_DATA_DIRS"
              export GIO_EXTRA_MODULES="${pkgs.glib-networking}/lib/gio/modules"
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}:${pkgs.xz.out}/lib:$LD_LIBRARY_PATH"
              export WEBKIT_DISABLE_DMABUF_RENDERER=1
            '';
          };
        };
    in
    {
      devShells = forAllSystems (system: {
        default = (perSystem system).devShell.default;
      });

      packages = nixpkgs.lib.genAttrs packageSystems (system: (perSystem system).packages);
      apps = nixpkgs.lib.genAttrs packageSystems (system: (perSystem system).apps);
    };
}