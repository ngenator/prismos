#!/usr/bin/env bash
set -euo pipefail

# Cross-compiler wrapper for armv7-unknown-linux-musleabihf using host clang + lld + Alpine musl sysroot.
# Compiles both Rust link steps and mlua's vendored Lua 5.4 C code without requiring an armv7 GCC toolchain.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
SYSROOT="${PRISMOS_SYSROOT:-$ROOT_DIR/sysroot}"

# Detect whether this invocation is linking or compile-only.
ARGS=()
IS_LINK=1
for arg in "$@"; do
  if [[ "$arg" == "-c" || "$arg" == "-E" || "$arg" == "-S" ]]; then
    IS_LINK=0
  fi
  # Replace GNU gcc-only flags that clang warns/errors on if passed by cc-rs
  ARGS+=("$arg")
done

COMMON_FLAGS=(
  "--target=armv7-unknown-linux-musleabihf"
  "-march=armv7-a"
  "-mfpu=vfpv3-d16"
  "-mfloat-abi=hard"
  "--sysroot=${SYSROOT}"
  "-I${SYSROOT}/usr/include"
)

if [[ "$IS_LINK" -eq 1 ]]; then
  exec clang "${COMMON_FLAGS[@]}" \
    -fuse-ld=lld \
    -static \
    -L"${SYSROOT}/usr/lib" \
    -L"${SYSROOT}/lib" \
    "${ARGS[@]}"
else
  exec clang "${COMMON_FLAGS[@]}" "${ARGS[@]}"
fi
