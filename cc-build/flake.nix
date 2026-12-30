{
  description = "Reproducible build inputs and TDX smoke-test artifacts for Firecracker";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  inputs.rust-overlay.url = "github:oxalica/rust-overlay";
  inputs.rust-overlay.inputs.nixpkgs.follows = "nixpkgs";

  outputs = { self, nixpkgs, rust-overlay }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ (import rust-overlay) ];
      };
      initramfs = pkgs.callPackage ./nix/initramfs.nix { };
      linuxSource = pkgs.fetchurl {
        url = "https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.18.10.tar.xz";
        hash = "sha256-1tN3FhdBraL6so7taRQyd2NKKuteOIPlDAMViO3kjt4=";
      };
      tdShimArchive = pkgs.fetchurl {
        url = "https://github.com/confidential-containers/td-shim/archive/b86fa6b1987e26e26150673a366b3fcb86fb6d70.tar.gz";
        hash = "sha256-rscW+dJEFeRhRSkrC+17nQNMmHIWYaeJ7Xa3kqIUINU=";
      };
      rustToolchain = pkgs.rust-bin.stable."1.99.1".default.override {
        extensions = [ "rust-src" ];
        targets = [ "x86_64-unknown-none" ];
      };
      ringArchive = pkgs.fetchurl {
        url = "https://github.com/briansmith/ring/archive/2723abbca9e83347d82b056d5b239c6604f786df.tar.gz";
        hash = "sha256-U7Bqe3rxa89BEXFaYOp69NN8FY+/uQtgMJIVuGTO594=";
      };
      tdShimSource = pkgs.runCommand "td-shim-source" { nativeBuildInputs = [ pkgs.gnutar pkgs.gzip ]; } ''
        mkdir -p "$out" "$TMPDIR/ring"
        tar -xzf ${tdShimArchive} --strip-components=1 -C "$out"
        tar -xzf ${ringArchive} --strip-components=1 -C "$TMPDIR/ring"
        rm -rf "$out/library/ring"
        mv "$TMPDIR/ring" "$out/library/ring"
      '';
      mkosiTools = pkgs.callPackage ./nix/mkosi-tools.nix { };
      kernel = pkgs.callPackage ./nix/linux.nix {
        inherit linuxSource initramfs;
        kernelConfig = ./configs/linux-tdx.config;
      };
      tdShim = pkgs.callPackage ./nix/td-shim.nix {
        inherit tdShimSource rustToolchain;
        tdShimCargoLock = ./inputs/td-shim-Cargo.lock;
        tdShimLayout = ./layouts/td-shim-32m.json;
      };
      artifacts = pkgs.runCommand "firecracker-tdx-artifacts" {
        nativeBuildInputs = [ pkgs.python3 ];
      } ''
        mkdir -p "$out"
        install -m 0644 ${tdShim}/td-shim.bin "$out/td-shim-32m.bin"
        install -m 0644 ${kernel}/vmlinuz "$out/vmlinuz-6.18.10-tdx-builtin-initramfs"
        install -m 0644 ${tdShim}/td-shim.bin.sha256 "$out/td-shim.bin.sha256"
        install -m 0644 ${kernel}/vmlinuz.sha256 "$out/vmlinuz.sha256"
        install -m 0644 ${initramfs} "$out/initramfs.cpio.gz"
        python ${./scripts/create-tdx-artifact-manifest.py} \
          --td-shim "$out/td-shim-32m.bin" \
          --kernel "$out/vmlinuz-6.18.10-tdx-builtin-initramfs" \
          --initramfs "$out/initramfs.cpio.gz" \
          --layout ${./layouts/td-shim-32m.json} \
          --output "$out/manifest.json"
      '';
      testTdx = pkgs.writeShellApplication {
        name = "test-tdx";
        runtimeInputs = [ pkgs.coreutils ];
        text = builtins.readFile ./scripts/test-tdx.sh;
        runtimeEnv = {
          FC_NIX_TDX_SHIM = "${artifacts}/td-shim-32m.bin";
          FC_NIX_TDX_KERNEL = "${artifacts}/vmlinuz-6.18.10-tdx-builtin-initramfs";
        };
      };
    in {
      packages.${system} = {
        inherit initramfs kernel artifacts;
        mkosi-tools = mkosiTools;
        tdx-shim = tdShim;
        tdx-artifacts = artifacts;
      };

      apps.${system}.test-tdx = {
        type = "app";
        program = "${testTdx}/bin/test-tdx";
        meta.description = "Build the artifacts and run Firecracker's TDX hardware-gated smoke test";
      };

      checks.${system} = {
        inherit initramfs kernel artifacts;
        mkosi-tools = mkosiTools;
        tdx-shim = tdShim;
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = [ mkosiTools ];
      };

      lib.${system} = {
        linux = args: pkgs.callPackage ./nix/linux.nix args;
        tdShim = args: pkgs.callPackage ./nix/td-shim.nix args;
      };
    };
}
