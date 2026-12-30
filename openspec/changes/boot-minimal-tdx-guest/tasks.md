## 1. Confirm the TDX and TD-Shim contract

- [x] 1.1 Confirm the target Linux/KVM TDX ABI, required ioctl ordering, SEPT #VE-disabled attribute, split-irqchip requirements, and existing pinned Rust binding support.
- [x] 1.2 Document the supported TDVF metadata v1 section subset, Linux `bzImage` requirements, built-in initramfs restriction, operator-provided firmware/kernel inputs, and serial success signal.
- [x] 1.3 Record TDX startup state transitions and map capability/ioctl failures to actionable errors before integrating the generic VM builder.

## 2. Add explicit configuration and fail-closed validation

- [x] 2.1 Add opt-in `guest_protection: "tdx"` machine configuration and use `firmware_file_path` for TD-Shim; update API schema, parsing, serialization, effective configuration, and documentation.
- [x] 2.2 Preserve ordinary KVM defaults and add tests proving TDX is never silently downgraded when configuration, host support, or initialization fails.
- [x] 2.3 Validate architecture, TD-Shim presence, kernel format, and TDX/boot-source compatibility; reject external `initrd_path` with a clear error.
- [x] 2.4 Reject unsupported devices, host memory backends, snapshots/restore, memory/lifecycle operations, and runtime updates for TDX with feature-specific errors.

## 3. Implement TDX KVM lifecycle and private memory

- [x] 3.1 Add a narrowly scoped TDX KVM abstraction for TDX capability checks, VM creation, VM/vCPU initialization, memory measurement, and finalization; isolate any missing UAPI bindings/ioctl wrappers.
- [x] 3.2 Implement and test the required launch ordering, including CPUID setup, SEPT #VE-disabled attributes, split irqchip before vCPU creation, vCPU TDX initialization, measured initial memory, and finalization before run.
- [x] 3.3 Add the TDX private guest-memory path without exposing runtime private page contents through ordinary host userspace mappings.
- [x] 3.4 Preserve KVM errno/TDX hardware error context and identify the failed operation in capability and initialization failures.

## 4. Implement TD-Shim payload and ACPI handoff

- [x] 4.1 Parse and validate supported TDVF metadata v1 pointers/GUIDs and section types, bounds, alignment, overlaps, required sections, and embedded metadata placement.
- [x] 4.2 Validate the kernel as a 64-bit Linux `bzImage`; load it and a NUL-terminated command line into metadata-described private payload sections, appending the no-PCI/no-SWIOTLB profile arguments.
- [x] 4.3 Construct the TD HOB with unaccepted-memory descriptors, payload-info, and local-APIC-only ACPI GUID HOBs; remove any TDX-specific `fw_cfg` handoff dependency.
- [x] 4.4 Verify MADT/ACPI checksum generation and add tests that validate checksums against the exact table bytes passed in the HOB; record any downstream firmware/guest warning separately.
- [x] 4.5 Verify TD-Shim owns the Linux boot-parameter handoff and that Firecracker does not use ordinary direct-boot register setup for the TDX guest.

## 5. Verify, document, and secure the feature

- [x] 5.1 Add unit tests for default compatibility, API parsing, metadata and HOB validation, capability/error cases, launch ordering, private-memory handling, and unsupported-feature rejection.
- [x] 5.2 Add an x86_64 TDX-host-gated integration test using operator-supplied TD-Shim/kernel artifacts that boots to userspace and checks a known serial marker; ensure unsupported hosts or missing artifacts skip clearly.
- [x] 5.3 Run the hardware-gated test and verify userspace boot with a checksum-valid initial MADT handoff; document Linux's known post-parse mutation and record required host/artifact prerequisites.
- [x] 5.4 Update x86_64 seccomp policy only for required TDX/KVM operations and run policy/style checks.
- [x] 5.5 Document host setup, minimal guest artifacts/configuration, built-in initramfs and unsupported-feature constraints, serial-output host visibility, and absence of Firecracker-managed attestation quotes.
- [x] 5.6 Run relevant VMM/unit/API tests, checkstyle, build/clippy checks, and `git diff --check`; record hardware-only validation separately from portable CI results.

Validation note: the revised hardware-gated test passed with the original
TD-Shim and Linux artifacts. It checks the userspace marker; byte-exact unit
tests validate the initial MADT checksum and HOB serialization. The known Linux
post-parse warning is documented and is not treated as an invalid initial
handoff. The serial VMM unit suite passed 1,147 tests on the final rerun. The
TDX API parsing test, seccomp policy validation, checkstyle, checkbuild/clippy,
and `git diff --check` also passed. See
`docs/tdx-support.md` for the consolidated test results and MADT-warning explanation.

The ACPI unit test verifies the generated one-vCPU MADT is 52 bytes with a zero
checksum, and the TD HOB test verifies those same checksummed bytes are preserved
exactly. TD-Shim appends a version-0 MP wakeup entry and generates a valid
68-byte MADT. Linux then zeroes that entry's mailbox address and later reports a
checksum warning. The acceptance criterion requires a valid initial handoff and
userspace boot, not a warning-free post-parse log; task 5.3 is complete under
that criterion.
