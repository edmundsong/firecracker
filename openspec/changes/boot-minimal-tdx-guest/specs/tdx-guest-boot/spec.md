## ADDED Requirements

### Requirement: TDX selection is explicit and preserves ordinary KVM defaults
The system SHALL allow an operator to explicitly select TDX for an x86_64 KVM microVM. When TDX is not selected, the system SHALL preserve existing ordinary KVM behavior. A TDX launch SHALL NOT silently fall back to an ordinary KVM VM.

#### Scenario: TDX is not selected
- **WHEN** a valid microVM configuration omits the TDX selection
- **THEN** Firecracker launches the microVM through the existing ordinary KVM path

#### Scenario: TDX is explicitly selected
- **WHEN** an operator selects TDX for an x86_64 microVM
- **THEN** Firecracker attempts to create a TDX Trust Domain and reports TDX in effective configuration

#### Scenario: TDX is selected on an unsupported architecture
- **WHEN** an operator selects TDX for a non-x86_64 host or guest architecture
- **THEN** configuration or startup fails with an error identifying the unsupported architecture

### Requirement: TDX host support is checked before guest startup
Before starting a TDX guest, Firecracker SHALL verify that the host KVM stack supports the required TDX VM operations. If support is absent or initialization fails, Firecracker SHALL return an actionable error and SHALL NOT start an ordinary KVM guest instead.

#### Scenario: Host supports TDX
- **WHEN** a TDX configuration is started on a host whose KVM stack supports the required TDX operations
- **THEN** Firecracker proceeds with TDX VM initialization

#### Scenario: Host does not support TDX
- **WHEN** a TDX configuration is started on a host without the required TDX hardware or KVM support
- **THEN** startup fails with an error identifying the unavailable TDX prerequisite
- **AND** no ordinary KVM guest is started

### Requirement: Minimal Linux TDX guest boots through operator-supplied TD-Shim
Firecracker SHALL boot an x86_64 Linux `bzImage` as a TDX guest through an operator-supplied TD-Shim image. The initial profile SHALL require a built-in initramfs and SHALL reject external initrd handoff. Firecracker SHALL initialize the TD at its TDX-defined startup state, provide the kernel and command line through TD-Shim metadata-described payload sections and a payload-info TD HOB, and allow the guest to reach userspace without requiring a virtio device. TDX startup SHALL request the SEPT #VE-disabled attribute and use split-irqchip mode with the local APIC in-kernel.

#### Scenario: TD-Shim receives minimal platform tables
- **WHEN** Firecracker provides boot data to TD-Shim
- **THEN** it provides minimal ACPI tables in TD HOB GUID extensions
- **AND** those tables describe the local APIC without advertising an unsupported IOAPIC, PIC, or PIT
- **AND** the MADT checksum is valid for the table bytes provided to the guest

This checksum requirement applies to the MADT bytes handed from Firecracker
through TD-Shim. The initial profile does not require the guest's ACPI log to be
warning-free after Linux mutates its version-0 MP wakeup entry by clearing the
mailbox address.

#### Scenario: Linux invalidates the version-0 MP wakeup mailbox after parsing
- **WHEN** Linux parses TD-Shim's version-0 MP wakeup entry
- **THEN** Linux may clear the mailbox address to disable CPU offlining
- **AND** a later checksum warning for that mutated MADT does not indicate that the original handoff checksum was invalid

#### Scenario: TD-Shim boots the configured Linux payload
- **WHEN** a compatible TD-Shim image and Linux `bzImage` with a built-in initramfs containing an init program are configured on a TDX-capable host
- **THEN** Firecracker launches the TD at the TDX-defined startup state
- **AND** TD-Shim prepares Linux boot parameters from the TD HOB and enters the kernel
- **AND** the guest reaches userspace as a TDX Trust Domain

#### Scenario: Firmware image is required for TDX
- **WHEN** TDX is selected without a configured TD-Shim image
- **THEN** Firecracker rejects startup with an error identifying the missing TDX firmware

#### Scenario: External initrd is rejected
- **WHEN** an operator configures `initrd_path` for a TDX guest
- **THEN** Firecracker rejects the configuration and explains that the kernel must contain a built-in initramfs

#### Scenario: TDX uses the supported split irqchip
- **WHEN** Firecracker creates a TDX VM
- **THEN** it enables KVM split-irqchip mode before creating vCPUs
- **AND** it does not create the ordinary in-kernel PIC/PIT/IOAPIC path

#### Scenario: Guest boot is observable on serial
- **WHEN** the initramfs init program emits a known success marker through the kernel console configured on serial
- **THEN** Firecracker exposes that marker through configured serial output
- **AND** documentation identifies serial output as data visible to the host

#### Scenario: Private firmware and handoff memory is initialized through TDX
- **WHEN** Firecracker initializes the TD-Shim image and TD handoff structures
- **THEN** it uses the supported TDX/KVM launch mechanism for guest-private memory and measurement
- **AND** it does not expose runtime private guest-memory contents through an ordinary host userspace mapping

#### Scenario: Linux payload and command line are handed to TD-Shim
- **WHEN** a TDX guest has a configured kernel and command line and no external initrd
- **THEN** Firecracker places them in the TD-Shim payload and payload-parameter sections
- **AND** it does not use the ordinary KVM Linux boot-register path to enter the kernel

### Requirement: Unsupported TDX features are rejected
For the initial TDX capability, Firecracker SHALL reject configured or requested features not supported by the minimal launch path instead of ignoring them or using ordinary KVM semantics. This includes devices and shared-memory paths, snapshots and restore, memory hotplug, ballooning, dirty tracking, and host memory backends that expose guest RAM.

#### Scenario: Unsupported device is configured
- **WHEN** an operator configures a device or shared-memory path not supported by the minimal TDX profile
- **THEN** Firecracker rejects configuration or startup with an error naming the unsupported feature

#### Scenario: Unsupported memory or lifecycle feature is requested
- **WHEN** an operator requests snapshot/restore, memory hotplug, ballooning, dirty tracking, or an incompatible host memory backend for a TDX guest
- **THEN** Firecracker rejects the request with an error naming the unsupported feature

#### Scenario: Unsupported device hotplug is requested at runtime
- **WHEN** an operator hotplugs or updates a device or requests another unsupported runtime operation on a running TDX guest
- **THEN** Firecracker rejects the request with an error naming the unsupported TDX feature

#### Scenario: Ordinary KVM continues to support existing features
- **WHEN** a feature unsupported for TDX is configured without selecting TDX
- **THEN** Firecracker applies the existing ordinary KVM behavior for that feature

### Requirement: TDX mode does not claim to provide attestation quotes
The initial TDX boot capability SHALL NOT claim to generate or verify attestation quotes. A successful boot or guest-visible TDX status check SHALL NOT be described as quote generation or verification.

#### Scenario: Quote service is requested
- **WHEN** an operator requests quote generation or verification through Firecracker as part of the initial TDX feature
- **THEN** Firecracker reports that quote services are not supported by this capability
