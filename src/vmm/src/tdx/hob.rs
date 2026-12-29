// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Minimal UEFI PI TD HOB builder for the operator-supplied TD-Shim image.

use std::ops::Range;

use vm_memory::{Address, GuestAddress};

const HOB_TYPE_HANDOFF: u16 = 0x0001;
const HOB_TYPE_RESOURCE_DESCRIPTOR: u16 = 0x0003;
const HOB_TYPE_GUID_EXTENSION: u16 = 0x0004;
const HOB_TYPE_END_OF_LIST: u16 = 0xffff;
const HOB_HANDOFF_VERSION: u32 = 0x0009;
const RESOURCE_MEMORY_UNACCEPTED: u32 = 7;
const RESOURCE_TDVF_ATTRIBUTES: u32 = 0x7; // PRESENT | INITIALIZED | TESTED
const HOB_HEADER_SIZE: usize = 8;
const HOB_HANDOFF_SIZE: usize = 56;
const HOB_RESOURCE_SIZE: usize = 48;
const HOB_GUID_HEADER_SIZE: usize = 24;
const TD_PAYLOAD_INFO_GUID: [u8; 16] = [
    0x12, 0xa4, 0x6f, 0xb9, 0x1f, 0x46, 0xe3, 0x4b, 0x8c, 0x0d, 0xad, 0x80, 0x5a, 0x49, 0x7a, 0xc0,
];
const ACPI_TABLE_HOB_GUID: [u8; 16] = [
    0x70, 0x58, 0x0c, 0x6a, 0xed, 0xd4, 0xf4, 0x44, 0xa1, 0x35, 0xdd, 0x23, 0x8b, 0x6f, 0x0c, 0x8d,
];

/// Errors while constructing the TD handoff block.
#[derive(Debug, thiserror::Error, displaydoc::Display, PartialEq, Eq)]
pub(crate) enum TdxHobError {
    /// Invalid TD-Shim-reserved range {0:#x?}.
    InvalidReservedRange(Range<u64>),
    /// The TD HOB requires {required} bytes, but its section has {available} bytes.
    HobSectionTooSmall {
        /// Required HOB bytes.
        required: usize,
        /// Available TDVF HOB section bytes.
        available: usize,
    },
}

/// Construct the TD HOB and append the TD-Shim payload-info and ACPI table GUID HOBs.
///
/// Guest RAM is reported as unaccepted, excluding TD-Shim sections that overlap
/// RAM. Those sections have their own firmware-defined roles and must not be
/// offered to the guest OS as ordinary RAM.
pub(crate) fn build_td_hob_with_extensions(
    hob_gpa: GuestAddress,
    hob_size: usize,
    guest_ram: &[(GuestAddress, usize)],
    tdvf_reserved: &[Range<u64>],
    payload_entrypoint: Option<u64>,
    acpi_tables: &[Vec<u8>],
) -> Result<Vec<u8>, TdxHobError> {
    if tdvf_reserved.iter().any(|range| range.start >= range.end) {
        return Err(TdxHobError::InvalidReservedRange(
            tdvf_reserved
                .iter()
                .find(|range| range.start >= range.end)
                .unwrap()
                .clone(),
        ));
    }

    let mut resources = Vec::new();
    for (start, len) in guest_ram {
        let ram_start = start.raw_value();
        let ram_end = ram_start
            .checked_add(u64::try_from(*len).expect("guest region length fits u64"))
            .expect("guest RAM end was validated during allocation");
        let mut reserved = tdvf_reserved
            .iter()
            .filter_map(|range| {
                let begin = range.start.max(ram_start);
                let end = range.end.min(ram_end);
                (begin < end).then_some(begin..end)
            })
            .collect::<Vec<_>>();
        reserved.sort_by_key(|range| range.start);

        let mut cursor = ram_start;
        for range in reserved {
            if range.start < cursor {
                return Err(TdxHobError::InvalidReservedRange(range));
            }
            if cursor < range.start {
                resources.push((cursor, range.start - cursor, RESOURCE_MEMORY_UNACCEPTED));
            }
            cursor = range.end;
        }
        if cursor < ram_end {
            resources.push((cursor, ram_end - cursor, RESOURCE_MEMORY_UNACCEPTED));
        }
    }

    let payload_hob_size =
        payload_entrypoint.map_or(0, |_| aligned_hob_size(HOB_GUID_HEADER_SIZE + 16));
    let acpi_hob_size = acpi_tables
        .iter()
        .map(|table| aligned_hob_size(HOB_GUID_HEADER_SIZE + table.len()))
        .sum::<usize>();
    let required = HOB_HANDOFF_SIZE
        + resources.len() * HOB_RESOURCE_SIZE
        + payload_hob_size
        + acpi_hob_size
        + HOB_HEADER_SIZE;
    if required > hob_size {
        return Err(TdxHobError::HobSectionTooSmall {
            required,
            available: hob_size,
        });
    }

    let mut bytes = Vec::with_capacity(required);
    append_hob_header(&mut bytes, HOB_TYPE_HANDOFF, HOB_HANDOFF_SIZE);
    bytes.extend_from_slice(&HOB_HANDOFF_VERSION.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes()); // BootMode
    bytes.extend_from_slice(&[0u8; 40]); // Memory bounds and EndOfHobList filled below.

    for (address, length, resource_type) in resources {
        append_hob_header(&mut bytes, HOB_TYPE_RESOURCE_DESCRIPTOR, HOB_RESOURCE_SIZE);
        bytes.extend_from_slice(&[0u8; 16]); // EFI_HOB_OWNER_ZERO
        bytes.extend_from_slice(&resource_type.to_le_bytes());
        bytes.extend_from_slice(&RESOURCE_TDVF_ATTRIBUTES.to_le_bytes());
        bytes.extend_from_slice(&address.to_le_bytes());
        bytes.extend_from_slice(&length.to_le_bytes());
    }

    if let Some(entrypoint) = payload_entrypoint {
        let mut payload_info = Vec::with_capacity(16);
        payload_info.extend_from_slice(&1u32.to_le_bytes()); // PayloadImageTypeBzImage
        payload_info.extend_from_slice(&0u32.to_le_bytes()); // Reserved
        payload_info.extend_from_slice(&entrypoint.to_le_bytes());
        append_guid_hob(&mut bytes, &TD_PAYLOAD_INFO_GUID, &payload_info);
    }
    for table in acpi_tables {
        append_guid_hob(&mut bytes, &ACPI_TABLE_HOB_GUID, table);
    }

    let end_hob_offset = bytes.len();
    append_hob_header(&mut bytes, HOB_TYPE_END_OF_LIST, HOB_HEADER_SIZE);
    let hob_end = hob_gpa.raw_value() + bytes.len() as u64;
    // EFI_HOB_HANDOFF_INFO_TABLE.EfiEndOfHobList is at byte offset 48.
    bytes[48..56].copy_from_slice(&hob_end.to_le_bytes());

    debug_assert_eq!(end_hob_offset + HOB_HEADER_SIZE, bytes.len());
    Ok(bytes)
}

fn append_guid_hob(bytes: &mut Vec<u8>, guid: &[u8; 16], data: &[u8]) {
    let length = HOB_GUID_HEADER_SIZE + data.len();
    append_hob_header(bytes, HOB_TYPE_GUID_EXTENSION, length);
    bytes.extend_from_slice(guid);
    bytes.extend_from_slice(data);
    bytes.resize(bytes.len() + (8 - length % 8) % 8, 0);
}

fn aligned_hob_size(size: usize) -> usize {
    size.next_multiple_of(8)
}

fn append_hob_header(bytes: &mut Vec<u8>, hob_type: u16, length: usize) {
    bytes.extend_from_slice(&hob_type.to_le_bytes());
    bytes.extend_from_slice(
        &u16::try_from(length)
            .expect("HOB size fits u16")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&0u32.to_le_bytes());
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn builds_hob_with_unaccepted_ram_descriptors() {
        let ram = [
            (GuestAddress(0x1000), 0x10_000),
            (GuestAddress(0x20_000), 0x8000),
        ];
        let reserved = [0x3000..0x5000, 0x8000..0x9000];
        let hob =
            build_td_hob_with_extensions(GuestAddress(0x8000), 4096, &ram, &reserved, None, &[])
                .unwrap();

        assert_eq!(
            u16::from_le_bytes(hob[0..2].try_into().unwrap()),
            HOB_TYPE_HANDOFF
        );
        assert_eq!(
            u16::from_le_bytes(hob[56..58].try_into().unwrap()),
            HOB_TYPE_RESOURCE_DESCRIPTOR
        );
        assert_eq!(
            u32::from_le_bytes(hob[80..84].try_into().unwrap()),
            RESOURCE_MEMORY_UNACCEPTED
        );
        assert_eq!(
            u64::from_le_bytes(
                hob[56 + HOB_RESOURCE_SIZE + 32..56 + HOB_RESOURCE_SIZE + 40]
                    .try_into()
                    .unwrap()
            ),
            0x5000
        );
        assert_eq!(
            u64::from_le_bytes(
                hob[56 + 2 * HOB_RESOURCE_SIZE + 32..56 + 2 * HOB_RESOURCE_SIZE + 40]
                    .try_into()
                    .unwrap()
            ),
            0x9000
        );
        assert_eq!(
            u64::from_le_bytes(hob[48..56].try_into().unwrap()),
            0x8000 + hob.len() as u64
        );
    }

    #[test]
    fn rejects_a_td_hob_section_that_is_too_small() {
        assert!(matches!(
            build_td_hob_with_extensions(
                GuestAddress(0),
                64,
                &[(GuestAddress(0x1000), 0x1000)],
                &[],
                None,
                &[],
            ),
            Err(TdxHobError::HobSectionTooSmall { .. })
        ));
    }

    #[test]
    fn adds_td_shim_payload_and_acpi_guid_hobs() {
        let mut acpi_table = vec![0u8; 36];
        acpi_table[..4].copy_from_slice(b"APIC");
        acpi_table[4..8].copy_from_slice(&36u32.to_le_bytes());
        acpi_table[8] = 1; // ACPI revision.
        acpi_table[9] = 0u8.wrapping_sub(
            acpi_table
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
        );
        assert_eq!(
            acpi_table
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
            0
        );

        let hob = build_td_hob_with_extensions(
            GuestAddress(0x8000),
            4096,
            &[(GuestAddress(0x1000), 0x1000)],
            &[],
            Some(0x20_0000),
            std::slice::from_ref(&acpi_table),
        )
        .unwrap();

        let payload_guid_offset = HOB_HANDOFF_SIZE + HOB_RESOURCE_SIZE;
        assert_eq!(
            u16::from_le_bytes(
                hob[payload_guid_offset..payload_guid_offset + 2]
                    .try_into()
                    .unwrap()
            ),
            HOB_TYPE_GUID_EXTENSION
        );
        assert_eq!(
            &hob[payload_guid_offset + 8..payload_guid_offset + 24],
            &TD_PAYLOAD_INFO_GUID
        );
        assert_eq!(
            u32::from_le_bytes(
                hob[payload_guid_offset + HOB_GUID_HEADER_SIZE
                    ..payload_guid_offset + HOB_GUID_HEADER_SIZE + 4]
                    .try_into()
                    .unwrap()
            ),
            1
        );
        assert_eq!(
            u64::from_le_bytes(
                hob[payload_guid_offset + HOB_GUID_HEADER_SIZE + 8
                    ..payload_guid_offset + HOB_GUID_HEADER_SIZE + 16]
                    .try_into()
                    .unwrap()
            ),
            0x20_0000
        );

        let acpi_guid_offset = payload_guid_offset + HOB_GUID_HEADER_SIZE + 16;
        assert_eq!(
            &hob[acpi_guid_offset + 8..acpi_guid_offset + 24],
            &ACPI_TABLE_HOB_GUID
        );
        let acpi_hob_length = u16::from_le_bytes(
            hob[acpi_guid_offset + 2..acpi_guid_offset + 4]
                .try_into()
                .unwrap(),
        );
        assert_eq!(
            usize::from(acpi_hob_length),
            HOB_GUID_HEADER_SIZE + acpi_table.len()
        );
        assert_eq!(
            &hob[acpi_guid_offset + HOB_GUID_HEADER_SIZE
                ..acpi_guid_offset + HOB_GUID_HEADER_SIZE + acpi_table.len()],
            &acpi_table
        );
        let embedded_table = &hob[acpi_guid_offset + HOB_GUID_HEADER_SIZE
            ..acpi_guid_offset + HOB_GUID_HEADER_SIZE + acpi_table.len()];
        assert_eq!(
            embedded_table
                .iter()
                .fold(0u8, |sum, byte| sum.wrapping_add(*byte)),
            0
        );
        let end_hob_offset =
            acpi_guid_offset + aligned_hob_size(HOB_GUID_HEADER_SIZE + acpi_table.len());
        assert_eq!(
            u16::from_le_bytes(hob[end_hob_offset..end_hob_offset + 2].try_into().unwrap()),
            HOB_TYPE_END_OF_LIST
        );
        assert_eq!(
            u64::from_le_bytes(hob[48..56].try_into().unwrap()),
            0x8000 + hob.len() as u64
        );
    }
}
