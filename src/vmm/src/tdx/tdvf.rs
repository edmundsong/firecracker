// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Parser for the version 1 TDVF metadata embedded in TD-Shim images.

use std::ops::Range;

const TDVF_SIGNATURE: u32 = u32::from_le_bytes(*b"TDVF");
const TDVF_METADATA_VERSION: u32 = 1;
const TDVF_SECTION_ALIGNMENT: u64 = 4096;
const TDSHIM_METADATA_POINTER_FROM_END: usize = 0x20;
const TDSHIM_METADATA_GUID: [u8; 16] = [
    0xf3, 0xf9, 0xea, 0xe9, 0x8e, 0x16, 0xd5, 0x44, 0xa8, 0xeb, 0x7f, 0x4d, 0x87, 0x38, 0xf6, 0xae,
];
const TDVF_METADATA_HEADER_SIZE: usize = 16;
const TDVF_SECTION_ENTRY_SIZE: usize = 32;

/// TDVF section kind defined by the Intel TDVF metadata ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TdvfSectionType {
    /// Boot firmware data copied from the firmware image.
    BootFirmware,
    /// Configuration firmware data copied from the firmware image.
    ConfigFirmware,
    /// TD handoff block allocated by the VMM and passed to TDVF in RCX.
    TdHob,
    /// Temporary memory allocated for TDVF.
    TemporaryMemory,
    /// Permanent unaccepted memory allocated for TD-Shim.
    PermanentMemory,
    /// Linux payload section populated by the VMM.
    Payload,
    /// Payload command-line section populated by the VMM.
    PayloadParam,
}

/// One memory section described by TDVF metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TdvfSection {
    /// Section's guest physical address.
    pub guest_address: u64,
    /// Section size in bytes, page aligned.
    pub size: u64,
    /// Section kind.
    pub section_type: TdvfSectionType,
    /// Whether the contents contribute to the initial TD measurement.
    pub measure: bool,
    data: Option<Range<usize>>,
}

/// Parsed TDVF image and its memory sections.
#[derive(Clone, Debug)]
pub(crate) struct TdvfImage {
    image: Vec<u8>,
    pub sections: Vec<TdvfSection>,
}

/// Errors returned while validating an operator-supplied TDVF image.
#[derive(Debug, thiserror::Error, displaydoc::Display, PartialEq, Eq)]
pub(crate) enum TdvfError {
    /// TD-Shim metadata pointer is missing or invalid.
    MetadataPointer,
    /// TD-Shim metadata does not contain required boot sections.
    MetadataOffsetMissing,
    /// TDVF metadata offset or size is invalid.
    MetadataBounds,
    /// TDVF metadata signature or version is unsupported.
    MetadataFormat,
    /// TDVF metadata entries do not fit the declared metadata length.
    MetadataLength,
    /// TDVF metadata contains no required boot firmware, TD HOB, payload, or payload-parameter section.
    RequiredSectionMissing,
    /// TDVF section {0} is malformed.
    InvalidSection(usize),
    /// TDVF memory sections overlap.
    OverlappingSections,
    /// TDVF section type {0} is not supported by the TD-Shim boot profile.
    UnsupportedSection(u32),
}

impl TdvfImage {
    /// Parse and validate a version 1 TD-Shim image.
    pub fn parse(image: Vec<u8>) -> Result<Self, TdvfError> {
        let metadata_offset = find_metadata_offset(&image)?;
        let header_end = metadata_offset
            .checked_add(TDVF_METADATA_HEADER_SIZE)
            .ok_or(TdvfError::MetadataBounds)?;
        let header = image
            .get(metadata_offset..header_end)
            .ok_or(TdvfError::MetadataBounds)?;
        let signature = read_u32(header, 0)?;
        let metadata_len =
            usize::try_from(read_u32(header, 4)?).map_err(|_| TdvfError::MetadataBounds)?;
        let version = read_u32(header, 8)?;
        let section_count =
            usize::try_from(read_u32(header, 12)?).map_err(|_| TdvfError::MetadataBounds)?;

        if signature != TDVF_SIGNATURE || version != TDVF_METADATA_VERSION {
            return Err(TdvfError::MetadataFormat);
        }
        let expected_len = TDVF_METADATA_HEADER_SIZE
            .checked_add(
                section_count
                    .checked_mul(TDVF_SECTION_ENTRY_SIZE)
                    .ok_or(TdvfError::MetadataBounds)?,
            )
            .ok_or(TdvfError::MetadataBounds)?;
        let metadata_end = metadata_offset
            .checked_add(metadata_len)
            .ok_or(TdvfError::MetadataBounds)?;
        if metadata_len != expected_len || metadata_end > image.len() {
            return Err(TdvfError::MetadataLength);
        }

        let mut sections = Vec::with_capacity(section_count);
        let mut has_firmware = false;
        let mut has_hob = false;
        let mut has_payload = false;
        let mut has_payload_param = false;
        let mut has_td_info = false;
        let mut has_td_params = false;
        let mut embedded_metadata = Vec::new();
        for index in 0..section_count {
            let entry_offset =
                metadata_offset + TDVF_METADATA_HEADER_SIZE + index * TDVF_SECTION_ENTRY_SIZE;
            let entry = &image[entry_offset..entry_offset + TDVF_SECTION_ENTRY_SIZE];
            let data_offset = read_u32(entry, 0)? as usize;
            let data_len = read_u32(entry, 4)? as usize;
            let guest_address = read_u64(entry, 8)?;
            let size = read_u64(entry, 16)?;
            let raw_type = read_u32(entry, 24)?;
            let attributes = read_u32(entry, 28)?;

            let is_embedded_metadata = matches!(raw_type, 7 | 8);
            if is_embedded_metadata {
                if guest_address != 0 || size != 0 || data_len == 0 {
                    return Err(TdvfError::InvalidSection(index));
                }
            } else if size < data_len as u64
                || guest_address % TDVF_SECTION_ALIGNMENT != 0
                || size == 0
                || size % TDVF_SECTION_ALIGNMENT != 0
                || guest_address.checked_add(size).is_none()
            {
                return Err(TdvfError::InvalidSection(index));
            }

            let (section_type, data) = match raw_type {
                0 | 1 if data_len > 0 => {
                    if (raw_type == 0 && attributes != 1) || (raw_type == 1 && attributes != 0) {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    let end = data_offset
                        .checked_add(data_len)
                        .ok_or(TdvfError::InvalidSection(index))?;
                    if end > image.len() {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    has_firmware = true;
                    let section_type = if raw_type == 0 {
                        TdvfSectionType::BootFirmware
                    } else {
                        TdvfSectionType::ConfigFirmware
                    };
                    (section_type, Some(data_offset..end))
                }
                2 if data_len == 0 => {
                    if has_hob || attributes != 0 || data_offset != 0 {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    has_hob = true;
                    (TdvfSectionType::TdHob, None)
                }
                3 if data_len == 0 && data_offset == 0 && attributes == 0 => {
                    (TdvfSectionType::TemporaryMemory, None)
                }
                4 if data_len == 0 && data_offset == 0 && attributes == 2 => {
                    (TdvfSectionType::PermanentMemory, None)
                }
                5 | 6 => {
                    if (raw_type == 5 && (attributes & !1 != 0 || has_payload))
                        || (raw_type == 6 && (attributes != 0 || has_payload_param))
                    {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    if data_len == 0 && data_offset != 0 {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    let data = if data_len > 0 {
                        let end = data_offset
                            .checked_add(data_len)
                            .ok_or(TdvfError::InvalidSection(index))?;
                        if end > image.len() {
                            return Err(TdvfError::InvalidSection(index));
                        }
                        Some(data_offset..end)
                    } else {
                        None
                    };
                    if raw_type == 5 {
                        has_payload = true;
                    } else {
                        has_payload_param = true;
                    }
                    (
                        if raw_type == 5 {
                            TdvfSectionType::Payload
                        } else {
                            TdvfSectionType::PayloadParam
                        },
                        data,
                    )
                }
                // TD_INFO and TD_PARAMS are embedded in the boot firmware
                // section; they do not describe guest-addressed memory.
                7 | 8 if guest_address == 0 && size == 0 && data_len > 0 => {
                    let is_td_info = raw_type == 7;
                    if attributes != 0
                        || (is_td_info && has_td_info)
                        || (!is_td_info && has_td_params)
                    {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    let end = data_offset
                        .checked_add(data_len)
                        .ok_or(TdvfError::InvalidSection(index))?;
                    if end > image.len() {
                        return Err(TdvfError::InvalidSection(index));
                    }
                    if is_td_info {
                        has_td_info = true;
                    } else {
                        has_td_params = true;
                    }
                    embedded_metadata.push((index, data_offset..end));
                    continue;
                }
                _ => return Err(TdvfError::InvalidSection(index)),
            };

            sections.push(TdvfSection {
                guest_address,
                size,
                section_type,
                measure: attributes & 1 != 0,
                data,
            });
        }

        if !has_firmware || !has_hob || !has_payload || !has_payload_param {
            return Err(TdvfError::RequiredSectionMissing);
        }

        for (index, range) in embedded_metadata {
            let contained_in_bfv = sections.iter().any(|section| {
                section.section_type == TdvfSectionType::BootFirmware
                    && section
                        .data
                        .as_ref()
                        .is_some_and(|bfv| bfv.start <= range.start && range.end <= bfv.end)
            });
            if !contained_in_bfv {
                return Err(TdvfError::InvalidSection(index));
            }
        }

        if sections
            .iter()
            .any(|section| section.section_type == TdvfSectionType::PermanentMemory)
        {
            return Err(TdvfError::UnsupportedSection(4));
        }

        let mut sorted_ranges: Vec<_> = sections
            .iter()
            .map(|section| (section.guest_address, section.guest_address + section.size))
            .collect();
        sorted_ranges.sort_unstable();
        if sorted_ranges.windows(2).any(|pair| pair[0].1 > pair[1].0) {
            return Err(TdvfError::OverlappingSections);
        }

        Ok(Self { image, sections })
    }

    /// Return the raw firmware bytes for a file-backed section.
    pub fn section_data(&self, section: &TdvfSection) -> Option<&[u8]> {
        section
            .data
            .as_ref()
            .map(|range| &self.image[range.clone()])
    }
}

fn find_metadata_offset(image: &[u8]) -> Result<usize, TdvfError> {
    let pointer_offset = image
        .len()
        .checked_sub(TDSHIM_METADATA_POINTER_FROM_END)
        .ok_or(TdvfError::MetadataPointer)?;
    let relative_offset =
        usize::try_from(read_u32(image, pointer_offset)?).map_err(|_| TdvfError::MetadataBounds)?;
    if relative_offset == 0 || relative_offset >= image.len() {
        return Err(TdvfError::MetadataOffsetMissing);
    }
    let guid_start = relative_offset
        .checked_sub(TDSHIM_METADATA_GUID.len())
        .ok_or(TdvfError::MetadataPointer)?;
    if image.get(guid_start..relative_offset) != Some(TDSHIM_METADATA_GUID.as_slice()) {
        return Err(TdvfError::MetadataPointer);
    }
    Ok(relative_offset)
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, TdvfError> {
    data.get(offset..offset + 4)
        .ok_or(TdvfError::MetadataBounds)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().expect("4 byte slice")))
}

fn read_u64(data: &[u8], offset: usize) -> Result<u64, TdvfError> {
    data.get(offset..offset + 8)
        .ok_or(TdvfError::MetadataBounds)
        .map(|bytes| u64::from_le_bytes(bytes.try_into().expect("8 byte slice")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_image() -> Vec<u8> {
        let mut image = vec![0u8; 4096];
        image[128..145].copy_from_slice(b"tdvf-test-payload");

        let metadata_offset = 1024usize;
        let metadata_len = TDVF_METADATA_HEADER_SIZE + 6 * TDVF_SECTION_ENTRY_SIZE;
        image[metadata_offset..metadata_offset + 4].copy_from_slice(&TDVF_SIGNATURE.to_le_bytes());
        image[metadata_offset + 4..metadata_offset + 8]
            .copy_from_slice(&u32::try_from(metadata_len).unwrap().to_le_bytes());
        image[metadata_offset + 8..metadata_offset + 12]
            .copy_from_slice(&TDVF_METADATA_VERSION.to_le_bytes());
        image[metadata_offset + 12..metadata_offset + 16].copy_from_slice(&6u32.to_le_bytes());

        let sections = [
            (0usize, 128u32, 17u32, 0xffe0_0000u64, 4096u64, 0u32, 1u32),
            (1, 0, 0, 0x1000_0000, 4096, 2, 0),
            (2, 0, 0, 0x0200_0000, 0x20_0000, 5, 0),
            (3, 0, 0, 0x0220_0000, 4096, 6, 0),
            (4, 130, 4, 0, 0, 7, 0),
            (5, 134, 4, 0, 0, 8, 0),
        ];
        for (index, data_offset, data_len, gpa, size, kind, attributes) in sections {
            let entry =
                metadata_offset + TDVF_METADATA_HEADER_SIZE + index * TDVF_SECTION_ENTRY_SIZE;
            image[entry..entry + 4].copy_from_slice(&data_offset.to_le_bytes());
            image[entry + 4..entry + 8].copy_from_slice(&data_len.to_le_bytes());
            image[entry + 8..entry + 16].copy_from_slice(&gpa.to_le_bytes());
            image[entry + 16..entry + 24].copy_from_slice(&size.to_le_bytes());
            image[entry + 24..entry + 28].copy_from_slice(&kind.to_le_bytes());
            image[entry + 28..entry + 32].copy_from_slice(&attributes.to_le_bytes());
        }

        let pointer_offset = image.len() - TDSHIM_METADATA_POINTER_FROM_END;
        image[pointer_offset..pointer_offset + 4]
            .copy_from_slice(&u32::try_from(metadata_offset).unwrap().to_le_bytes());
        let guid_start = metadata_offset - TDSHIM_METADATA_GUID.len();
        image[guid_start..metadata_offset].copy_from_slice(&TDSHIM_METADATA_GUID);
        image
    }

    #[test]
    fn parses_td_shim_sections_and_firmware_data() {
        let image = TdvfImage::parse(test_image()).unwrap();
        assert_eq!(image.sections.len(), 4);
        assert_eq!(
            image.sections[0].section_type,
            TdvfSectionType::BootFirmware
        );
        assert_eq!(image.sections[0].guest_address, 0xffe0_0000);
        assert!(image.sections[0].measure);
        assert_eq!(
            image.section_data(&image.sections[0]).unwrap(),
            b"tdvf-test-payload"
        );
        assert_eq!(image.sections[1].section_type, TdvfSectionType::TdHob);
        assert_eq!(image.sections[1].guest_address, 0x1000_0000);
        assert!(image.section_data(&image.sections[1]).is_none());
        assert_eq!(image.sections[2].section_type, TdvfSectionType::Payload);
        assert_eq!(
            image.sections[3].section_type,
            TdvfSectionType::PayloadParam
        );
    }

    #[test]
    fn rejects_bad_tdvf_metadata() {
        assert!(matches!(
            TdvfImage::parse(Vec::new()),
            Err(TdvfError::MetadataPointer)
        ));

        let mut image = test_image();
        let metadata_offset = 1024;
        image[metadata_offset + 8..metadata_offset + 12].copy_from_slice(&2u32.to_le_bytes());
        assert!(matches!(
            TdvfImage::parse(image),
            Err(TdvfError::MetadataFormat)
        ));
    }
}
