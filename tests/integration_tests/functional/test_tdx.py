# Copyright 2026 Amazon.com, Inc. or its affiliates. All Rights Reserved.
# SPDX-License-Identifier: Apache-2.0
"""Hardware-gated minimal Intel TDX boot test."""

import fcntl
import os
import platform
import time
from pathlib import Path

import pytest

from framework.vm_backend import VM_BACKEND_KVM, pin_vm_backend

KVM_CHECK_EXTENSION = 0xAE03
KVM_CAP_VM_TYPES = 235
KVM_X86_TDX_VM = 5
SUCCESS_MARKER = "TDX_BOOT_OK"

pytestmark = [
    pytest.mark.skipif(platform.machine() != "x86_64", reason="TDX is x86_64-only"),
    pin_vm_backend(VM_BACKEND_KVM),
]


def _tdx_kvm_available():
    """Return whether /dev/kvm advertises the Intel TDX VM type."""
    try:
        with open("/dev/kvm", "rb", buffering=0) as kvm_fd:
            supported_types = fcntl.ioctl(kvm_fd, KVM_CHECK_EXTENSION, KVM_CAP_VM_TYPES)
    except OSError:
        return False
    return bool(supported_types & (1 << KVM_X86_TDX_VM))


def test_minimal_tdx_guest_boots_to_userspace(microvm_factory):
    """Boot supplied TD-Shim and a kernel with built-in initramfs on TDX."""
    firmware = os.environ.get("FC_TEST_TDX_SHIM") or os.environ.get(
        "FIRECRACKER_TDX_SHIM"
    )
    kernel = os.environ.get("FC_TEST_TDX_KERNEL") or os.environ.get(
        "FIRECRACKER_TDX_KERNEL"
    )
    if not all([firmware, kernel]):
        pytest.skip(
            "set FC_TEST_TDX_SHIM and FC_TEST_TDX_KERNEL (or the corresponding "
            "FIRECRACKER_TDX_* variables) to run the TD-Shim hardware test"
        )
    if not _tdx_kvm_available():
        pytest.skip("host KVM does not advertise KVM_X86_TDX_VM")

    firmware = Path(firmware)
    kernel = Path(kernel)
    for artifact in (firmware, kernel):
        assert artifact.is_file(), f"missing TDX test artifact: {artifact}"

    # Do not use the standard `uvm` fixture: it requires an unrelated guest
    # kernel and rootfs even though TDX provides both boot inputs directly.
    uvm = microvm_factory.build(backend=VM_BACKEND_KVM)
    uvm.spawn(serial_out_path="tdx-serial.log")
    uvm.api.machine_config.put(
        vcpu_count=1,
        mem_size_mib=512,
        guest_protection="tdx",
    )
    uvm.api.boot.put(
        kernel_image_path=uvm.create_jailed_resource(kernel),
        firmware_file_path=uvm.create_jailed_resource(firmware),
        boot_args="console=ttyS0 panic=1 pci=off swiotlb=0,noforce initcall_blacklist=i8042_init",
    )
    uvm.start()

    deadline = time.monotonic() + int(os.environ.get("FC_TEST_TDX_BOOT_TIMEOUT", "60"))
    serial_path = uvm.serial_out_path
    while time.monotonic() < deadline:
        if serial_path and serial_path.exists():
            serial_data = serial_path.read_text(encoding="utf-8", errors="replace")
            if SUCCESS_MARKER in serial_data:
                # TD-Shim emits a version-0 MP wakeup entry. Linux may zero its
                # mailbox address to disable CPU offlining, then ACPICA warns
                # when it later checks the mutated MADT. The original MADT
                # checksum and exact HOB bytes are verified by VMM unit tests.
                return
        time.sleep(0.1)
    serial_data = (
        serial_path.read_text(encoding="utf-8", errors="replace")
        if serial_path and serial_path.exists()
        else ""
    )
    pytest.fail(
        f"TDX guest did not emit {SUCCESS_MARKER!r} on serial; output: {serial_data}\n"
        f"Firecracker log: {uvm.log_data}"
    )
