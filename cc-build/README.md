# Confidential-computing build guide

This directory documents the experimental, pinned Nix build and hardware-gated
smoke test for Firecracker's minimal Intel TDX guest:

1. a TD-Shim firmware image;
1. a Linux `bzImage` with a cpio-based initramfs embedded in the kernel;
1. the Firecracker functional smoke test using both artifacts.

Firecracker itself remains a repository build and continues to use the existing
`tools/devtool` and Cargo workflow.

> **Status: experimental; verified only in the environment described below.**
> The flake pins nixpkgs, Rust, Linux, TD-Shim, and TD-Shim's `ring` source. The
> artifact build, repeat kernel rebuild, `nix flake check`, and one hardware TDX
> smoke test passed here. This does not establish cross-host reproducibility or
> provide attestation. The manifest is integrity metadata only, not a model of
> Firecracker's MRTD/RTMR measurements. See [Current status and limitations
> ](#current-status-and-limitations), [Latest test result and
> reproduction](#latest-test-result-and-reproduction), and [Building and testing
> with Nix](#building-and-testing-with-nix).

## Current status and limitations

The checked-in flake builds a TD-Shim image, a Linux `bzImage` with a built-in
minimal initramfs, and a combined artifact directory. In the recorded
x86_64 TDX development environment, the functional test booted the guest to the
`TDX_BOOT_OK` marker. These results validate this configuration on that host;
they do not guarantee that another host, Nix version, or changed input will
produce the same outputs or boot successfully.

`manifest.json` is an artifact-integrity manifest: it hashes the firmware,
kernel, initramfs, and layout, and records structural checks. It is not a
signed release manifest, TDX quote, attestation result, or prediction of
MRTD/RTMR values. Firecracker currently does not generate or verify a TDX quote.
No Firecracker-specific measurement-modeling function has been implemented or
validated against measurements collected from a running TD.

The build currently uses Nix to construct the initramfs directly. `mkosi`
and `mkosi-tools` are not part of the artifact build path. The default kernel
command line in the manifest is the command line used by the current
integration-test profile; if test configuration changes, update the manifest
input accordingly.

## Why the initramfs is embedded

The current Firecracker TD-Shim handoff loads a kernel and command line from the
sections declared by TD-Shim's TDVF metadata. Upstream TD-Shim does not
currently populate Linux's external-initrd boot fields, so the kernel must
contain its initramfs.

```text
mkosi guest tree
       |
       v
initramfs.cpio
       |
       | CONFIG_INITRAMFS_SOURCE
       v
Linux bzImage ---------------------+
                                    |
TD-Shim firmware (32 MiB payload) --+--> Firecracker --> TDX guest
```

Do not pass the mkosi archive as Firecracker's `initrd_path` for this boot
profile. TDX configuration currently rejects an external initrd.

## Expected layout

```text
cc-build/
  README.md
  flake.nix
  flake.lock
  mkosi/
    mkosi.conf
    mkosi.extra/
      init
  nix/
    linux.nix
    td-shim.nix
    mkosi-tools.nix
  scripts/
    test-tdx.sh
  layouts/
    td-shim-32m.json
  configs/
    linux-tdx.config
```

The flake provides these Nix outputs:

```text
.#initramfs    deterministic cpio.gz initramfs with static BusyBox and /init
.#kernel       Linux bzImage with the initramfs embedded
.#tdx-shim     TD-Shim binary with a 32 MiB payload area
.#tdx-artifacts directory containing firmware, kernel, initramfs, and manifest
.#test-tdx     hardware-gated Firecracker smoke-test app
```

The current initramfs is assembled directly by Nix; `mkosi-tools` remains a
separate development package and is not used by the artifact derivations. The
artifact output also contains `manifest.json`, an initial integrity manifest
that records input hashes and structural validation. It intentionally does not
claim MRTD/RTMR values or attestation. This is a local build artifact, not a
signed or remotely verifiable release manifest.

## Build responsibilities

| Artifact                 | Owner             | Notes                                                |
| ------------------------ | ----------------- | ---------------------------------------------------- |
| Guest userspace and cpio | Nix derivation    | Static BusyBox, `/init`, and required device nodes   |
| Linux `bzImage`          | Nix derivation    | Embeds the cpio with `CONFIG_INITRAMFS_SOURCE`       |
| TD-Shim firmware         | Nix derivation    | Pinned source, Rust target, NASM, and layout         |
| Firecracker binary       | `tools/devtool`   | Existing repository build workflow                  |
| TDX smoke test           | Nix app or script | Orchestrates `devtool`; requires a TDX host          |

## Prerequisites

The build machine needs:

- Linux on `x86_64`;
- Nix with flakes enabled;
- enough disk space for Nix, Linux, TD-Shim, and Rust build inputs;
- network access for the first fetch, unless the flake inputs are pre-fetched;
- Docker or Podman support required by Firecracker's `tools/devtool`.

A hardware TDX test additionally needs:

- Intel TDX-capable hardware;
- an initialized TDX module and supported TDX KVM stack;
- `KVM_CAP_VM_TYPES` reporting `KVM_X86_TDX_VM`;
- access to `/dev/kvm`;
- support for the TDX initialization operations used by Firecracker.

The test must skip or remain unrun on ordinary CI hosts. Artifact construction
can still be tested there.

## Pinning policy

The flake lock file and checked-in build inputs pin the inputs that can affect
the resulting firmware and kernel:

- nixpkgs revision through `flake.lock`;
- the static BusyBox package and initramfs packaging inputs;
- Linux source revision and checked-in kernel configuration fragment;
- TD-Shim and `ring` source revisions;
- Rust compiler and `x86_64-unknown-none` target via the pinned rust-overlay;
- NASM and LLVM packages through the pinned nixpkgs revision;
- TD-Shim layout file;
- initramfs source files and deterministic filesystem metadata.

Avoid an unpinned branch, a mutable container tag, a floating host compiler, or
a host-resident Linux source tree in a reproducible build.

## TD-Shim layout

The tested local kernel did not fit the stock TD-Shim payload area. Use this
custom layout as the starting point:

```json
{
  "Config": "0x040000",
  "TempMemBase": "0x600000",
  "Mailbox": "0x001000",
  "TempStack": "0x020000",
  "TempHeap": "0x020000",
  "Metadata": "0x001000",
  "Payload": "0x2000000",
  "Ipl": "0x349000",
  "ResetVector": "0x008000",
  "ImageSize": "0x3000000"
}
```

This gives TD-Shim a 32 MiB payload and a 48 MiB image. The derivation fails
rather than truncating if the `bzImage` exceeds the payload section. Keep the
layout and Firecracker parser contract together so that a future layout change
is reviewed as an ABI change. The derivation builds the pinned TD-Shim revision
with the pinned toolchain, uses this layout, verifies the 48 MiB image size,
and emits its SHA-256 digest.

## Minimal initramfs

For the first smoke-test profile, the Nix-built guest userspace stays minimal.
It has an `/init` that emits a known marker and remains alive. The archive
contains the required console devices:

```text
/init          executable
/dev/console   character device 5:1
/dev/ttyS0     character device 4:64
/dev/kmsg      character device 1:11
```

The `/init` script uses BusyBox's shell and sleep applets:

```sh
#!/bin/sh
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
printf '<0>TDX_BOOT_OK\n' > /dev/kmsg
exec sleep infinity
```

The initramfs derivation constructs `newc` cpio entries with root ownership,
zero timestamps, the required device nodes, and gzip compression with its
header timestamp disabled. The kernel enables gzip initramfs decompression.

## Embedding the cpio in Linux

The Linux derivation must make the resulting cpio a direct input and enable:

```text
CONFIG_BLK_DEV_INITRD=y
CONFIG_INITRAMFS_SOURCE="${INITRAMFS}"
```

The Nix kernel builder injects the absolute initramfs store path before
running `olddefconfig`; it does not place a developer-checkout path in `.config`.

At minimum, the kernel configuration must support:

- x86-64 `bzImage` output;
- Linux TDX guests;
- built-in gzip initramfs decompression;
- serial console output on `ttyS0`;
- the local APIC used by the initial split-irqchip profile;
- the filesystems, syscalls, and devices needed by `/init`.

The build must verify that `arch/x86/boot/bzImage` is a Linux kernel image and
that it is no larger than 32 MiB before combining it with the Firecracker test.

## Building and testing with Nix

From the `cc-build` directory (enable flakes if your Nix configuration does
not already do so):

```sh
cd cc-build

# Inspect the locked build environment.
nix flake show

# Build the initramfs, Linux kernel, TD-Shim, and assembled test artifacts.
nix build .#initramfs
nix build .#kernel
nix build .#tdx-shim
nix build .#tdx-artifacts

# Or evaluate and build all declared checks.
nix flake check
```

If flakes are not enabled in `nix.conf`, add
`--extra-experimental-features 'nix-command flakes'` to each `nix` command.

The development shell provides the mkosi tools package separately. Artifact
builds use the fully pinned, sandboxed derivations above.

Run the hardware-gated smoke test from the Firecracker repository root (or
pass that root explicitly):

```sh
cd cc-build
nix run .#test-tdx -- ..
```

The app exposes its Nix-built artifact paths to the repository test, copies
them into `build/tdx-test-artifacts`, and invokes the existing `tools/devtool`
test. On hosts without TDX support, the integration test skips with a reason.
For artifact builds only, no TDX host is required.

The wrapper sets `FC_TEST_TDX_SHIM` and `FC_TEST_TDX_KERNEL` for the existing
functional test. A successful run observes `TDX_BOOT_OK` on the guest serial
log. This boot smoke test is not an attestation quote or proof that a remote
verifier has accepted the guest.

For quick independent artifact inspection, the output includes
`result/manifest.json`:

```sh
nix build .#tdx-artifacts
python3 -m json.tool result/manifest.json
file result/td-shim-32m.bin result/vmlinuz-6.18.10-tdx-builtin-initramfs
stat -c '%n %s bytes' result/*
```

To regenerate a manifest for existing artifacts outside Nix:

```sh
python3 scripts/create-tdx-artifact-manifest.py \
  --td-shim ../build/tdx-test-artifacts/td-shim-32m.bin \
  --kernel ../build/tdx-test-artifacts/vmlinuz-6.18.10-tdx-builtin-initramfs \
  --initramfs "$(nix build .#initramfs --no-link --print-out-paths)" \
  --layout layouts/td-shim-32m.json \\
  --output ../build/tdx-test-artifacts/manifest.json
```

## Latest test result and reproduction

**Latest run: 2026-12-30 (UTC), on an x86_64 TDX-enabled host.** The Nix
artifact build completed, then Firecracker's functional test launched the TD
using the generated TD-Shim and kernel. Pytest reported:

```text
integration_tests/functional/test_tdx.py::test_minimal_tdx_guest_boots_to_userspace[kvm] PASSED
1 passed in 4.08s
```

The test waits for `/init` to emit `TDX_BOOT_OK` on the serial log. This shows
that Firecracker launched the configured TD and guest userspace reached the
marker; it is not a test of attestation quotes or a remote verifier. The test
was not skipped on this host.

Reproduce from the checkout root after building the pinned artifacts:

```sh
cd cc-build
nix flake check
nix build .#tdx-artifacts
nix run .#test-tdx -- ..
```

The app copies the immutable Nix outputs into `build/tdx-test-artifacts/` and
uses `tools/devtool` to run the existing functional test. Requirements include
Nix with flakes, network access on the initial build, Docker/Podman for
`tools/devtool`, `/dev/kvm`, and a configured TDX host. On a non-TDX machine,
the functional test is expected to skip; a skip is not a successful guest
boot.

The artifacts for the latest recorded run were:

| Artifact | Size | SHA-256 |
| --- | ---: | --- |
| `td-shim-32m.bin` | 50,331,648 bytes (48 MiB) | `914a96a47a39ba3b224c0802d8e248bc432a96e7a19a58e4442f4f3f43736261` |
| `vmlinuz-6.18.10-tdx-builtin-initramfs` | 15,623,168 bytes | `1d399eb1872889885163e36cea32abae66fe5aab045a8f6637a2fa88eb1ed5d5` |

Repeat-build validation was performed for this input set by forcing rebuilds
and comparing output paths and SHA-256 hashes. Kernel build metadata uses a
fixed `KBUILD_BUILD_TIMESTAMP`. This is evidence of repeatability in this
builder environment only—not a guarantee across arbitrary Nix versions,
architectures, hosts, or changed inputs. Preserve `flake.lock` and
`inputs/td-shim-Cargo.lock` when reproducing this result.

## Testing with prebuilt artifacts

To run already-built local artifacts without rebuilding through Nix, use the
repository root:

```sh
FC_TEST_SKIP_ARTIFACT_COPY=1 \
FC_TEST_TDX_BOOT_TIMEOUT=30 \
FC_TEST_TDX_SHIM="$PWD/build/tdx-test-artifacts/td-shim-32m.bin" \
FC_TEST_TDX_KERNEL="$PWD/build/tdx-test-artifacts/vmlinuz-6.18.10-tdx-builtin-initramfs" \
tools/devtool -y test --no-artifacts-check --no-kvm-check -- \
  integration_tests/functional/test_tdx.py -q
```

A successful test observes `TDX_BOOT_OK` on the Firecracker serial log. The
marker is a userspace-boot smoke test, not an attestation quote or proof that a
remote verifier has accepted the guest.

On a non-TDX host, the test should skip when KVM does not advertise the TDX VM
type. To verify artifacts without booting them, use structural checks instead:

```sh
file build/tdx-test-artifacts/td-shim-32m.bin
file build/tdx-test-artifacts/vmlinuz-6.18.10-tdx-builtin-initramfs
stat --printf='%s\n' build/tdx-test-artifacts/td-shim-32m.bin
gzip -dc build/tdx-test-artifacts/tdx-static-initramfs.cpio.gz \
  | cpio -it
```

## Build validation

The Nix checks build the initramfs, Linux kernel, TD-Shim, and combined
artifact tree. The derivations enforce TD-Shim's 48 MiB image size and the
kernel's 32 MiB payload limit. The hardware smoke test is separate and needs a
TDX-capable host. The repeat-build hashes documented above are the observed
reproducibility evidence for this exact input set.

Record artifact hashes in release metadata, but do not commit the large firmware
or kernel binaries to the Firecracker repository.

## Troubleshooting

### TD-Shim reports that the payload is too small

Compare the `bzImage` size with the `Payload` value in the metadata layout. The
image must fit completely in that section. Increase the payload and the total
image size together, then update the Nix derivation and all tests.

### Firecracker rejects `initrd_path`

This is expected for the initial TDX profile. Rebuild the kernel with
`CONFIG_INITRAMFS_SOURCE` and omit `initrd_path`. Adding a separate initrd
requires a coordinated TD-Shim handoff and Firecracker change.

### The serial log does not contain the marker

Check, in order:

1. the kernel has the intended built-in initramfs;
1. `/init` is executable;
1. `/dev/console`, `/dev/ttyS0`, and `/dev/kmsg` exist in the archive;
1. the command line includes `console=ttyS0`;
1. `/init` writes to `/dev/kmsg` before sleeping or exiting;
1. the TDX host passes the capability and launch checks;
1. the full Firecracker log contains no earlier firmware or KVM error.

### Build results differ between machines

Check these common sources of nondeterminism:

- unlocked nixpkgs or git input;
- floating Rust/NASM/compiler packages;
- live package repositories;
- filesystem timestamps in the initramfs;
- host timezone, locale, or kernel build timestamp;
- a mutable Linux configuration copied from `/boot`;
- local patches or environment variables not represented by the derivation.

## Security boundary

Serial output is deliberately host-visible and must not carry secrets. The
Nix build path also does not provide TDX attestation quote generation or
verification. Those are separate policy and trust-establishment concerns.

Keep the TDX smoke-test marker generic. If a future guest performs security-
critical work, add a documented measurement and attestation design rather than
treating successful serial output as proof of confidentiality.
