## Why

Firecracker currently boots ordinary KVM microVMs but does not provide an opt-in path to launch Linux as an Intel TDX Trust Domain. Add a minimal, testable TD-Shim boot profile so operators with a compatible TDX host can boot a confidential x86_64 guest without changing the default KVM behavior. This is a narrow direct-boot profile, not a general firmware-boot feature.

## What Changes

- Add explicit `guest_protection: "tdx"` selection and operator-supplied TD-Shim through the TDX `firmware_file_path` boot-source input; never silently fall back to ordinary KVM. This does not add generic UEFI/OVMF loading for ordinary VMs.
- Initialize the TDX VM and private memory through supported KVM TDX interfaces, then provide a Linux `bzImage`, command line, and handoff data through TD-Shim metadata and a TD HOB.
- Support the initial no-device profile with a built-in initramfs, configured serial output, and a hardware-gated boot-to-userspace integration test. The external-initrd restriction applies to this TD-Shim profile, not to TDX in general.
- Reject unsupported combinations and operations, including external initrd, PCI/virtio devices and shared-memory I/O, snapshots/restore, memory backends that expose guest RAM, and unsupported lifecycle changes.
- Keep TDX performance tuning, including lazy acceptance, large-page SEPT mappings, and memory prefaulting, outside this boot-validation milestone.
- Document host and artifact prerequisites, unsupported features, and that serial output is visible to the host. Do not bundle TD-Shim or provide attestation quote generation.

## Capabilities

### New Capabilities

- `tdx-guest-boot`: Launch a minimal Linux guest as an Intel TDX Trust Domain through TD-Shim, using a built-in initramfs and no guest devices.

### Modified Capabilities

None.

## Impact

- x86_64 KVM VM/vCPU creation, TDX ioctl bindings, guest-private memory setup, and launch ordering in `src/vmm/`.
- Machine configuration, boot-source API/schema, validation, error reporting, and serial output behavior.
- TD-Shim metadata validation, Linux `bzImage` payload/command-line loading, TD HOB and minimal ACPI handoff. No generic OVMF/UEFI boot path or TDX shared-device memory path is introduced.
- x86_64 seccomp policy, TDX guest documentation, unit tests, and hardware-gated functional integration tests.
