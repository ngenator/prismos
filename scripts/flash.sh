#!/usr/bin/env bash
set -euo pipefail

# PrismOS Anti-Brick Flashing Utility for Google Glass Explorer Edition
# Hard allowlist: ONLY boot, recovery, system, cache, userdata may ever be written.
# xloader, bootloader, and fpga are REFUSED IN CODE.

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT_DIR="$ROOT_DIR/out"
BACKUP_DIR="$ROOT_DIR/backup"
EXTRACT_DIR="$ROOT_DIR/firmware/extracted"
GLASS_MAX_BOOT=8388608
GLASS_HOST="${GLASS_HOST:-root@172.16.42.1}"

ALLOWED_PARTITIONS="boot recovery system cache userdata"

assert_partition_allowed() {
  local part="$1"
  case "$part" in
    xloader|bootloader|fpga)
      echo "REFUSED: partition '$part' is permanently blocked by PrismOS anti-brick policy!" >&2
      exit 99
      ;;
  esac
  for ok in $ALLOWED_PARTITIONS; do
    if [[ "$part" == "$ok" ]]; then
      return 0
    fi
  done
  echo "REFUSED: partition '$part' is not in allowlist ($ALLOWED_PARTITIONS)." >&2
  exit 98
}

require_backup() {
  if [[ ! -f "$BACKUP_DIR/boot.img" ]]; then
    echo "REFUSED: $BACKUP_DIR/boot.img not found. Run '$0 backup' before flashing boot!" >&2
    exit 97
  fi
}

assert_boot_size() {
  local img="$1"
  local sz
  sz="$(stat -c '%s' "$img")"
  if [[ "$sz" -gt "$GLASS_MAX_BOOT" ]]; then
    echo "REFUSED: $img is ${sz} bytes, exceeding 8 MiB Glass partition bound (${GLASS_MAX_BOOT})." >&2
    exit 96
  fi
}

confirm_write() {
  local msg="$1"
  local skip="${2:-}"
  if [[ "$skip" == "--yes" ]]; then
    return 0
  fi
  echo "CONFIRM: $msg"
  read -r -p "Type 'yes' to continue: " ans
  if [[ "$ans" != "yes" ]]; then
    echo "Aborted."
    exit 1
  fi
}

self_test() {
  echo "[self-test] Verifying anti-brick partition refusals..."
  for forbidden in xloader bootloader fpga mmcblk0; do
    if (assert_partition_allowed "$forbidden") 2>/dev/null; then
      echo "FAIL: forbidden partition '$forbidden' was allowed!" >&2
      exit 1
    fi
  done
  for allowed in boot recovery system cache userdata; do
    assert_partition_allowed "$allowed"
  done
  # Missing backup check using isolated temp path
  local old_backup="$BACKUP_DIR"
  BACKUP_DIR="/tmp/prismos-nonexistent-backup-$$"
  if (require_backup) 2>/dev/null; then
    echo "FAIL: missing backup check did not refuse!" >&2
    exit 1
  fi
  BACKUP_DIR="$old_backup"
  # Oversized boot check
  local tmp_big="/tmp/prismos-big-boot-$$.img"
  truncate -s $((GLASS_MAX_BOOT + 4096)) "$tmp_big"
  if (assert_boot_size "$tmp_big") 2>/dev/null; then
    rm -f "$tmp_big"
    echo "FAIL: oversized boot image was not refused!" >&2
    exit 1
  fi
  rm -f "$tmp_big"
  echo "[self-test] PASSED: all anti-brick guardrails active."
}

case "${1:-help}" in
  --self-test)
    self_test
    ;;
  unlock)
    confirm_write "fastboot oem unlock WIPES userdata on Glass XE (run twice if prompted)" "${2:-}"
    fastboot oem unlock
    ;;
  test-ram)
    IMG="${2:-$OUT_DIR/boot-prismos.img}"
    assert_boot_size "$IMG"
    echo "[flash] Booting $IMG from RAM (nothing written to flash)..."
    fastboot boot "$IMG"
    ;;
  backup)
    mkdir -p "$BACKUP_DIR"
    echo "[flash] Backing up stock boot partition and layout over SSH ($GLASS_HOST)..."
    ssh "$GLASS_HOST" "dd if=/dev/block/platform/omap/omap_hsmmc.1/by-name/boot bs=1M 2>/dev/null" > "$BACKUP_DIR/boot.img"
    ssh "$GLASS_HOST" "cat /proc/partitions" > "$BACKUP_DIR/partitions.txt"
    sha256sum "$BACKUP_DIR/boot.img" > "$BACKUP_DIR/boot.img.sha256"
    echo "[flash] Backup saved to $BACKUP_DIR/boot.img"
    ;;
  flash-rootfs)
    IMG="${2:-$OUT_DIR/rootfs.img}"
    assert_partition_allowed userdata
    confirm_write "Write $IMG to Glass userdata partition over SSH with read-back SHA-256 verification" "${3:-}"
    LOCAL_SHA="$(sha256sum "$IMG" | awk '{print $1}')"
    SIZE="$(stat -c '%s' "$IMG")"
    ssh "$GLASS_HOST" "dd of=/dev/block/platform/omap/omap_hsmmc.1/by-name/userdata bs=1M conv=fsync" < "$IMG"
    REMOTE_SHA="$(ssh "$GLASS_HOST" "head -c $SIZE /dev/block/platform/omap/omap_hsmmc.1/by-name/userdata | sha256sum" | awk '{print $1}')"
    if [[ "$LOCAL_SHA" != "$REMOTE_SHA" ]]; then
      echo "ERROR: read-back SHA-256 mismatch! local=$LOCAL_SHA remote=$REMOTE_SHA" >&2
      exit 1
    fi
    echo "[flash] rootfs.img written and verified (sha256 $LOCAL_SHA)."
    ;;
  flash-boot)
    IMG="${2:-$OUT_DIR/boot-prismos.img}"
    assert_partition_allowed boot
    require_backup
    assert_boot_size "$IMG"
    confirm_write "Flash $IMG to Glass boot partition via fastboot flash:raw (recovery stays untouched)" "${3:-}"
    fastboot flash:raw boot "$IMG"
    ;;
  write-partition)
    PART="${2:?partition required}"
    IMG="${3:?image required}"
    assert_partition_allowed "$PART"
    confirm_write "Flash $IMG to allowlisted partition '$PART'" "${4:-}"
    fastboot flash:raw "$PART" "$IMG"
    ;;
  ssh-update)
    BIN="$ROOT_DIR/target/armv7-unknown-linux-musleabihf/release/prismosd"
    echo "[flash] Updating prismosd binary over SSH ($GLASS_HOST)..."
    scp "$BIN" "$GLASS_HOST:/usr/bin/prismosd.new"
    ssh "$GLASS_HOST" "mv /usr/bin/prismosd.new /usr/bin/prismosd && chmod +x /usr/bin/prismosd && killall prismosd || true"
    echo "[flash] Updated. BusyBox init respawns prismosd automatically."
    ;;
  restore-xe24)
    BOOT_IMG="${BACKUP_DIR}/boot.img"
    if [[ ! -f "$BOOT_IMG" ]]; then
      BOOT_IMG="${EXTRACT_DIR}/boot.img"
    fi
    assert_partition_allowed boot
    assert_boot_size "$BOOT_IMG"
    confirm_write "Restore stock XE24 boot image ($BOOT_IMG) to Glass boot partition" "${2:-}"
    fastboot flash:raw boot "$BOOT_IMG"
    ;;
  *)
    cat <<EOF
Usage: $0 <command> [args] [--yes]
  --self-test                 Run non-destructive anti-brick policy checks
  unlock                      Unlock fastboot bootloader (wipes userdata)
  test-ram [boot.img]         RAM-only dry-run via fastboot boot (safe)
  backup                      Back up stock boot.img + partition table via SSH
  flash-rootfs [rootfs.img]   Stream rootfs.img to userdata over SSH + verify SHA-256
  flash-boot [boot.img]       Flash boot.img via fastboot flash:raw (requires backup & <=8 MiB)
  ssh-update                  Update prismosd binary in-place over SSH
  restore-xe24                Restore backed-up or extracted stock XE24 boot.img
EOF
    ;;
esac
