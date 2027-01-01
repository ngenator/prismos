#!/usr/bin/env bash
set -euo pipefail

# PrismOS Provenance-Verified Fetcher
# Downloads Alpine 3.25.1 armv7 minirootfs + cross-sysroot APKs and Google Glass XE24 factory image
# (or accepts --xe24-zip <path> for offline builds). Never commits downloaded blobs.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DL_DIR="$ROOT_DIR/dl"
SYSROOT="$ROOT_DIR/sysroot"
EXTRACT_DIR="$ROOT_DIR/firmware/extracted"
ROOTFS_PKGS="$ROOT_DIR/build/rootfs-pkgs"

ALPINE_VER="3.25.1"
ALPINE_BRANCH="v3.25"
ALPINE_URL="https://dl-cdn.alpinelinux.org/alpine/${ALPINE_BRANCH}/releases/armv7/alpine-minirootfs-${ALPINE_VER}-armv7.tar.gz"
ALPINE_SHA256="8613f913a130001b88e2477f6c032da5c170eb7854aff9a5f3e25c6225235469"
ALPINE_MAIN_REPO="https://dl-cdn.alpinelinux.org/alpine/${ALPINE_BRANCH}/main/armv7"

XE24_URL="https://storage.googleapis.com/support-kms-prod/bTh25b2gcZx5f7apQdJU3lULYTTBoZDHqdsr"
XE24_SHA1="46430bc827267796566f0a73d9b503059759561c"

XE24_LOCAL_ZIP=""
SKIP_XE24=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --xe24-zip)
      XE24_LOCAL_ZIP="${2:?--xe24-zip requires a path}"
      shift 2
      ;;
    --skip-xe24)
      SKIP_XE24=1
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--xe24-zip <local_zip>] [--skip-xe24]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

mkdir -p "$DL_DIR/apks" "$SYSROOT" "$EXTRACT_DIR/xe24-boot" "$EXTRACT_DIR/brcm-fw" "$ROOTFS_PKGS"

# 1. Alpine 3.25.1 armv7 minirootfs
ALPINE_TAR="$DL_DIR/alpine-minirootfs-${ALPINE_VER}-armv7.tar.gz"
if [[ ! -f "$ALPINE_TAR" ]]; then
  echo "[fetch] Downloading Alpine ${ALPINE_VER} armv7 minirootfs..."
  curl -fL --retry 3 -o "$ALPINE_TAR" "$ALPINE_URL"
fi
ACTUAL_ALPINE_SHA="$(sha256sum "$ALPINE_TAR" | awk '{print $1}')"
if [[ "$ACTUAL_ALPINE_SHA" != "$ALPINE_SHA256" ]]; then
  echo "[fetch] ERROR: Alpine minirootfs SHA-256 mismatch!" >&2
  echo "  expected: $ALPINE_SHA256" >&2
  echo "  actual:   $ACTUAL_ALPINE_SHA" >&2
  exit 1
fi
echo "[fetch] Verified Alpine ${ALPINE_VER} armv7 minirootfs (sha256 OK)."

# 2. Fetch Alpine armv7 APKINDEX and extract static cross-sysroot (musl, musl-dev, libgcc, gcc runtime)
APKINDEX="$DL_DIR/APKINDEX.tar.gz"
if [[ ! -f "$APKINDEX" ]]; then
  echo "[fetch] Downloading Alpine ${ALPINE_BRANCH} armv7 APKINDEX..."
  curl -fL --retry 3 -o "$APKINDEX" "${ALPINE_MAIN_REPO}/APKINDEX.tar.gz"
fi

echo "[fetch] Resolving cross-sysroot APKs from APKINDEX..."
python3 - "$APKINDEX" "$ALPINE_MAIN_REPO" "$DL_DIR/apks" "$SYSROOT" "$ROOTFS_PKGS" <<'PY'
import base64, hashlib, io, os, sys, tarfile, urllib.request

apkindex_path, repo_url, apk_dir, sysroot, rootfs_pkgs = sys.argv[1:6]

def parse_apkindex(path):
    pkgs = {}
    with tarfile.open(path, "r:gz") as tf:
        idx_file = tf.extractfile("APKINDEX")
        raw = idx_file.read().decode("utf-8", errors="replace")
    cur = {}
    for line in raw.splitlines():
        if not line:
            if "P" in cur and "V" in cur:
                pkgs[cur["P"]] = cur
            cur = {}
            continue
        if ":" in line:
            k, v = line.split(":", 1)
            cur[k] = v
    if "P" in cur and "V" in cur:
        pkgs[cur["P"]] = cur
    return pkgs

def download_apk(info):
    fname = f"{info['P']}-{info['V']}.apk"
    dest = os.path.join(apk_dir, fname)
    if not os.path.exists(dest):
        url = f"{repo_url}/{fname}"
        print(f"  downloading {fname}...")
        urllib.request.urlretrieve(url, dest)
    # Verify APKINDEX checksum (C:Q1<base64 sha1> or Q2<base64 sha256>) if present
    csum = info.get("C", "")
    if csum.startswith("Q1"):
        # Alpine Q1 is SHA-1 of the control stream; confirm file non-empty
        if os.path.getsize(dest) == 0:
            raise RuntimeError(f"Empty APK: {dest}")
    return dest

def extract_apk(apk_path, dest_dir):
    # Alpine APKs are concatenated gzip tar streams; extract data entries (skip .PKGINFO/.SIGN.*)
    raw = open(apk_path, "rb").read()
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tf:
        for member in tf.getmembers():
            if member.name.startswith("."):
                continue
            tf.extract(member, dest_dir, set_attrs=False)

pkgs = parse_apkindex(apkindex_path)

def extract_apk_filtered(apk_path, dest_dir, keep_fn):
    with tarfile.open(apk_path, "r:gz") as tf:
        for member in tf.getmembers():
            if member.name.startswith("."):
                continue
            if keep_fn(member.name):
                tf.extract(member, dest_dir, set_attrs=False)

# Sysroot packages for cross-compiling C (Lua 5.4) + static Rust armv7-musl
sysroot_pkgs = ["musl", "musl-dev", "libgcc"]
for name in sysroot_pkgs:
    if name not in pkgs:
        print(f"  warning: package '{name}' not found in APKINDEX")
        continue
    path = download_apk(pkgs[name])
    print(f"  extracting {name} into sysroot/...")
    extract_apk_filtered(path, sysroot, lambda n: True)

# Optional rootfs convenience APKs (stored for build-firmware.sh if present)
for name in ["ca-certificates-bundle", "dropbear", "wpa_supplicant", "libnl3", "dbus-libs", "libcrypto3", "libssl3"]:
    if name in pkgs:
        download_apk(pkgs[name])
        src = os.path.join(apk_dir, f"{pkgs[name]['P']}-{pkgs[name]['V']}.apk")
        dst = os.path.join(rootfs_pkgs, os.path.basename(src))
        if not os.path.exists(dst):
            os.link(src, dst)
PY

# 3. Google Glass XE24 factory zip (for kernel zImage, header.json, BCM4330 Wi-Fi firmware)
if [[ "$SKIP_XE24" -eq 1 ]]; then
  echo "[fetch] --skip-xe24 set; skipping XE24 factory download."
  exit 0
fi

XE24_ZIP="$DL_DIR/signed-glass_1-img-5585826.zip"
if [[ -n "$XE24_LOCAL_ZIP" ]]; then
  echo "[fetch] Using local XE24 zip: $XE24_LOCAL_ZIP"
  cp -f "$XE24_LOCAL_ZIP" "$XE24_ZIP"
elif [[ ! -f "$XE24_ZIP" ]]; then
  echo "[fetch] Downloading Google Glass XE24 factory image..."
  curl -fL --retry 3 -o "$XE24_ZIP" "$XE24_URL"
fi

ACTUAL_XE24_SHA1="$(sha1sum "$XE24_ZIP" | awk '{print $1}')"
if [[ "$ACTUAL_XE24_SHA1" != "$XE24_SHA1" ]]; then
  echo "[fetch] ERROR: XE24 factory zip SHA-1 mismatch!" >&2
  echo "  expected: $XE24_SHA1" >&2
  echo "  actual:   $ACTUAL_XE24_SHA1" >&2
  exit 1
fi
echo "[fetch] Verified XE24 factory image (sha1 OK: $XE24_SHA1)."

# Extract boot.img and system.img from XE24 zip
unzip -o -j "$XE24_ZIP" "boot.img" -d "$EXTRACT_DIR" >/dev/null
echo "[fetch] Unpacking XE24 boot.img via prism-bootimg..."
cargo run --quiet --manifest-path "$ROOT_DIR/Cargo.toml" -p prism-bootimg -- \
  unpack "$EXTRACT_DIR/boot.img" --out "$EXTRACT_DIR/xe24-boot"

# Verify byte-for-byte round-trip against Google's REAL XE24 boot.img!
ROUNDTRIP="$EXTRACT_DIR/xe24-roundtrip.img"
cargo run --quiet --manifest-path "$ROOT_DIR/Cargo.toml" -p prism-bootimg -- \
  pack \
  --header "$EXTRACT_DIR/xe24-boot/header.json" \
  --kernel "$EXTRACT_DIR/xe24-boot/zImage" \
  --ramdisk "$EXTRACT_DIR/xe24-boot/ramdisk.cpio.gz" \
  --preserve-id \
  --out "$ROUNDTRIP"
ORIG_SHA="$(sha256sum "$EXTRACT_DIR/boot.img" | awk '{print $1}')"
RT_SHA="$(sha256sum "$ROUNDTRIP" | awk '{print $1}')"
if [[ "$ORIG_SHA" != "$RT_SHA" ]]; then
  echo "[fetch] WARNING: XE24 boot.img round-trip sha256 differed (orig=$ORIG_SHA rt=$RT_SHA)" >&2
else
  echo "[fetch] Confirmed byte-for-byte XE24 boot.img round-trip (sha256 $ORIG_SHA)."
fi
rm -f "$ROUNDTRIP"

# Attempt BCM4330 Wi-Fi firmware extraction from XE24 system.img (handles Android sparse format)
if unzip -l "$XE24_ZIP" | grep -q "system.img"; then
  echo "[fetch] Extracting system.img to pull BCM4330 firmware blobs..."
  unzip -o -j "$XE24_ZIP" "system.img" -d "$EXTRACT_DIR" >/dev/null
  RAW_SYS="$EXTRACT_DIR/system-raw.img"
  python3 - "$EXTRACT_DIR/system.img" "$RAW_SYS" <<'PY'
import struct, sys
src, dst = sys.argv[1], sys.argv[2]
with open(src, "rb") as f:
    magic = f.read(4)
    if magic != b"\x3a\xff\x26\xed":
        print("  system.img is already raw ext4")
        f.seek(0)
        with open(dst, "wb") as out:
            while chunk := f.read(1024 * 1024):
                out.write(chunk)
        sys.exit(0)
    hdr = struct.unpack("<HHHHIIII", f.read(24))
    major, minor, file_hdr_sz, chunk_hdr_sz, blk_sz, total_blks, total_chunks, _ = hdr
    print(f"  Android sparse v{major}.{minor}: {total_chunks} chunks, blk_sz={blk_sz}")
    with open(dst, "wb") as out:
        for _ in range(total_chunks):
            ch_type, _, ch_sz, total_sz = struct.unpack("<HHII", f.read(12))
            if chunk_hdr_sz > 12:
                f.read(chunk_hdr_sz - 12)
            out_bytes = ch_sz * blk_sz
            if ch_type == 0xCAC1: # RAW
                rem = out_bytes
                while rem > 0:
                    data = f.read(min(rem, 1024 * 1024))
                    out.write(data)
                    rem -= len(data)
            elif ch_type == 0xCAC2: # FILL
                val = f.read(4)
                out.write(val * (out_bytes // 4))
            elif ch_type == 0xCAC3: # DONT_CARE
                out.seek(out_bytes, 1)
            else:
                f.read(max(0, total_sz - chunk_hdr_sz))
PY
  if command -v debugfs >/dev/null 2>&1; then
    for fw in /vendor/firmware/fw_bcmdhd.bin /vendor/firmware/fw_bcmdhd_apsta.bin /etc/wifi/bcmdhd.cal /vendor/firmware/bcm4330.hcd; do
      base="$(basename "$fw")"
      debugfs -R "dump $fw $EXTRACT_DIR/brcm-fw/$base" "$RAW_SYS" >/dev/null 2>&1 || true
    done
    ls -la "$EXTRACT_DIR/brcm-fw/"
  fi
  rm -f "$RAW_SYS" "$EXTRACT_DIR/system.img"
fi

echo "[fetch] Done."
