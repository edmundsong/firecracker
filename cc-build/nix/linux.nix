{ stdenv, buildPackages, linuxSource, kernelConfig, initramfs }:

stdenv.mkDerivation {
  pname = "firecracker-tdx-linux";
  version = "6.18.10";
  src = linuxSource;
  nativeBuildInputs = with buildPackages; [ gcc gnumake bc bison flex perl pkg-config ncurses openssl elfutils pahole ];
  dontStrip = true;
  enableParallelBuilding = true;

  configurePhase = ''
    runHook preConfigure
    make ARCH=x86_64 x86_64_defconfig
    ${buildPackages.bash}/bin/bash scripts/kconfig/merge_config.sh -m .config ${kernelConfig}
    # Inject the initramfs as an explicit store input; don't leak checkout paths.
    ${buildPackages.gnused}/bin/sed -i '/^CONFIG_INITRAMFS_SOURCE=/d' .config
    ${buildPackages.gnused}/bin/sed -i '/^CONFIG_INITRAMFS_COMPRESSION_/d' .config
    cat >> .config <<'EOF'
    CONFIG_BLK_DEV_INITRD=y
    CONFIG_INITRAMFS_SOURCE="${initramfs}"
    CONFIG_INITRAMFS_COMPRESSION_GZIP=y
    CONFIG_RD_GZIP=y
    CONFIG_ACPI=y
    CONFIG_SERIAL_8250=y
    CONFIG_SERIAL_8250_CONSOLE=y
    CONFIG_DEVTMPFS=y
    CONFIG_DEVTMPFS_MOUNT=y
    CONFIG_PROC_FS=y
    CONFIG_SYSFS=y
    CONFIG_TMPFS=y
    EOF
    make ARCH=x86_64 olddefconfig
    runHook postConfigure
  '';

  buildPhase = ''
    runHook preBuild
    export KBUILD_BUILD_TIMESTAMP="2026-01-01 00:00:00 UTC"
    export KBUILD_BUILD_USER=nix
    export KBUILD_BUILD_HOST=cc-build
    export KBUILD_BUILD_VERSION=1
    make ARCH=x86_64 -j"$NIX_BUILD_CORES" bzImage
    test -s arch/x86/boot/bzImage
    size=$(stat -c %s arch/x86/boot/bzImage)
    if [ "$size" -gt 33554432 ]; then
      echo "bzImage ($size bytes) exceeds TD-Shim's 32 MiB payload" >&2
      exit 1
    fi
    runHook postBuild
  '';

  installPhase = ''
    mkdir -p "$out"
    install -m 0644 arch/x86/boot/bzImage "$out/vmlinuz"
    sha256sum "$out/vmlinuz" | cut -d ' ' -f1 > "$out/vmlinuz.sha256"
  '';

  meta = {
    description = "Linux bzImage with embedded initramfs for Firecracker TDX smoke test";
    platforms = [ "x86_64-linux" ];
  };
}
