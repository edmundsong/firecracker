// Copyright 2018 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// SPDX-License-Identifier: Apache-2.0

use std::fs::File;
use std::io;

use linux_loader::cmdline;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Default guest kernel command line:
/// - `reboot=k` shut down the guest on reboot, instead of well... rebooting;
/// - `panic=1` on panic, reboot after 1 second;
/// - `nomodule` disable loadable kernel module support;
/// - `8250.nr_uarts=0` disable 8250 serial interface;
/// - `i8042.noaux` do not probe the i8042 controller for an attached mouse (save boot time);
/// - `i8042.nomux` do not probe i8042 for a multiplexing controller (save boot time);
/// - `i8042.dumbkbd` do not attempt to control kbd state via the i8042 (save boot time).
/// - `swiotlb=noforce` disable software bounce buffers (SWIOTLB)
///
/// The integration tests build their default command line from a copy of this
/// one (`BASE_BOOT_ARGS` in tests/framework/kvm.py); keep the two in sync.
pub const DEFAULT_KERNEL_CMDLINE: &str = "reboot=k panic=1 nomodule 8250.nr_uarts=0 i8042.noaux \
                                          i8042.nomux i8042.dumbkbd swiotlb=noforce";

/// Default kernel command line for enclave VMs.
///
/// `initcall_blacklist=i8042_init` skips the i8042 keyboard controller probe
/// which would otherwise stall for ~500ms on hardware without one.
pub const DEFAULT_ENCLAVE_KERNEL_CMDLINE: &str = "panic=1 initcall_blacklist=i8042_init";

/// Default command line for the minimal TDX guest, which emits boot output on serial.
pub const DEFAULT_TDX_KERNEL_CMDLINE: &str =
    "panic=1 console=ttyS0 pci=off swiotlb=0,noforce initcall_blacklist=i8042_init";

/// Strongly typed data structure used to configure the boot source of the
/// microvm.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct BootSourceConfig {
    /// Path of the kernel image.
    pub kernel_image_path: String,
    /// Path of the initrd, if there is one.
    pub initrd_path: Option<String>,
    /// The boot arguments to pass to the kernel. If this field is uninitialized,
    /// DEFAULT_KERNEL_CMDLINE is used.
    pub boot_args: Option<String>,
    /// Path of the TD-Shim firmware image, when guest protection is set to TDX.
    pub firmware_file_path: Option<String>,
}

#[derive(Serialize)]
struct SnapshotBootSourceConfigRef<'a> {
    kernel_image_path: &'a str,
    initrd_path: &'a Option<String>,
    boot_args: &'a Option<String>,
}

#[derive(Deserialize)]
struct SnapshotBootSourceConfig {
    kernel_image_path: String,
    initrd_path: Option<String>,
    boot_args: Option<String>,
}

impl Serialize for BootSourceConfig {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        if !serializer.is_human_readable() {
            if self.firmware_file_path.is_some() {
                return Err(<S::Error as serde::ser::Error>::custom(
                    "TDX boot sources cannot be serialized to binary snapshots",
                ));
            }
            return SnapshotBootSourceConfigRef {
                kernel_image_path: &self.kernel_image_path,
                initrd_path: &self.initrd_path,
                boot_args: &self.boot_args,
            }
            .serialize(serializer);
        }

        let include_firmware = self.firmware_file_path.is_some();
        let mut state =
            serializer.serialize_struct("BootSourceConfig", 3 + usize::from(include_firmware))?;
        state.serialize_field("kernel_image_path", &self.kernel_image_path)?;
        state.serialize_field("initrd_path", &self.initrd_path)?;
        state.serialize_field("boot_args", &self.boot_args)?;
        if include_firmware {
            state.serialize_field("firmware_file_path", &self.firmware_file_path)?;
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for BootSourceConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        if deserializer.is_human_readable() {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct HumanBootSourceConfig {
                kernel_image_path: String,
                initrd_path: Option<String>,
                boot_args: Option<String>,
                #[serde(default)]
                firmware_file_path: Option<String>,
            }

            let config = HumanBootSourceConfig::deserialize(deserializer)?;
            Ok(Self {
                kernel_image_path: config.kernel_image_path,
                initrd_path: config.initrd_path,
                boot_args: config.boot_args,
                firmware_file_path: config.firmware_file_path,
            })
        } else {
            let config = SnapshotBootSourceConfig::deserialize(deserializer)?;
            Ok(Self {
                kernel_image_path: config.kernel_image_path,
                initrd_path: config.initrd_path,
                boot_args: config.boot_args,
                firmware_file_path: None,
            })
        }
    }
}

/// Errors associated with actions on `BootSourceConfig`.
#[derive(Debug, thiserror::Error, displaydoc::Display)]
pub enum BootSourceConfigError {
    /// The kernel file cannot be opened: {0}
    InvalidKernelPath(io::Error),
    /// The firmware file cannot be opened: {0}
    InvalidFirmwarePath(io::Error),
    /// The initrd file cannot be opened due to invalid path or invalid permissions. {0}
    InvalidInitrdPath(io::Error),
    /// The kernel command line is invalid: {0}
    InvalidKernelCommandLine(String),
}

/// Holds the kernel specification (both configuration as well as runtime details).
#[derive(Debug, Default)]
pub struct BootSource {
    /// The boot source configuration.
    pub config: BootSourceConfig,
    /// The boot source builder (a boot source allocated and validated).
    /// It is an option cause a resumed microVM does not need it.
    pub builder: Option<BootConfig>,
}

/// Holds the kernel builder (created and validates based on BootSourceConfig).
#[derive(Debug)]
pub struct BootConfig {
    /// The commandline, if explicitly provided by the user. `None` means the
    /// consumer should apply its own default (e.g. [`DEFAULT_KERNEL_CMDLINE`]).
    pub cmdline: Option<cmdline::Cmdline>,
    /// The descriptor to the kernel file.
    pub kernel_file: File,
    /// The TD-Shim firmware file, if a TDX firmware path is configured.
    pub firmware_file: Option<File>,
    /// The descriptor to the initrd file, if there is one.
    pub initrd_file: Option<File>,
}

/// Build a [`Cmdline`](cmdline::Cmdline) from a string.
pub fn build_cmdline(s: &str) -> Result<cmdline::Cmdline, cmdline::Error> {
    cmdline::Cmdline::try_from(s, crate::arch::CMDLINE_MAX_SIZE)
}

/// Append the `root=` (and `ro`/`rw`) arguments derived from a root block
/// device to `cmdline`. Uses `root=PARTUUID=<uuid>` when a partuuid is
/// available, otherwise `root=/dev/vda`.
pub fn append_root_device_cmdline(
    cmdline: &mut cmdline::Cmdline,
    partuuid: Option<&str>,
    read_only: bool,
) -> Result<(), cmdline::Error> {
    match partuuid {
        Some(uuid) => cmdline.insert_str(format!("root=PARTUUID={uuid}"))?,
        None => cmdline.insert_str("root=/dev/vda")?,
    }
    cmdline.insert_str(if read_only { "ro" } else { "rw" })?;
    Ok(())
}

impl BootConfig {
    /// Creates the BootConfig based on a given configuration.
    pub fn new(cfg: &BootSourceConfig) -> Result<Self, BootSourceConfigError> {
        use self::BootSourceConfigError::{
            InvalidFirmwarePath, InvalidInitrdPath, InvalidKernelCommandLine, InvalidKernelPath,
        };

        // Validate boot source config.
        let kernel_file = File::open(&cfg.kernel_image_path).map_err(InvalidKernelPath)?;
        let firmware_file = cfg
            .firmware_file_path
            .as_ref()
            .map(File::open)
            .transpose()
            .map_err(InvalidFirmwarePath)?;
        let initrd_file: Option<File> = match &cfg.initrd_path {
            Some(path) => Some(File::open(path).map_err(InvalidInitrdPath)?),
            None => None,
        };

        let cmdline = match cfg.boot_args.as_ref() {
            None => None,
            Some(s) => {
                Some(build_cmdline(s).map_err(|err| InvalidKernelCommandLine(err.to_string()))?)
            }
        };

        Ok(BootConfig {
            cmdline,
            kernel_file,
            firmware_file,
            initrd_file,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use vmm_sys_util::tempfile::TempFile;

    use super::*;
    use crate::snapshot::Snapshot;

    #[test]
    fn test_boot_config() {
        let kernel_file = TempFile::new().unwrap();
        let kernel_path = kernel_file.as_path().to_str().unwrap().to_string();

        let boot_src_cfg = BootSourceConfig {
            boot_args: None,
            firmware_file_path: None,
            initrd_path: None,
            kernel_image_path: kernel_path,
        };

        let boot_cfg = BootConfig::new(&boot_src_cfg).unwrap();
        assert!(boot_cfg.initrd_file.is_none());
        assert!(boot_cfg.firmware_file.is_none());
        assert!(boot_cfg.cmdline.is_none());
    }

    #[test]
    fn test_boot_config_opens_firmware() {
        let kernel_file = TempFile::new().unwrap();
        let firmware_file = TempFile::new().unwrap();
        let config = BootSourceConfig {
            kernel_image_path: kernel_file.as_path().to_str().unwrap().to_string(),
            firmware_file_path: Some(firmware_file.as_path().to_str().unwrap().to_string()),
            ..Default::default()
        };

        let boot_config = BootConfig::new(&config).unwrap();
        assert!(boot_config.firmware_file.is_some());
    }

    #[test]
    fn test_serde() {
        let boot_src_cfg = BootSourceConfig {
            boot_args: Some(DEFAULT_KERNEL_CMDLINE.to_string()),
            firmware_file_path: Some("/tmp/tdvf".to_string()),
            initrd_path: Some("/tmp/initrd".to_string()),
            kernel_image_path: "./vmlinux.bin".to_string(),
        };

        // TDX snapshots are unsupported, so binary serialization must fail
        // instead of silently dropping the firmware path.
        bitcode::serialize(&boot_src_cfg).unwrap_err();

        let mut ordinary_boot_cfg = boot_src_cfg.clone();
        ordinary_boot_cfg.firmware_file_path = None;
        let serialized_data = bitcode::serialize(&ordinary_boot_cfg).unwrap();
        let restored_boot_cfg: BootSourceConfig = bitcode::deserialize(&serialized_data).unwrap();
        assert_eq!(restored_boot_cfg.firmware_file_path, None);
        assert_eq!(
            restored_boot_cfg.kernel_image_path,
            ordinary_boot_cfg.kernel_image_path
        );
        assert_eq!(restored_boot_cfg.initrd_path, ordinary_boot_cfg.initrd_path);
        assert_eq!(restored_boot_cfg.boot_args, ordinary_boot_cfg.boot_args);

        // Also test with Snapshot wrapper
        let snapshot_data = bitcode::serialize(&Snapshot::new(ordinary_boot_cfg.clone())).unwrap();
        let restored_snapshot: Snapshot<BootSourceConfig> =
            Snapshot::load_without_crc_check(&snapshot_data).unwrap();
        assert_eq!(restored_snapshot.data.firmware_file_path, None);
        assert_eq!(
            restored_snapshot.data.kernel_image_path,
            ordinary_boot_cfg.kernel_image_path
        );

        let default_json = serde_json::to_value(BootSourceConfig::default()).unwrap();
        assert!(default_json.get("firmware_file_path").is_none());
        let tdx_json = serde_json::to_value(&boot_src_cfg).unwrap();
        assert_eq!(tdx_json["firmware_file_path"], "/tmp/tdvf");
    }
}
