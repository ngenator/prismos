# Building & Flashing PrismOS (Anti-Brick Guide)

## Provenance-Verified Inputs

No proprietary Google Glass firmware blobs are stored in this repository. Run:

```bash
# Downloads Alpine 3.25.1 armv7 minirootfs/sysroot and Google Glass XE24 factory zip
scripts/fetch.sh

# Or supply a local copy of signed-glass_1-img-5585826.zip (offline build)
scripts/fetch.sh --xe24-zip /path/to/signed-glass_1-img-5585826.zip
```

Pinned hashes verified automatically:
- Alpine 3.25.1 `armv7` minirootfs SHA-256: `8613f913a130001b88e2477f6c032da5c170eb7854aff9a5f3e25c6225235469`
- Google Glass XE24 factory zip SHA-1: `46430bc827267796566f0a73d9b503059759561c`

## Build Firmware Images

```bash
scripts/build-firmware.sh
```

Outputs in `out/`:
- `boot-prismos.img` — XE24 kernel + PrismOS Alpine initramfs (strictly `<= 8,388,608` bytes)
- `boot-rescue.img` — Stay-in-RAM rescue image (USB RNDIS at `172.16.42.1`)
- `rootfs.img` — ext4 rootfs with static `armv7` `prismosd` + bundled Lua apps + auto-resize flag
- `SHA256SUMS`

## Anti-Brick Flashing Policy (`scripts/flash.sh`)

- Hard allowlist: ONLY `boot`, `recovery`, `system`, `cache`, and `userdata` may ever be written. `xloader`, `bootloader`, and `fpga` are **refused in code**.
- `recovery` is never modified by standard installation so the hardware button combo always recovers.
- `flash-boot` refuses without `backup/boot.img` and refuses any image larger than 8 MiB.
- Uses `fastboot flash:raw` to work around Glass XE's bootloader quirk with modern `platform-tools`.
- Writes `rootfs.img` over SSH with read-back SHA-256 verification.

### Safe Flash Procedure (On Physical Glass XE)

1. Verify guardrails locally: `scripts/flash.sh --self-test`
2. Enter fastboot mode (power off, hold camera button, press power, wait 10–15s).
3. Unlock bootloader (wipes `userdata`): `scripts/flash.sh unlock`
4. **RAM-only dry-run (writes nothing to flash)**: `scripts/flash.sh test-ram out/boot-rescue.img`
5. Back up stock `boot.img` & partition table over USB SSH: `scripts/flash.sh backup`
6. Flash persistent rootfs to `userdata`: `scripts/flash.sh flash-rootfs out/rootfs.img`
7. Flash PrismOS boot image: `scripts/flash.sh flash-boot out/boot-prismos.img`
8. In-place future updates: `scripts/flash.sh ssh-update`
9. Full rollback to stock XE24 kernel/boot: `scripts/flash.sh restore-xe24`
