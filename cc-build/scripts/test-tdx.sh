#!/usr/bin/env bash
set -euo pipefail

# The flake app supplies immutable artifact paths. Copy into the repository so
# tools/devtool can mount the files at its standard /firecracker path.
if (($#)); then
  repo=$1
else
  repo=$PWD
  while [[ "$repo" != / && ! -x "$repo/tools/devtool" ]]; do
    repo=$(dirname "$repo")
  done
  [[ -x "$repo/tools/devtool" ]] || {
    echo "usage: test-tdx /path/to/firecracker-checkout" >&2
    exit 2
  }
fi
repo=$(cd "$repo" && pwd)
artifact_dir="$repo/build/tdx-test-artifacts"
mkdir -p "$artifact_dir"
install -m 0644 "$FC_NIX_TDX_SHIM" "$artifact_dir/td-shim-32m.bin"
install -m 0644 "$FC_NIX_TDX_KERNEL" "$artifact_dir/vmlinuz-6.18.10-tdx-builtin-initramfs"
install -m 0644 "$(dirname "$FC_NIX_TDX_KERNEL")/manifest.json" "$artifact_dir/manifest.json"

cd "$repo"
FC_TEST_SKIP_ARTIFACT_COPY=1 \
FC_TEST_TDX_BOOT_TIMEOUT="${FC_TEST_TDX_BOOT_TIMEOUT:-60}" \
FC_TEST_TDX_SHIM=/firecracker/build/tdx-test-artifacts/td-shim-32m.bin \
FC_TEST_TDX_KERNEL=/firecracker/build/tdx-test-artifacts/vmlinuz-6.18.10-tdx-builtin-initramfs \
tools/devtool -y test --no-artifacts-check --no-kvm-check -- \
  integration_tests/functional/test_tdx.py -q
