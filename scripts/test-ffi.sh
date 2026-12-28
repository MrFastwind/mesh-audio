#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
cargo build -p mesh-audio-core
cc -std=c11 -Wall -Wextra -I include tests/ffi_smoke.c \
  -L target/debug -lmesh_audio_core -Wl,-rpath,"$root/target/debug" \
  -o /tmp/mesh_audio_ffi_smoke
/tmp/mesh_audio_ffi_smoke
