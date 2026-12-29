// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Minimal local-APIC-only ACPI data for the TDX/TD-Shim handoff.

use acpi_tables::madt::LocalAPIC;
use acpi_tables::{Madt, Sdt};
use vm_memory::Bytes;
use zerocopy::IntoBytes;

use super::{AcpiError, OEM_ID, OEM_REVISION};
use crate::vmm_config::machine_config::HugePageConfig;
use crate::vstate::memory::{GuestAddress, GuestMemoryMmap, GuestRegionMmapExt, anonymous};

/// Minimal local-APIC-only ACPI table passed to TD-Shim in a GUID HOB.
#[derive(Clone, Debug)]
pub(crate) struct TdxAcpiTables {
    /// MADT, with one local APIC entry per configured vCPU.
    pub madt: Vec<u8>,
}

/// Build the minimum ACPI description needed for a TDX guest with no external
/// interrupt devices: one LAPIC per vCPU and no PIC, PIT, IOAPIC, or PCI bus.
pub(crate) fn build_minimal_tdx_acpi(vcpu_count: u8) -> Result<TdxAcpiTables, AcpiError> {
    let mut scratch_regions =
        anonymous(&[(GuestAddress(0), 64 * 1024)], false, HugePageConfig::None)?;
    let scratch_region = scratch_regions.pop().expect("one scratch region allocated");
    let scratch = GuestMemoryMmap::from_regions(vec![GuestRegionMmapExt::dram_from_mmap_region(
        scratch_region,
        0,
    )])?;

    let mut local_apics = Vec::with_capacity(usize::from(vcpu_count) * 8);
    for vcpu_id in 0..vcpu_count {
        local_apics.extend_from_slice(LocalAPIC::new(vcpu_id).as_bytes());
    }
    let mut madt = Madt::new(
        OEM_ID,
        *b"FCVMTMAD",
        OEM_REVISION,
        super::x86_64::apic_addr(),
        local_apics,
    );
    madt.write_to_guest(&scratch, GuestAddress(0))?;
    let mut bytes = vec![0; madt.len()];
    scratch.read_slice(&mut bytes, GuestAddress(0))?;

    Ok(TdxAcpiTables { madt: bytes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn produces_a_local_apic_only_madt_for_the_td_hob() {
        let tables = build_minimal_tdx_acpi(1).unwrap();
        assert_eq!(tables.madt.len(), 52);
        assert_eq!(&tables.madt[..4], b"APIC");
        let length = u32::from_le_bytes(tables.madt[4..8].try_into().unwrap());
        assert_eq!(usize::try_from(length).unwrap(), tables.madt.len());
        assert_eq!(
            tables
                .madt
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
            0
        );
        assert!(!tables.madt.windows(4).any(|window| window == b"IOAP"));
    }
}
