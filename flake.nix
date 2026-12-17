{
  description = "kohn compiler";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      # The backend emits x86-64 assembly for the Linux toolchain.
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };

      kohn = pkgs.rustPlatform.buildRustPackage {
        pname = "kohn";
        version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).package.version;

        src = pkgs.lib.fileset.toSource {
          root = ./.;
          fileset = pkgs.lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./build.rs
            ./bxruntime.c
            ./src
            ./tests
          ];
        };

        cargoLock.lockFile = ./Cargo.lock;

        # Keep the compiler usable while the existing test failures are fixed.
        # The full suite is still run by `nix flake check` below.
        doCheck = false;
        nativeCheckInputs = [ pkgs.gcc ];

        postInstall = ''
          install -Dm644 bxruntime.c "$out/share/kohn/bxruntime.c"
        '';

        meta = {
          description = "A simple conlang compiler";
          mainProgram = "kohn";
          platforms = [ system ];
        };
      };
    in
    {
      packages.${system} = {
        inherit kohn;
        default = kohn;
      };

      apps.${system}.default = {
        type = "app";
        program = "${kohn}/bin/kohn";
        meta.description = kohn.meta.description;
      };

      checks.${system}.default = kohn.overrideAttrs {
        doCheck = true;
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          cargo
          rustc
          rustfmt
          clippy
          rust-analyzer
          binutils
          gcc
          gdb
          gnumake
        ];
      };

      formatter.${system} = pkgs.nixfmt;
    };
}
