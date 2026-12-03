{
  description = "SysDeck — Tauri v2 + Rust Linux configuration manager devShell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs = { self, nixpkgs }:
    let
      supportedSystems = [ "x86_64-linux" "aarch64-linux" ];
      forAllSystems = nixpkgs.lib.genAttrs supportedSystems;
    in
    {
      devShells = forAllSystems (system:
        let
          pkgs = import nixpkgs { inherit system; };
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
        in
        {
          default = pkgs.mkShell {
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
              export XDG_DATA_DIRS="${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk3}/share/gsettings-schemas/${pkgs.gtk3.name}:$XDG_DATA_DIRS"
              export GIO_EXTRA_MODULES="${pkgs.glib-networking}/lib/gio/modules"
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath runtimeLibs}:${pkgs.xz.out}/lib:$LD_LIBRARY_PATH"
              export WEBKIT_DISABLE_DMABUF_RENDERER=1
            '';
          };
        });
    };
}
