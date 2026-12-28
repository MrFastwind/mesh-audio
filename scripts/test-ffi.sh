#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
cargo build -p edge-bt-core
cc -std=c11 -Wall -Wextra -I include tests/ffi_smoke.c \
  -L target/debug -ledge_bt_core -Wl,-rpath,"$root/target/debug" \
  -o /tmp/edge_bt_ffi_smoke
/tmp/edge_bt_ffi_smoke
