## Context

The current x86_64 KVM path creates an ordinary VM, maps guest memory into the VMM, and directly initializes Linux boot state. TDX requires a different trust and launch boundary: the guest starts at the TDX-defined reset state, private memory must be initialized and measured through KVM, and the VMM must not expose runtime private guest-memory contents through an ordinary userspace mapping.

This change adds a narrow TDX mode on the existing KVM microVM path. An operator supplies a TD-Shim image and a Linux `bzImage`; Firecracker reads the supported TDVF metadata subset, places the payload and NUL-terminated command line in metadata-described private sections, builds the TD HOB, and finalizes the TD only after its initial private pages are installed. TD-Shim prepares Linux boot parameters and enters the kernel. The first profile has no devices or general shared-memory channel, uses a built-in initramfs, and relies on configured serial output for a userspace boot marker.

The implementation was ported into this repository and exercised on a TDX host. The guest boots successfully, but Linux reports an APIC/MADT checksum warning after it intentionally clears the version-0 MP wakeup mailbox address to disable CPU offlining. The original MADT checksum is valid before that Linux mutation. Acceptance is based on the checksum-valid initial handoff and userspace boot; this known post-parse warning is documented and is not treated as a handoff failure.

## Goals / Non-Goals

**Goals:**

- Preserve ordinary KVM behavior by default and make TDX explicit; never downgrade a requested TDX launch to ordinary KVM.
- Validate x86_64, host KVM/TDX capabilities, required firmware, kernel format, and supported launch configuration before startup.
- Implement the ABI-correct TDX VM/vCPU lifecycle and initialize measured private memory without exposing runtime private contents through ordinary host mappings.
- Boot a Linux `bzImage` through operator-supplied TD-Shim metadata and TD HOB handoff, using a built-in initramfs and no required virtio device.
- Retain serial output and add deterministic unit coverage plus a TDX-host-gated integration test that checks a userspace success marker.
- Reject unsupported features explicitly and document host prerequisites, limitations, and serial-output disclosure.
- Validate the MADT/ACPI HOB checksum against the exact bytes handed off, and document known guest-side ACPI mutations separately.

**Non-Goals:**

- Virtio, PCI, passthrough, general guest shared-memory conversion, or external device interrupt delivery.
- External `initrd_path`; the initial guest kernel must contain its initramfs.
- Snapshot/restore, dirty tracking, memory hotplug, ballooning, live migration, host memory backends that expose guest RAM, or other unsupported memory configurations.
- Firecracker-managed attestation quote generation or verification.
- Bundling/provisioning TD-Shim or provisioning host BIOS, TDX module, QGS, or quote verification.
- Non-x86_64 architectures or other confidential-computing backends.

## Decisions

### Model TDX as an explicit KVM guest protection mode

Add `guest_protection: "tdx"` to machine configuration and use the existing `firmware_file_path` boot-source field for the operator-provided TD-Shim image. Keep ordinary KVM as the default. Do not reuse Nitro Enclave configuration or endpoints: Nitro Enclaves use a different backend, memory contract, and lifecycle. Reflect fields and validation in the API schema, serialization, and effective configuration.

Alternative considered: infer TDX from firmware or silently switch VM type. Rejected because implicit selection makes the confidentiality boundary unclear and could run a requested protected guest as an ordinary VM.

### Isolate TDX UAPI and launch ordering

Add a narrow TDX abstraction around VM-type capability checks, TDX VM/vCPU initialization, memory measurement, and TD finalization. Use supported typed interfaces where available and keep any missing UAPI structures/ioctl wrappers localized rather than scattering ioctl details across the generic builder. Preserve operation names and KVM errno/TDX `hw_error` in startup errors.

The launch coordinator must enforce the supported order: check `KVM_CAP_VM_TYPES`; create a `KVM_X86_TDX_VM`; prepare CPUID and initialize the TD with SEPT #VE disabled; enable split irqchip before vCPU creation; create/configure vCPUs and perform TDX vCPU initialization; install and measure initial private memory; then finalize before running. Any missing capability or failed ioctl is fatal. Linux guest requirements make SEPT #VE-disabled support mandatory for this profile.

Alternative considered: add TDX conditionals throughout ordinary VM creation and boot. Rejected because it obscures the protocol order and risks changing non-TDX launch behavior.

### Let TD-Shim own the Linux handoff

Validate the supported TDVF metadata v1 pointer/GUID and required section types, bounds, alignment, overlaps, and metadata placement. Validate the kernel as a 64-bit Linux `bzImage`. Populate the metadata-described payload and parameter sections, including a NUL-terminated command line, and construct the TD HOB with unaccepted-memory descriptors, payload-info, and minimal ACPI HOB entries. TD-Shim—not Firecracker's ordinary direct-boot register setup—prepares Linux boot parameters and enters the kernel. Append `pci=off` and `swiotlb=0,noforce` after operator arguments for the no-PCI/no-DMA initial profile.

Do not implement `fw_cfg` for this path: TD-Shim consumes metadata, payload sections, and HOBs. Reject external initrd until the supported TD-Shim contract can hand it to Linux.

### Use a minimal local-APIC-only platform profile

Use split irqchip with the local APIC in kernel and omit the ordinary PIC/PIT/IOAPIC and userspace device-interrupt paths. Generate only the ACPI data needed for this profile, with a local-APIC-only MADT, and pass it through TD-Shim ACPI GUID HOBs. Validate all generated table checksums, including the MADT checksum, against the exact bytes handed off. Linux may later clear the mailbox address in TD-Shim's version-0 MP wakeup entry and emit a checksum warning for that mutated table; this is documented behavior and does not invalidate the original handoff.

### Fail closed on unsupported TDX configurations

Reject unsupported devices and runtime changes, external initrd, snapshot/restore, memory hotplug and other unsupported lifecycle features, and memory backends that would expose private guest RAM. Include the unsupported feature and TDX mode in errors. Keep TDX-specific runtime/persistence state out of ordinary snapshot handling until a separate design exists.

Alternative considered: accept unsupported settings and ignore them. Rejected because this can mislead operators about what the guest can use and about the protection they requested.

### Keep hardware validation separate from portable tests

Add unit tests for defaults, parsing, metadata and HOB validation, capability/error handling, launch ordering, and unsupported-feature rejection. Add a functional test gated on x86_64 TDX capability and operator-supplied TD-Shim/kernel artifacts; it must verify a userspace serial marker. Do not check generated firmware/kernel test artifacts into the repository. Document reproducibility inputs for locally built artifacts.

Serial is an intentional host-visible channel. Documentation and tests must not imply that serial output is protected by TDX or that a successful boot proves quote-based attestation.

## Risks / Trade-offs

- [KVM TDX UAPI availability differs across kernel and Rust binding versions] → Confirm the target ABI and pinned dependency APIs, isolate minimal missing wrappers, and fail clearly for unsupported hosts.
- [TDX initialization has strict ordering and private-page state rules] → Keep ordering in a dedicated coordinator and cover transitions and failures with unit tests.
- [TD-Shim images vary in metadata layout and payload capacity] → Pin/document the supported metadata subset, validate every section, and reject unsupported images before launch.
- [Minimal split-irqchip mode has no external device interrupt model] → Keep the initial profile device-free and explicitly reject device attachment/runtime operations.
- [Linux changes the valid version-0 MP wakeup entry by zeroing its mailbox address, then later reports a checksum warning for the mutated MADT] → Keep byte-exact Firecracker checksum tests and document the expected Linux behavior; do not require a warning-free guest log for this minimal boot profile.
- [TDX hardware is not available in ordinary CI] → Separate portable unit/API tests from the gated hardware test and make skip conditions and prerequisites explicit.
- [Serial can disclose guest data to the host] → Document the disclosure and use only a known marker for the integration test.

## Migration Plan

No migration is required. TDX is opt-in and existing configurations must continue through the ordinary KVM path unchanged. Operators can return to ordinary KVM by removing the TDX selection. If host or TD-Shim prerequisites are missing, startup fails with an actionable error and never falls back to ordinary KVM.

## Open Questions

- Which minimum Linux/KVM ABI and host TDX setup will be supported in user-facing documentation? Prefer capability checks over kernel-version checks because TDX support can be backported.
- Which TD-Shim revision and metadata/layout fixture should be documented for reproducible hardware testing?
- Should the hardware test additionally verify guest-visible TDX state, beyond successful userspace startup, without implying an attestation quote?
