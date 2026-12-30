# Intel TDX guest support

This document describes the current minimal Intel TDX guest path in Firecracker,
the code areas it changes, and how to build and exercise it. It is a TD-Shim
Linux boot path—not a general UEFI/OVMF implementation.

## Scope and boot flow

An operator explicitly selects TDX and provides a TD-Shim image plus a Linux
`bzImage`. Firecracker validates the image and kernel, places the kernel and
command line in the TD-Shim payload sections, creates the TD handoff block
(HOB), initializes measured private memory through KVM, finalizes the TD, and
starts it. TD-Shim owns the reset-vector and Linux boot-parameter handoff.

The initial profile requires a built-in initramfs and has no PCI, virtio, or
other guest devices. It uses split irqchip with the in-kernel local APIC. The
profile is explicit and fail-closed: a TDX request never falls back to an
ordinary KVM VM.

## Code changes

| Area                          | Implementation                                                                                                                                                                                                                             |
| ----------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Machine configuration and API | Adds `guest_protection: "tdx"`, keeps ordinary KVM as the default, exposes `firmware_file_path` for TD-Shim, and updates parsing, serialization, effective configuration, and the Swagger schema.                                          |
| Validation and errors         | Rejects missing/incompatible TDX boot inputs, invalid `bzImage` or TDVF metadata, external initrd, payload/command-line overflow, unsupported host capabilities, and unsupported devices or lifecycle operations with TDX-specific errors. |
| KVM TDX lifecycle             | Adds the TDX UAPI/ioctl layer, VM-type/capability checks, SEPT #VE-disabled initialization, CPUID handling, vCPU initialization, measured initial memory, TD finalization, and launch-order validation.                                    |
| Private memory                | Adds the TDX guest-memory path for firmware and initial RAM without exposing runtime private page contents through ordinary host mappings.                                                                                                 |
| TD-Shim handoff               | Parses and validates TDVF metadata v1 sections; validates Linux `bzImage`; loads the kernel and NUL-terminated command line; builds the TD HOB with unaccepted-memory descriptors, payload-info, and ACPI table GUID HOBs.                 |
| ACPI                          | Generates a minimal local-APIC-only MADT and tests its checksum against the exact table bytes, including HOB serialization.                                                                                                                |
| Device and lifecycle policy   | Uses split irqchip and rejects unsupported devices, shared-memory I/O, host memory backends, snapshots/restore, memory hotplug, ballooning, dirty tracking, and unsupported runtime operations.                                            |
| Security policy and tests     | Updates the x86_64 seccomp policy and adds VMM/API tests plus a TDX-host-gated userspace boot integration test.                                                                                                                            |

Relevant implementation paths include `src/vmm/src/tdx/`,
`src/vmm/src/vstate/tdx.rs`, `src/vmm/src/vstate/vm.rs`,
`src/vmm/src/arch/x86_64/`, `src/vmm/src/builder.rs`, `src/vmm/src/acpi/tdx.rs`,
the machine/boot-source configuration under `src/vmm/src/vmm_config/`, and the
API/schema under `src/firecracker/`.

## Host requirements and limitations

The host must provide:

- x86_64 Intel TDX hardware with a configured TDX module.
- A Linux/KVM stack that advertises `KVM_X86_TDX_VM` through `KVM_CAP_VM_TYPES`
  and supports the TDX initialization operations used by Firecracker, including
  SEPT #VE-disabled TD initialization.
- Access to `/dev/kvm` for Firecracker and the integration test.

The initial guest profile does not support PCI or virtio devices, external
`initrd_path`, general guest shared-memory conversion, snapshots/restore, memory
hotplug, ballooning, dirty tracking, huge pages, CPU templates, SMT, GDB, or
host memory backends that expose guest RAM. The boot timer, runtime device
hotplug/update, and legacy keyboard shutdown injection are also unsupported. It
has no userspace device interrupt model, PIC, PIT, or IOAPIC. Firecracker does
not bundle TD-Shim or the guest kernel and does not provide attestation quote
generation or verification. Configured serial output is visible to the host and
must not carry secrets.

## Build Firecracker

Build using the repository development container from the repository root:

```sh
tools/devtool build --release
```

The release binary is placed under
`build/cargo_target/x86_64-unknown-linux-musl/release/`. To run the cross-target
build and clippy checks:

```sh
tools/devtool checkbuild --all
```

The experimental Nix build under `cc-build/` pins nixpkgs, Rust, Linux,
TD-Shim, and the TD-Shim `ring` dependency. In the recorded development
environment, `nix flake check`, the artifact build, a repeat kernel build, and
the hardware-gated Firecracker TDX smoke test passed. The test command is
`nix run .#test-tdx -- ..` from `cc-build/`; it needs a TDX-capable host. The
included `manifest.json` is artifact-integrity metadata only: it is not a
TDX measurement model, attestation quote, or signed release manifest. See
[`cc-build/README.md`](../cc-build/README.md) for reproduction steps, exact
recorded hashes, and limitations.

## Build a TD-Shim image

TD-Shim is an external, operator-supplied project. Use a pinned TD-Shim source
revision, a pinned Rust toolchain, NASM, and the `x86_64-unknown-none` target.
Initialize its submodules and run its preparation script as described by the
TD-Shim README. The payload section must be large enough for the complete test
kernel; the upstream default may be too small.

The source repository is
[`confidential-containers/td-shim`](https://github.com/confidential-containers/td-shim).
The image used for this test setup was built from revision
`b86fa6b1987e26e26150673a366b3fcb86fb6d70` (the diagnostic image used during
investigation adds logging only). Firecracker does not download this source or
ship a prebuilt TD-Shim image.

For example, clone the source, pin the tested revision, and prepare its
submodules:

```sh
git clone --recurse-submodules https://github.com/confidential-containers/td-shim.git
cd td-shim
git checkout b86fa6b1987e26e26150673a366b3fcb86fb6d70
git submodule update --init --recursive
./sh_script/preparation.sh
rustup target add x86_64-unknown-none
nasm --version
```

The tested environment used NASM 2.16.03. Install NASM through the host's
package manager if it is not already available.

The locally tested image used a 32 MiB payload and 48 MiB total image. In a
TD-Shim checkout, create a layout file with the tested sizing (adjust section
sizes only when you understand the metadata and firmware constraints):

```sh
cat > tdx-test-layout.json <<'EOF'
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
EOF
```

Build the Linux-payload TD-Shim image:

```sh
cargo image --release \
  --layout "$PWD/tdx-test-layout.json" \
  --output "$PWD/td-shim-32m.bin"
```

The resulting TDVF metadata must be version 1 and include the boot firmware,
configuration firmware, temporary-memory, TD HOB, payload, and payload-parameter
sections supported by Firecracker. Check the finished image and payload capacity
before using it. See the
[TD-Shim build guide](https://github.com/confidential-containers/td-shim#build)
for project prerequisites and the `cargo image` workflow.

## Build a TDX Linux kernel with a built-in initramfs

Use a Linux kernel with Intel TDX guest support. Linux kernel source is
available from [kernel.org](https://www.kernel.org/); the exact source archive
used for the tested guest was
[`linux-6.18.10.tar.xz`](https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.18.10.tar.xz).
Start from a known-good TDX guest configuration for the target kernel; the test
host's kernel config was used as the starting point in this environment. See the
[Linux x86 TDX documentation](https://docs.kernel.org/arch/x86/tdx.html) for
guest-kernel support details.

Download and unpack the tested source version with:

```sh
curl -fLO https://cdn.kernel.org/pub/linux/kernel/v6.x/linux-6.18.10.tar.xz
tar -xf linux-6.18.10.tar.xz
cd linux-6.18.10
```

There is no Firecracker-specific binary kernel download. Build `bzImage` from
kernel source with TDX guest support and the required built-in initramfs.

The built-in initramfs must contain `/init` and the devices it uses. For the
test profile, provide at least:

```text
/init                 executable that writes TDX_BOOT_OK to /dev/kmsg
/dev/console          character device 5:1
/dev/kmsg             character device 1:11
/dev/ttyS0             character device 4:64 (if the initramfs uses it)
```

`/init` should emit the marker at emergency log priority (for example by writing
`<3>TDX_BOOT_OK` to `/dev/kmsg`) and remain alive. The test uses `console=ttyS0`
and observes the marker on serial; it does not depend on a UART interrupt path.

Set `CONFIG_INITRAMFS_SOURCE` to the initramfs directory and build `bzImage`.
For example, starting from an existing kernel configuration:

```sh
cp /path/to/tdx-kernel.config .config
scripts/config --enable INTEL_TDX_GUEST
scripts/config --enable ACPI
scripts/config --set-str INITRAMFS_SOURCE /absolute/path/to/tdx-initramfs
make olddefconfig
make -j"$(nproc)" bzImage
```

The resulting kernel is `arch/x86/boot/bzImage`. Firecracker currently rejects
an external `initrd_path` in this profile, so verify that the initramfs is
embedded in the kernel and that the TD-Shim payload section can hold the entire
kernel image.

## Configure and launch

The essential API settings are:

```json
{
  "machine_config": {
    "vcpu_count": 1,
    "mem_size_mib": 512,
    "guest_protection": "tdx"
  },
  "boot_source": {
    "kernel_image_path": "/path/to/tdx-bzImage",
    "firmware_file_path": "/path/to/td-shim-32m.bin",
    "boot_args": "console=ttyS0 panic=1 initcall_blacklist=i8042_init"
  }
}
```

TDX-specific required flags `pci=off` and `swiotlb=0,noforce` are appended by
Firecracker **after** operator-supplied boot arguments. This ordering prevents
custom arguments from re-enabling PCI or SWIOTLB. Do not configure devices or
an external initrd. Under jailer, make both images available within the
jailer's resource setup, as with other boot artifacts.

## Run the hardware-gated test

The functional test skips unless the host is x86_64, KVM advertises the TDX VM
type, and both artifact paths are supplied. From the repository root, set the
paths as visible inside the devtool container (`/firecracker` is the repository
mount in the standard devtool environment):

```sh
FC_TEST_SKIP_ARTIFACT_COPY=1 \
FC_TEST_TDX_BOOT_TIMEOUT=60 \
FC_TEST_TDX_SHIM=/firecracker/build/tdx-test-artifacts/td-shim-32m.bin \
FC_TEST_TDX_KERNEL=/firecracker/build/tdx-test-artifacts/vmlinuz-6.18.10-tdx-builtin-initramfs \
tools/devtool -y test --no-artifacts-check --no-kvm-check -- \
  integration_tests/functional/test_tdx.py -q
```

On the tested TDX host this test passed and observed `TDX_BOOT_OK`. Generated
TD-Shim and kernel artifacts are local test inputs; they are not checked in or
built by Firecracker.

## Test results and known Linux MADT warning

Validation recorded for this implementation:

- Full serial VMM library test suite: **1,147 passed, 0 failed** on the final
  rerun. An earlier parallel run had TAP `EBUSY` failures; the serial rerun
  passed.
- Targeted TDX metadata, HOB, ACPI, boot-protocol, resource-validation, and
  SEPT-VE tests passed; the TDX API parsing test passed.
- Seccomp policy validation: **4 passed**.
- `tools/devtool checkstyle --no-clippy`: **21 passed, 4 skipped**.
- `tools/devtool checkbuild --all`: passed for x86_64 and aarch64; clippy with
  warnings denied passed.
- TDX-host-gated integration test: **1 passed**. It booted through the built-in
  initramfs and observed `TDX_BOOT_OK` on serial. This proves userspace boot on
  the tested host, not attestation or remote acceptance.
- `git diff --check`: passed.

The tested Linux kernel logs:

```text
ACPI BIOS Warning (bug): Incorrect checksum in table [APIC] - 0x24, should be 0x14
```

This warning is caused by Linux's MP wakeup handling, not by an invalid initial
Firecracker-to-TD-Shim checksum handoff. Firecracker generates and serializes a
52-byte MADT with a valid checksum; unit tests verify the original bytes and
exact HOB serialization. TD-Shim appends a version-0 MP wakeup entry, producing
a valid 68-byte MADT. Linux caches the entry's mailbox address, then clears the
MADT field to disable CPU offlining because that entry has no reset vector.
ACPICA later checks the mutated table, which causes the warning. The test
acceptance criterion therefore validates the initial handoff bytes and requires
the userspace marker; it does not require a warning-free post-parse log.

The pinned Nix artifact build, repeat kernel build, and `nix flake check` results
are documented with exact commands and artifact hashes in
[`cc-build/README.md`](../cc-build/README.md).
