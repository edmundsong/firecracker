#!/usr/bin/env bash
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
ARTIFACTS=${1:-"$ROOT/build/tdx-test-artifacts"}
SHIM=${ARTIFACTS}/td-shim-32m.bin
KERNEL=${ARTIFACTS}/vmlinuz-6.18.10-tdx-builtin-initramfs
LAYOUT=${ROOT}/cc-build/layouts/td-shim-32m.json

command -v python3 >/dev/null
command -v file >/dev/null

python3 - "$LAYOUT" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    layout = json.load(f)
assert int(layout["Payload"], 16) == 32 * 1024 * 1024
assert int(layout["ImageSize"], 16) == 48 * 1024 * 1024
print("TD-Shim layout: 32 MiB payload / 48 MiB image")
PY

for artifact in "$SHIM" "$KERNEL"; do
  test -s "$artifact" || { echo "Missing artifact: $artifact" >&2; exit 1; }
done

shim_size=$(stat -c %s "$SHIM")
kernel_size=$(stat -c %s "$KERNEL")
test "$shim_size" -eq 50331648 || { echo "Expected 48 MiB TD-Shim, got $shim_size bytes" >&2; exit 1; }
test "$kernel_size" -le 33554432 || { echo "Kernel exceeds 32 MiB TD-Shim payload" >&2; exit 1; }
file "$KERNEL" | grep -q 'Linux kernel x86 boot executable bzImage' || {
  echo "Kernel artifact is not recognized as an x86 bzImage" >&2; exit 1;
}
echo "Local artifact structure looks compatible. This does not validate Nix or mkosi builds."
