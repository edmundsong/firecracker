#!/usr/bin/env python3
"""Create a deterministic integrity manifest for the Firecracker TDX inputs.

This records artifact hashes and structural checks. It is not a TDX quote or
an MRTD/RTMR measurement.
"""

import argparse
import gzip
import hashlib
import json
from pathlib import Path
import struct
import sys

DEFAULT_CMDLINE = (
    "console=ttyS0 panic=1 pci=off swiotlb=0,noforce "
    "initcall_blacklist=i8042_init"
)
EXPECTED_CPIO_ENTRIES = {
    "init": (0o100755, None),
    "bin/busybox": (0o100755, None),
    "dev/console": (0o020600, (5, 1)),
    "dev/kmsg": (0o020600, (1, 11)),
    "dev/ttyS0": (0o020600, (4, 64)),
}


class ManifestError(Exception):
    """Invalid TDX artifact input."""


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def artifact(path: Path) -> dict:
    if path.is_symlink() or not path.is_file():
        raise ManifestError(f"not a regular artifact file: {path}")
    return {"sha256": sha256(path), "size_bytes": path.stat().st_size}


def parse_newc(path: Path) -> dict[str, tuple[int, tuple[int, int]]]:
    try:
        archive = gzip.decompress(path.read_bytes())
    except (OSError, EOFError) as error:
        raise ManifestError("initramfs is not a valid gzip stream") from error

    entries = {}
    offset = 0
    while offset < len(archive):
        if archive[offset:offset + 6] != b"070701":
            raise ManifestError(f"invalid newc header at offset {offset}")
        header = archive[offset + 6:offset + 110]
        if len(header) != 104:
            raise ManifestError("truncated newc header")
        fields = [int(header[i:i + 8], 16) for i in range(0, 104, 8)]
        mode, filesize = fields[1], fields[6]
        rdev_major, rdev_minor, namesize = fields[9], fields[10], fields[11]
        name_start = offset + 110
        name_end = name_start + namesize
        if namesize < 1 or name_end > len(archive):
            raise ManifestError("invalid newc pathname length")
        raw_name = archive[name_start:name_end]
        if not raw_name.endswith(b"\0"):
            raise ManifestError("newc pathname is not NUL terminated")
        name = raw_name[:-1].decode("utf-8", errors="strict")
        data_start = (name_end + 3) & ~3
        data_end = data_start + filesize
        if data_end > len(archive):
            raise ManifestError(f"truncated newc entry: {name}")
        offset = (data_end + 3) & ~3
        if name == "TRAILER!!!":
            break
        entries[name] = (mode, (rdev_major, rdev_minor))
    else:
        raise ManifestError("newc archive has no trailer")
    return entries


def validate_initramfs(path: Path) -> dict:
    entries = parse_newc(path)
    for name, (mode, device) in EXPECTED_CPIO_ENTRIES.items():
        if name not in entries:
            raise ManifestError(f"initramfs is missing required entry: {name}")
        actual_mode, actual_device = entries[name]
        if actual_mode != mode:
            raise ManifestError(
                f"initramfs entry {name} has mode {actual_mode:#o}; expected {mode:#o}")
        if device is not None and actual_device != device:
            raise ManifestError(
                f"initramfs device {name} is {actual_device}; expected {device}")
    return {"entry_count": len(entries), "required_entries": sorted(EXPECTED_CPIO_ENTRIES)}


def validate_bzimage(path: Path) -> dict:
    image = path.read_bytes()
    if len(image) < 0x238 or image[0x202:0x206] != b"HdrS":
        raise ManifestError("kernel is not a Linux x86 boot-protocol image")
    if image[0x1fe:0x200] != b"\x55\xaa":
        raise ManifestError("kernel has an invalid Linux boot flag")
    protocol = struct.unpack_from("<H", image, 0x206)[0]
    load_flags = image[0x211]
    xload_flags = struct.unpack_from("<H", image, 0x236)[0]
    if protocol < 0x020C or not (load_flags & 1) or not (xload_flags & 1):
        raise ManifestError("kernel lacks supported 64-bit Linux boot protocol")
    return {"format": "x86_64-linux-bzImage", "boot_protocol_version": protocol}


def validate_layout(firmware: Path, kernel: Path, layout_path: Path) -> dict:
    try:
        layout = json.loads(layout_path.read_text(encoding="utf-8"))
        payload_bytes = int(layout["Payload"], 16)
        image_bytes = int(layout["ImageSize"], 16)
    except (OSError, UnicodeError, json.JSONDecodeError, KeyError, TypeError, ValueError) as error:
        raise ManifestError("TD-Shim layout is invalid") from error
    if firmware.stat().st_size != image_bytes:
        raise ManifestError(
            f"TD-Shim size {firmware.stat().st_size} does not match layout ImageSize {image_bytes}")
    if kernel.stat().st_size > payload_bytes:
        raise ManifestError(
            f"kernel size {kernel.stat().st_size} exceeds TD-Shim Payload {payload_bytes}")
    return {
        "image_size_bytes": image_bytes,
        "payload_size_bytes": payload_bytes,
        "kernel_size_bytes": kernel.stat().st_size,
    }


def build_manifest(firmware: Path, kernel: Path, initramfs: Path,
                   layout: Path, command_line: str) -> dict:
    if "\0" in command_line or not command_line.strip():
        raise ManifestError("kernel command line is empty or contains NUL")
    initramfs_validation = validate_initramfs(initramfs)
    kernel_validation = validate_bzimage(kernel)
    layout_validation = validate_layout(firmware, kernel, layout)
    return {
        "schema": "org.firecracker.cc-build.tdx-artifact-manifest",
        "schema_version": 1,
        "scope": {
            "kind": "artifact-integrity-only",
            "tdx_measurements_included": False,
            "note": (
                "SHA-256 artifact digests are not MRTD/RTMR values. "
                "This manifest is not a quote, attestation, or launch-measurement prediction."
            ),
        },
        "boot": {
            "kernel_command_line": command_line,
            "initramfs_embedded_in_kernel": True,
        },
        "artifacts": {
            "td_shim": artifact(firmware),
            "linux_bzimage": artifact(kernel),
            "initramfs_cpio_gzip": artifact(initramfs),
            "td_shim_layout": artifact(layout),
        },
        "validation": {
            "td_shim_size_matches_layout": True,
            "kernel_fits_payload": True,
            "kernel": kernel_validation,
            "initramfs": initramfs_validation,
            "layout": layout_validation,
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--td-shim", type=Path, required=True)
    parser.add_argument("--kernel", type=Path, required=True)
    parser.add_argument("--initramfs", type=Path, required=True)
    parser.add_argument("--layout", type=Path, required=True)
    parser.add_argument("--cmdline", default=DEFAULT_CMDLINE)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args(argv)

    try:
        result = build_manifest(
            args.td_shim, args.kernel, args.initramfs, args.layout, args.cmdline)
        encoded = json.dumps(result, sort_keys=True, separators=(",", ":")) + "\n"
        if args.output:
            args.output.write_text(encoded, encoding="utf-8")
        else:
            sys.stdout.write(encoded)
    except (ManifestError, OSError, UnicodeError, ValueError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
