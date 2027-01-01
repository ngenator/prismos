#!/usr/bin/env bash
set -euo pipefail

# PrismOS Firmware Image Builder
# Cross-compiles prismosd as a static armv7-unknown-linux-musleabihf binary,
# packs initramfs + rescue boot images (<= 8 MiB hard limit), and builds rootfs.img (ext4).

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT_DIR/out"
BUILD_DIR="$ROOT_DIR/build"
DL_DIR="$ROOT_DIR/dl"
EXTRACT_DIR="$ROOT_DIR/firmware/extracted"
SYSROOT="$ROOT_DIR/sysroot"
GLASS_MAX_BOOT=8388608

mkdir -p "$OUT_DIR" "$BUILD_DIR/initramfs" "$BUILD_DIR/rootfs"

if [[ ! -f "$SYSROOT/usr/include/stdlib.h" ]]; then
  echo "[build] ERROR: sysroot missing. Run scripts/fetch.sh first." >&2
  exit 1
fi

# 1. Cross-compile prismosd (static armv7-musl ELF)
echo "[build] Cross-compiling prismosd for armv7-unknown-linux-musleabihf..."
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER="$ROOT_DIR/scripts/armv7-musl-cc.sh"
export CC_armv7_unknown_linux_musleabihf="$ROOT_DIR/scripts/armv7-musl-cc.sh"
export AR_armv7_unknown_linux_musleabihf="$(command -v llvm-ar || command -v llvm-ar-18 || echo ar)"
export PRISMOS_SYSROOT="$SYSROOT"
RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static" \
  cargo build --manifest-path "$ROOT_DIR/Cargo.toml" \
  --release --target armv7-unknown-linux-musleabihf -p prismosd

PRISM_BIN="$ROOT_DIR/target/armv7-unknown-linux-musleabihf/release/prismosd"
file "$PRISM_BIN" | tee "$OUT_DIR/binary-info.txt"
if ! file "$PRISM_BIN" | grep -q "ARM"; then
  echo "[build] ERROR: compiled binary is not ARM ELF!" >&2
  exit 1
fi

# 2. Build Alpine armv7 initramfs & rootfs
ALPINE_TAR="$(ls "$DL_DIR"/alpine-minirootfs-*-armv7.tar.gz | head -n 1)"
rm -rf "$BUILD_DIR/initramfs" "$BUILD_DIR/rootfs"
mkdir -p "$BUILD_DIR/initramfs" "$BUILD_DIR/rootfs"

tar -xzf "$ALPINE_TAR" -C "$BUILD_DIR/initramfs"
cp -f "$ROOT_DIR/firmware/initramfs/init" "$BUILD_DIR/initramfs/init"
chmod +x "$BUILD_DIR/initramfs/init"
# Trim docs/apk/TLS libs from early initramfs (kept in rootfs) so boot.img stays well under 8 MiB!
rm -rf "$BUILD_DIR/initramfs/usr/share/doc" "$BUILD_DIR/initramfs/usr/share/man" \
       "$BUILD_DIR/initramfs/var/cache/apk" "$BUILD_DIR/initramfs/lib/apk" \
       "$BUILD_DIR/initramfs/usr/lib/libcrypto"* "$BUILD_DIR/initramfs/usr/lib/libssl"* \
       "$BUILD_DIR/initramfs/sbin/apk" "$BUILD_DIR/initramfs/etc/ssl"

echo "[build] Packing initramfs.cpio.gz..."
(cd "$BUILD_DIR/initramfs" && find . -print0 | cpio --null -ov --format=newc 2>/dev/null | gzip -9 > "$OUT_DIR/initramfs.cpio.gz")

touch "$BUILD_DIR/initramfs/.prismos-rescue"
(cd "$BUILD_DIR/initramfs" && find . -print0 | cpio --null -ov --format=newc 2>/dev/null | gzip -9 > "$OUT_DIR/initramfs-rescue.cpio.gz")
rm -f "$BUILD_DIR/initramfs/.prismos-rescue"

# Populate rootfs from Alpine minirootfs + overlay + prismosd + bundled Lua apps + BCM4330 fw
tar -xzf "$ALPINE_TAR" -C "$BUILD_DIR/rootfs"
cp -a "$ROOT_DIR/firmware/rootfs-overlay/." "$BUILD_DIR/rootfs/"
chmod +x "$BUILD_DIR/rootfs/etc/init.d/rcS" "$BUILD_DIR/rootfs/usr/bin/prism-wifi"
mkdir -p "$BUILD_DIR/rootfs/usr/bin" "$BUILD_DIR/rootfs/usr/share/prismos/apps" \
         "$BUILD_DIR/rootfs/data/apps" "$BUILD_DIR/rootfs/lib/firmware/brcm"
cp -f "$PRISM_BIN" "$BUILD_DIR/rootfs/usr/bin/prismosd"
chmod +x "$BUILD_DIR/rootfs/usr/bin/prismosd"
cp -a "$ROOT_DIR/apps/." "$BUILD_DIR/rootfs/usr/share/prismos/apps/"
cp -a "$ROOT_DIR/apps/." "$BUILD_DIR/rootfs/data/apps/"
if [[ -d "$EXTRACT_DIR/brcm-fw" ]]; then
  cp -a "$EXTRACT_DIR/brcm-fw/." "$BUILD_DIR/rootfs/lib/firmware/brcm/" 2>/dev/null || true
fi
# Extract optional rootfs APKs (dropbear, wpa_supplicant, ca-certificates) if downloaded
if [[ -d "$BUILD_DIR/rootfs-pkgs" ]]; then
  for apk in "$BUILD_DIR/rootfs-pkgs"/*.apk; do
    [[ -f "$apk" ]] || continue
    tar -xzf "$apk" --exclude='.PKGINFO' --exclude='.SIGN*' --exclude='.trigger' -C "$BUILD_DIR/rootfs" 2>/dev/null || true
  done
fi
touch "$BUILD_DIR/rootfs/.needs-resize"

echo "[build] Building out/rootfs.img (ext4, 64 MiB sparse-safe auto-expanding)..."
rm -f "$OUT_DIR/rootfs.img"
mkfs.ext4 -q -F -L prismos-root -d "$BUILD_DIR/rootfs" "$OUT_DIR/rootfs.img" 64M

# 3. Pack Android boot.img v0 images if XE24 kernel was extracted
if [[ -f "$EXTRACT_DIR/xe24-boot/zImage" && -f "$EXTRACT_DIR/xe24-boot/header.json" ]]; then
  echo "[build] Packing boot-prismos.img and boot-rescue.img (8 MiB hard bound)..."
  cargo run --quiet --manifest-path "$ROOT_DIR/Cargo.toml" -p prism-bootimg -- \
    pack \
    --header "$EXTRACT_DIR/xe24-boot/header.json" \
    --kernel "$EXTRACT_DIR/xe24-boot/zImage" \
    --ramdisk "$OUT_DIR/initramfs.cpio.gz" \
    --max-bytes "$GLASS_MAX_BOOT" \
    --out "$OUT_DIR/boot-prismos.img"

  cargo run --quiet --manifest-path "$ROOT_DIR/Cargo.toml" -p prism-bootimg -- \
    pack \
    --header "$EXTRACT_DIR/xe24-boot/header.json" \
    --kernel "$EXTRACT_DIR/xe24-boot/zImage" \
    --ramdisk "$OUT_DIR/initramfs-rescue.cpio.gz" \
    --max-bytes "$GLASS_MAX_BOOT" \
    --out "$OUT_DIR/boot-rescue.img"
else
  echo "[build] Note: XE24 zImage not present; run scripts/fetch.sh without --skip-xe24 to pack boot-*.img."
fi

# 4. Emit checksums
(cd "$OUT_DIR" && sha256sum *.img *.cpio.gz 2>/dev/null > SHA256SUMS || true)
echo "[build] Output artifacts:"
ls -lh "$OUT_DIR"
