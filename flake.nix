{
  description = "Spool dev environment: pinned Rust toolchain, Apple SDK from Xcode, and the repo's search/tooling";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      rust-overlay,
    }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f system);
    in
    {
      devShells = forAllSystems (
        system:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ rust-overlay.overlays.default ];
          };

          # Pinned to Cargo.toml's `rust-version`. Bump both together.
          # `rust-analyzer` is included because serena's semantic queries
          # (find_referencing_symbols, rename_symbol) are backed by it, and the
          # IDE/agent copy must match the compiler that checks the code.
          rust = pkgs.rust-bin.stable."1.95.0".default.override {
            extensions = [
              "rust-analyzer"
              "rust-src"
              "rustfmt"
              "clippy"
            ];
          };

          # nixpkgs ships typeshare 1.13.4 — the exact version
          # `scripts/check-typeshare-version` demands. Its own doctest is
          # sandbox-broken, so skip checks; the CLI itself is unaffected.
          typeshare = pkgs.typeshare.overrideAttrs (_: {
            doCheck = false;
            doInstallCheck = false;
          });
        in
        {
          default = pkgs.mkShellNoCC {
            packages = [
              rust
              # The `tools/typeshare.toml` contract needs exactly typeshare 1.13.4,
              # which nixpkgs carries, so `scripts/check-typeshare-version` passes.
              typeshare
              # Search and structure tooling documented in AGENTS.md.
              pkgs.ast-grep
              pkgs.ripgrep
              pkgs.jq
              # `scripts/*.py` are stdlib-only; keep the interpreter pinned anyway.
              pkgs.python3
            ];

            # Swift comes from Xcode, not Nix. Two things have to be undone for
            # that to also hold for Rust link steps, or the built binary would
            # depend on /nix/store paths that disappear on another machine:
            #   1. nix's clang wrapper sits first on PATH and rustc calls `cc`
            #      for linking, so put Apple's toolchain ahead of it.
            #   2. stdenv exports -L/nix/store/... (libiconv and friends) in
            #      NIX_LDFLAGS, which would win over the system dylibs.
            shellHook = ''
              export PATH="/usr/bin:$PATH"
              unset NIX_LDFLAGS NIX_CFLAGS_COMPILE NIX_CFLAGS_LINK NIX_CC NIX_CXX
              unset SDKROOT
              if sdk="$(/usr/bin/xcrun --show-sdk-path 2>/dev/null)" && [ -n "$sdk" ]; then
                export SDKROOT="$sdk"
              else
                echo "spool devshell: no Xcode SDK found; Swift builds will fail. Run 'xcode-select --install'." >&2
              fi

              export RUST_SRC_PATH="${rust}/lib/rustlib/src/rust/library"

              echo "spool devshell: rust $(rustc --version | cut -d' ' -f2), ast-grep $(ast-grep --version), typeshare $(typeshare --version | cut -d' ' -f2)"
            '';
          };
        }
      );

      formatter = forAllSystems (system: (import nixpkgs { inherit system; }).nixfmt);
    };
}
