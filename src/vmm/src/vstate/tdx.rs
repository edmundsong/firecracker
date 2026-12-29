// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Minimal Linux KVM TDX UAPI bindings.
//!
//! The repository's pinned `kvm-bindings`/`kvm-ioctls` versions include the TDX
//! VM type and typed VM creation, but not the TDX command structures. Keep the
//! missing UAPI surface here until upstream bindings expose reviewed wrappers.

use std::io;
use std::os::fd::AsRawFd;

use kvm_bindings::{CpuId, KVM_MAX_CPUID_ENTRIES, kvm_cpuid_entry2};
use kvm_ioctls::{VcpuFd, VmFd};

#[cfg(any(target_env = "musl", test))]
const KVMIO: u32 = 0xae;
#[cfg(any(target_env = "musl", test))]
const KVM_MEMORY_ENCRYPT_OP_NR: u32 = 0xba;
#[cfg(any(target_env = "musl", test))]
const IOC_READ: u32 = 2;
#[cfg(any(target_env = "musl", test))]
const IOC_WRITE: u32 = 1;

/// KVM paravirtual hypercall used by a TD guest to change shared/private GPA state.
pub(crate) const KVM_HC_MAP_GPA_RANGE: u64 = 12;
const KVM_TDX_MEASURE_MEMORY_REGION: u32 = 1;
const TDX_TD_ATTR_SEPT_VE_DISABLE: u64 = 1 << 28;

/// Linux `KVM_MEMORY_ENCRYPT_OP`, encoded as `_IOWR(KVMIO, 0xba, unsigned long)`.
#[cfg(target_env = "musl")]
const KVM_MEMORY_ENCRYPT_OP: libc::Ioctl =
    i32::from_ne_bytes(iowr(KVMIO, KVM_MEMORY_ENCRYPT_OP_NR, 8).to_ne_bytes());
#[cfg(not(target_env = "musl"))]
const KVM_MEMORY_ENCRYPT_OP: libc::Ioctl = 0xc008_aeba;

#[cfg(any(target_env = "musl", test))]
const fn iowr(ioctl_type: u32, nr: u32, size: u32) -> u32 {
    let direction = IOC_READ | IOC_WRITE;
    (direction << 30) | (size << 16) | (ioctl_type << 8) | nr
}

/// TDX subcommands carried by `KVM_MEMORY_ENCRYPT_OP`.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TdxCommandId {
    /// Query the TDX module and KVM capabilities for this VM.
    Capabilities = 0,
    /// Initialize a TDX VM; must precede vCPU creation.
    InitVm = 1,
    /// Initialize one TDX vCPU.
    InitVcpu = 2,
    /// Add initial private guest memory, optionally extending measurement.
    InitMemRegion = 3,
    /// Finalize initial TD measurement and make it runnable.
    FinalizeVm = 4,
    /// Read the CPUID values virtualized by the TDX module.
    GetCpuid = 5,
}

/// Common request structure for the VM- and vCPU-scoped TDX commands.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KvmTdxCommand {
    /// A [`TdxCommandId`] value.
    pub id: u32,
    /// Command-specific flags.
    pub flags: u32,
    /// Immediate value or userspace pointer, as defined by the command.
    pub data: u64,
    /// Hardware-defined TDX error detail, written by KVM.
    pub hw_error: u64,
}

/// Initial private-memory region description for `KVM_TDX_INIT_MEM_REGION`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KvmTdxInitMemRegion {
    /// Page-aligned userspace source address, or zero when supported by KVM.
    pub source_addr: u64,
    /// Page-aligned guest physical address.
    pub gpa: u64,
    /// Number of pages to initialize.
    pub nr_pages: u64,
}

/// Flexible CPUID array embedded at the end of TDX VM/capability structures.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KvmTdxCpuid {
    /// Number of following `kvm_cpuid_entry2` values.
    pub nent: u32,
    /// Reserved; must be zero.
    pub padding: u32,
    /// Flexible array member.
    pub entries: [kvm_cpuid_entry2; 0],
}

/// Fixed prefix of `struct kvm_tdx_init_vm`; the CPUID FAM follows this prefix.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct KvmTdxInitVm {
    /// TD attributes.
    pub attributes: u64,
    /// Extended feature mask.
    pub xfam: u64,
    /// TD configuration identity measurement.
    pub mrconfigid: [u64; 6],
    /// TD owner measurement.
    pub mrowner: [u64; 6],
    /// TD owner configuration measurement.
    pub mrownerconfig: [u64; 6],
    /// Reserved TD parameter space; must be zero.
    pub reserved: [u64; 12],
    /// CPUID header followed by the configured CPUID entries.
    pub cpuid: KvmTdxCpuid,
}

/// Fixed prefix of `struct kvm_tdx_capabilities`; the CPUID FAM follows it.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct KvmTdxCapabilities {
    /// Supported TD attributes.
    pub supported_attrs: u64,
    /// Supported extended feature mask.
    pub supported_xfam: u64,
    /// Kernel-handled TDVMCALL subfunctions in R11.
    pub kernel_tdvmcallinfo_1_r11: u64,
    /// Userspace-forwarded TDVMCALL subfunctions in R11.
    pub user_tdvmcallinfo_1_r11: u64,
    /// Kernel-handled TDVMCALL subfunctions in R12.
    pub kernel_tdvmcallinfo_1_r12: u64,
    /// Userspace-forwarded TDVMCALL subfunctions in R12.
    pub user_tdvmcallinfo_1_r12: u64,
    /// Reserved; must be zero.
    pub reserved: [u64; 250],
    /// CPUID header followed by configurable CPUID entries.
    pub cpuid: KvmTdxCpuid,
}

impl Default for KvmTdxCapabilities {
    fn default() -> Self {
        Self {
            supported_attrs: 0,
            supported_xfam: 0,
            kernel_tdvmcallinfo_1_r11: 0,
            user_tdvmcallinfo_1_r11: 0,
            kernel_tdvmcallinfo_1_r12: 0,
            user_tdvmcallinfo_1_r12: 0,
            reserved: [0; 250],
            cpuid: KvmTdxCpuid::default(),
        }
    }
}

/// Aligned storage for a TDX capabilities FAM structure.
struct TdxCapabilitiesBuffer {
    words: Vec<u64>,
}

impl TdxCapabilitiesBuffer {
    fn new(cpuid_capacity: usize) -> Self {
        let bytes = std::mem::size_of::<KvmTdxCapabilities>()
            + cpuid_capacity * std::mem::size_of::<kvm_cpuid_entry2>();
        let mut buffer = Self {
            words: vec![0; bytes.div_ceil(std::mem::size_of::<u64>())],
        };
        // SAFETY: The allocation is aligned and large enough for the FAM capacity.
        unsafe {
            (*buffer.words.as_mut_ptr().cast::<KvmTdxCapabilities>())
                .cpuid
                .nent = u32::try_from(cpuid_capacity).expect("KVM CPUID capacity fits u32");
        }
        buffer
    }

    fn as_mut_ptr(&mut self) -> *mut KvmTdxCapabilities {
        self.words.as_mut_ptr().cast()
    }

    fn supported_attrs(&self) -> u64 {
        // SAFETY: `words` is aligned and sized for `KvmTdxCapabilities`.
        unsafe {
            self.words
                .as_ptr()
                .cast::<KvmTdxCapabilities>()
                .read()
                .supported_attrs
        }
    }

    fn supported_xfam(&self) -> u64 {
        // SAFETY: `words` is aligned and sized for `KvmTdxCapabilities`.
        unsafe {
            self.words
                .as_ptr()
                .cast::<KvmTdxCapabilities>()
                .read()
                .supported_xfam
        }
    }

    fn cpuid_entries(&self) -> &[kvm_cpuid_entry2] {
        // SAFETY: KVM writes `nent` within the allocated FAM capacity supplied above.
        let header = unsafe { &*self.words.as_ptr().cast::<KvmTdxCapabilities>() };
        // SAFETY: The allocation includes the FAM area declared by the kernel-updated `nent`.
        let entries = unsafe {
            self.words
                .as_ptr()
                .cast::<u8>()
                .add(std::mem::size_of::<KvmTdxCapabilities>())
                .cast::<kvm_cpuid_entry2>()
        };
        // SAFETY: KVM reports the initialized entry count in the structure header.
        unsafe { std::slice::from_raw_parts(entries, header.cpuid.nent as usize) }
    }
}

/// Aligned storage for the `kvm_tdx_init_vm` CPUID FAM structure.
struct TdxInitVmBuffer {
    words: Vec<u64>,
}

impl TdxInitVmBuffer {
    fn new(cpuid: &[kvm_cpuid_entry2], attributes: u64) -> Self {
        let bytes = std::mem::size_of::<KvmTdxInitVm>() + std::mem::size_of_val(cpuid);
        let mut buffer = Self {
            words: vec![0; bytes.div_ceil(std::mem::size_of::<u64>())],
        };
        // SAFETY: The allocation is u64-aligned and large enough for the header and FAM entries.
        unsafe {
            let init_vm = buffer.words.as_mut_ptr().cast::<KvmTdxInitVm>();
            (*init_vm).attributes = attributes;
            (*init_vm).cpuid.nent = u32::try_from(cpuid.len()).expect("CPUID count fits u32");
            let entries = buffer
                .words
                .as_mut_ptr()
                .cast::<u8>()
                .add(std::mem::size_of::<KvmTdxInitVm>())
                .cast::<kvm_cpuid_entry2>();
            std::ptr::copy_nonoverlapping(cpuid.as_ptr(), entries, cpuid.len());
        }
        buffer
    }

    fn as_mut_ptr(&mut self) -> *mut KvmTdxInitVm {
        self.words.as_mut_ptr().cast()
    }
}

/// Aligned storage for the `kvm_cpuid2` structure returned by TDX.
struct TdxCpuidBuffer {
    words: Vec<u64>,
}

impl TdxCpuidBuffer {
    fn new(capacity: usize) -> Self {
        let bytes =
            std::mem::size_of::<KvmTdxCpuid>() + capacity * std::mem::size_of::<kvm_cpuid_entry2>();
        let mut buffer = Self {
            words: vec![0; bytes.div_ceil(std::mem::size_of::<u64>())],
        };
        // SAFETY: The allocation is aligned and large enough for the CPUID FAM capacity.
        unsafe {
            (*buffer.words.as_mut_ptr().cast::<KvmTdxCpuid>()).nent =
                u32::try_from(capacity).expect("KVM CPUID capacity fits u32");
        }
        buffer
    }

    fn as_mut_ptr(&mut self) -> *mut KvmTdxCpuid {
        self.words.as_mut_ptr().cast()
    }

    fn entries(&self) -> &[kvm_cpuid_entry2] {
        // SAFETY: KVM writes `nent` within the FAM capacity supplied above.
        let header = unsafe { &*self.words.as_ptr().cast::<KvmTdxCpuid>() };
        // SAFETY: The allocation includes the FAM area declared by the kernel-updated `nent`.
        let entries = unsafe {
            self.words
                .as_ptr()
                .cast::<u8>()
                .add(std::mem::size_of::<KvmTdxCpuid>())
                .cast::<kvm_cpuid_entry2>()
        };
        // SAFETY: KVM reports the initialized entry count in the structure header.
        unsafe { std::slice::from_raw_parts(entries, header.nent as usize) }
    }
}

fn filter_cpuid(
    host_cpuid: &[kvm_cpuid_entry2],
    configurable_cpuid: &[kvm_cpuid_entry2],
) -> Vec<kvm_cpuid_entry2> {
    host_cpuid
        .iter()
        .filter_map(|host| {
            configurable_cpuid
                .iter()
                .find(|config| config.function == host.function && config.index == host.index)
                .map(|config| kvm_cpuid_entry2 {
                    function: host.function,
                    index: host.index,
                    flags: host.flags,
                    eax: host.eax & config.eax,
                    ebx: host.ebx & config.ebx,
                    ecx: host.ecx & config.ecx,
                    edx: host.edx & config.edx,
                    ..Default::default()
                })
        })
        .collect()
}

/// Query TDX VM capabilities, filter host CPUID to the KVM-configurable bits,
/// and initialize the TD with that canonical CPUID configuration.
pub(crate) fn initialize_vm(vm: &VmFd, host_cpuid: &CpuId) -> Result<(), TdxIoctlError> {
    let mut capabilities = TdxCapabilitiesBuffer::new(KVM_MAX_CPUID_ENTRIES);
    vm_command(
        vm,
        TdxCommandId::Capabilities,
        0,
        capabilities.as_mut_ptr() as usize as u64,
    )?;

    let supported_attrs = capabilities.supported_attrs();
    validate_supported_attributes(supported_attrs)?;

    // Linux requires SEPT #VE to be disabled for normal kernel-memory accesses.
    // Request the TDX attribute at VM initialization; XFAM remains the baseline.
    let cpuid = filter_cpuid(host_cpuid.as_slice(), capabilities.cpuid_entries());
    let mut init_vm = TdxInitVmBuffer::new(&cpuid, TDX_TD_ATTR_SEPT_VE_DISABLE);
    vm_command(
        vm,
        TdxCommandId::InitVm,
        0,
        init_vm.as_mut_ptr() as usize as u64,
    )?;
    let _supported_xfam = capabilities.supported_xfam();
    Ok(())
}

/// Query the complete CPUID view virtualized by the TDX module for an initialized vCPU.
pub(crate) fn get_vcpu_cpuid(vcpu: &VcpuFd) -> Result<Vec<kvm_cpuid_entry2>, TdxIoctlError> {
    let mut cpuid = TdxCpuidBuffer::new(KVM_MAX_CPUID_ENTRIES);
    vcpu_command(
        vcpu,
        TdxCommandId::GetCpuid,
        0,
        cpuid.as_mut_ptr() as usize as u64,
    )?;
    Ok(cpuid.entries().to_vec())
}

/// A failed TDX ioctl, retaining both Linux errno and the TDX hardware status.
#[derive(Debug, thiserror::Error, displaydoc::Display)]
pub(crate) enum TdxIoctlError {
    /// KVM TDX command {command:?} failed: {source}; TDX hardware error: {hw_error:#x}
    Command {
        /// TDX subcommand that failed.
        command: TdxCommandId,
        /// Linux/KVM ioctl error.
        source: io::Error,
        /// Hardware-defined TDX error returned by KVM.
        hw_error: u64,
    },
    /// Host TDX module does not support required TD attribute {0:#x}.
    UnsupportedRequiredAttribute(u64),
    /// Invalid TDX initial-memory range (source {source_addr:#x}, GPA {guest_addr:#x}, size {size:#x}).
    InvalidMemoryRegion {
        /// Host source address.
        source_addr: u64,
        /// Guest physical address.
        guest_addr: u64,
        /// Region size in bytes.
        size: u64,
    },
}

fn validate_supported_attributes(supported_attrs: u64) -> Result<(), TdxIoctlError> {
    if supported_attrs & TDX_TD_ATTR_SEPT_VE_DISABLE == 0 {
        return Err(TdxIoctlError::UnsupportedRequiredAttribute(
            TDX_TD_ATTR_SEPT_VE_DISABLE,
        ));
    }
    Ok(())
}

/// Issue a VM-scoped TDX command.
pub(crate) fn vm_command(
    vm: &VmFd,
    command: TdxCommandId,
    flags: u32,
    data: u64,
) -> Result<(), TdxIoctlError> {
    issue_command(vm.as_raw_fd(), command, flags, data)
}

/// Issue a vCPU-scoped TDX command.
pub(crate) fn vcpu_command(
    vcpu: &VcpuFd,
    command: TdxCommandId,
    flags: u32,
    data: u64,
) -> Result<(), TdxIoctlError> {
    issue_command(vcpu.as_raw_fd(), command, flags, data)
}

/// Initialize a TDX private-memory region from a page-aligned userspace source.
pub(crate) fn initialize_memory_region(
    vcpu: &VcpuFd,
    source_addr: u64,
    guest_addr: u64,
    size: u64,
    measure: bool,
) -> Result<(), TdxIoctlError> {
    if size == 0 || !size.is_multiple_of(4096) || !guest_addr.is_multiple_of(4096) {
        return Err(TdxIoctlError::InvalidMemoryRegion {
            source_addr,
            guest_addr,
            size,
        });
    }
    if source_addr != 0 && !source_addr.is_multiple_of(4096) {
        return Err(TdxIoctlError::InvalidMemoryRegion {
            source_addr,
            guest_addr,
            size,
        });
    }
    let mut region = KvmTdxInitMemRegion {
        source_addr,
        gpa: guest_addr,
        nr_pages: size / 4096,
    };
    let flags = if measure {
        KVM_TDX_MEASURE_MEMORY_REGION
    } else {
        0
    };
    vcpu_command(
        vcpu,
        TdxCommandId::InitMemRegion,
        flags,
        (&mut region as *mut KvmTdxInitMemRegion) as usize as u64,
    )
}

/// Finalize the TDX VM after measured launch memory has been initialized.
pub(crate) fn finalize_vm(vm: &VmFd) -> Result<(), TdxIoctlError> {
    vm_command(vm, TdxCommandId::FinalizeVm, 0, 0)
}

fn issue_command(
    fd: std::os::fd::RawFd,
    command: TdxCommandId,
    flags: u32,
    data: u64,
) -> Result<(), TdxIoctlError> {
    let mut request = KvmTdxCommand {
        id: command as u32,
        flags,
        data,
        hw_error: 0,
    };

    // SAFETY: `fd` is a live KVM VM/vCPU descriptor, `request` matches the
    // kernel UAPI command structure, and any `data` pointer remains owned by
    // the caller for the duration of this synchronous ioctl.
    let result = unsafe { libc::ioctl(fd, KVM_MEMORY_ENCRYPT_OP, &mut request) };
    if result < 0 {
        Err(TdxIoctlError::Command {
            command,
            source: io::Error::last_os_error(),
            hw_error: request.hw_error,
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tdx_uapi_struct_sizes() {
        assert_eq!(std::mem::size_of::<KvmTdxCommand>(), 24);
        assert_eq!(std::mem::size_of::<KvmTdxInitMemRegion>(), 24);
        assert_eq!(std::mem::size_of::<KvmTdxInitVm>(), 264);
        assert_eq!(std::mem::size_of::<KvmTdxCapabilities>(), 2056);
    }

    #[test]
    fn init_vm_requests_sept_ve_disabled() {
        let buffer = TdxInitVmBuffer::new(&[], TDX_TD_ATTR_SEPT_VE_DISABLE);
        // SAFETY: TdxInitVmBuffer owns aligned storage for its fixed header.
        let init_vm = unsafe { &*buffer.words.as_ptr().cast::<KvmTdxInitVm>() };
        assert_eq!(init_vm.attributes, TDX_TD_ATTR_SEPT_VE_DISABLE);
    }

    #[test]
    fn requires_the_host_to_support_sept_ve_disable() {
        validate_supported_attributes(TDX_TD_ATTR_SEPT_VE_DISABLE).unwrap();
        assert!(matches!(
            validate_supported_attributes(0),
            Err(TdxIoctlError::UnsupportedRequiredAttribute(
                TDX_TD_ATTR_SEPT_VE_DISABLE
            ))
        ));
    }

    #[test]
    fn test_memory_encrypt_ioctl_number() {
        assert_eq!(iowr(KVMIO, KVM_MEMORY_ENCRYPT_OP_NR, 8), 0xc008_aeba);
        #[cfg(target_env = "musl")]
        assert_eq!(
            KVM_MEMORY_ENCRYPT_OP.to_ne_bytes(),
            i32::from_ne_bytes(0xc008_aeba_u32.to_ne_bytes()).to_ne_bytes()
        );
        #[cfg(not(target_env = "musl"))]
        assert_eq!(
            KVM_MEMORY_ENCRYPT_OP.to_ne_bytes(),
            0xc008_aeba_u64.to_ne_bytes()
        );
    }

    #[test]
    fn test_filter_cpuid_to_tdx_configurable_bits() {
        let host = [kvm_cpuid_entry2 {
            function: 1,
            index: 0,
            flags: 3,
            eax: 0b1111,
            ebx: 0b1100,
            ecx: 0b1010,
            edx: 0b0101,
            ..Default::default()
        }];
        let configurable = [kvm_cpuid_entry2 {
            function: 1,
            index: 0,
            eax: 0b0101,
            ebx: 0b1010,
            ecx: 0b0011,
            edx: 0b1111,
            ..Default::default()
        }];

        let filtered = filter_cpuid(&host, &configurable);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].flags, host[0].flags);
        assert_eq!(filtered[0].eax, 0b0101);
        assert_eq!(filtered[0].ebx, 0b1000);
        assert_eq!(filtered[0].ecx, 0b0010);
        assert_eq!(filtered[0].edx, 0b0101);
        assert!(filter_cpuid(&host, &[]).is_empty());
    }
}
