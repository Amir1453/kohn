{
  description = "kohnard compiler";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      # The backend emits x86-64 assembly for the Linux toolchain.
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };

      kohnard = pkgs.rustPlatform.buildRustPackage {
        pname = "kohnard";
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

        env.KOHNARD_AS = "${pkgs.binutils}/bin/as";
        env.KOHNARD_LD = "${pkgs.binutils}/bin/ld";

        # Keep the compiler usable while the existing test failures are fixed.
        # The full suite is still run by `nix flake check` below.
        doCheck = false;
        nativeCheckInputs = [ pkgs.gcc ];

        postInstall = ''
          install -Dm644 bxruntime.c "$out/share/kohnard/bxruntime.c"
        '';

        meta = {
          description = "A simple conlang compiler";
          mainProgram = "kohnard";
          platforms = [ system ];
        };
      };
    in
    {
      packages.${system} = {
        inherit kohnard;
        default = kohnard;
      };

      apps.${system}.default = {
        type = "app";
        program = "${kohnard}/bin/kohnard";
        meta.description = kohnard.meta.description;
      };

      checks.${system}.default = kohnard.overrideAttrs {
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
