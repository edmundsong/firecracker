// Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

//! Validation for the Linux boot-protocol payload consumed by TD-Shim.

const SETUP_HEADER_OFFSET: usize = 0x1f1;
const HEADER_MAGIC_OFFSET: usize = 0x202;
const HEADER_VERSION_OFFSET: usize = 0x206;
const LOAD_FLAGS_OFFSET: usize = 0x211;
const XLOAD_FLAGS_OFFSET: usize = 0x236;
const MINIMUM_64BIT_PROTOCOL_VERSION: u16 = 0x020c;
const LOAD_HIGH: u8 = 1;
const XLF_KERNEL_64: u16 = 1;
const REQUIRED_TDX_CMDLINE_ARGS: [(&str, &str); 2] =
    [("pci", "pci=off"), ("swiotlb", "swiotlb=0,noforce")];

/// Invalid or unsupported Linux `bzImage` payload.
#[derive(Debug, thiserror::Error, displaydoc::Display, PartialEq, Eq)]
pub(crate) enum TdxBootError {
    /// TDX TD-Shim boot requires a valid x86_64 Linux `bzImage` with 64-bit boot protocol support.
    InvalidBzImage,
    /// TDX kernel command line contains an embedded NUL byte.
    InvalidCommandLine,
}

/// Validate the subset of the Linux boot protocol expected by TD-Shim.
pub(crate) fn validate_bzimage(image: &[u8]) -> Result<(), TdxBootError> {
    let Some(setup_header) = image.get(SETUP_HEADER_OFFSET..) else {
        return Err(TdxBootError::InvalidBzImage);
    };
    if image.get(HEADER_MAGIC_OFFSET..HEADER_MAGIC_OFFSET + 4) != Some(b"HdrS") {
        return Err(TdxBootError::InvalidBzImage);
    }

    let version = read_u16(image, HEADER_VERSION_OFFSET)?;
    let load_flags = *image
        .get(LOAD_FLAGS_OFFSET)
        .ok_or(TdxBootError::InvalidBzImage)?;
    let xload_flags = read_u16(image, XLOAD_FLAGS_OFFSET)?;
    let setup_sects = u32::from(setup_header[0]);
    let setup_bytes = (if setup_sects == 0 { 4 } else { setup_sects } + 1) * 512;

    if version < MINIMUM_64BIT_PROTOCOL_VERSION
        || load_flags & LOAD_HIGH == 0
        || xload_flags & XLF_KERNEL_64 == 0
        || usize::try_from(setup_bytes).unwrap_or(usize::MAX) >= image.len()
    {
        return Err(TdxBootError::InvalidBzImage);
    }
    Ok(())
}

/// Build the NUL-terminated command line, forcing the no-PCI/no-SWIOTLB profile
/// after operator-provided arguments so the guest cannot enable unsupported DMA paths.
pub(crate) fn prepare_cmdline(cmdline: &str) -> Result<Vec<u8>, TdxBootError> {
    if cmdline.as_bytes().contains(&0) {
        return Err(TdxBootError::InvalidCommandLine);
    }
    let mut result = cmdline.as_bytes().to_vec();
    let args = cmdline.split_ascii_whitespace().collect::<Vec<_>>();
    for (key, required) in REQUIRED_TDX_CMDLINE_ARGS {
        let last_for_key = args
            .iter()
            .rev()
            .copied()
            .find(|arg| arg.starts_with(&format!("{key}=")));
        if last_for_key != Some(required) {
            if !result.is_empty() {
                result.push(b' ');
            }
            result.extend_from_slice(required.as_bytes());
        }
    }
    result.push(0);
    Ok(result)
}

fn read_u16(image: &[u8], offset: usize) -> Result<u16, TdxBootError> {
    let bytes = image
        .get(offset..offset + 2)
        .ok_or(TdxBootError::InvalidBzImage)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid_bzimage() -> Vec<u8> {
        let mut image = vec![0u8; 5 * 512 + 4096];
        image[SETUP_HEADER_OFFSET] = 4;
        image[HEADER_MAGIC_OFFSET..HEADER_MAGIC_OFFSET + 4].copy_from_slice(b"HdrS");
        image[HEADER_VERSION_OFFSET..HEADER_VERSION_OFFSET + 2]
            .copy_from_slice(&MINIMUM_64BIT_PROTOCOL_VERSION.to_le_bytes());
        image[LOAD_FLAGS_OFFSET] = LOAD_HIGH;
        image[XLOAD_FLAGS_OFFSET..XLOAD_FLAGS_OFFSET + 2]
            .copy_from_slice(&XLF_KERNEL_64.to_le_bytes());
        image
    }

    #[test]
    fn accepts_a_64bit_linux_bzimage() {
        validate_bzimage(&valid_bzimage()).unwrap();
    }

    #[test]
    fn rejects_non_bzimage_and_32bit_images() {
        assert_eq!(validate_bzimage(&[]), Err(TdxBootError::InvalidBzImage));
        let mut image = valid_bzimage();
        image[XLOAD_FLAGS_OFFSET..XLOAD_FLAGS_OFFSET + 2].fill(0);
        assert_eq!(validate_bzimage(&image), Err(TdxBootError::InvalidBzImage));
    }

    #[test]
    fn command_line_forces_disabled_dma_paths_after_operator_arguments() {
        let cmdline = prepare_cmdline("console=ttyS0 pci=on swiotlb=force").unwrap();
        assert_eq!(
            cmdline,
            b"console=ttyS0 pci=on swiotlb=force pci=off swiotlb=0,noforce\0"
        );

        let cmdline = prepare_cmdline("pci=off pci=on swiotlb=0,noforce swiotlb=force").unwrap();
        assert_eq!(
            cmdline,
            b"pci=off pci=on swiotlb=0,noforce swiotlb=force pci=off swiotlb=0,noforce\0"
        );
        assert_eq!(
            prepare_cmdline("console=ttyS0\0pci=on"),
            Err(TdxBootError::InvalidCommandLine)
        );
    }
}
