# Keystone Fullsize and TKL signed DFU bootloader

Both Keystone Fullsize and Keystone TKL use the `ATSAM4S8BA-AU` (64-pin QFP)
with a 12 MHz crystal on `PB8`/`PB9` and a single USB-C connector on
`PB10`/`PB11`. The Rust signed DFU loader fits in the 16 KiB boot region at
`0x00400000` and exposes USB DFU with manufacturer `Input Club`:

| Board | Signed Target ID | DFU VID:PID | Runtime VID:PID |
| --- | --- | --- | --- |
| Keystone Fullsize | `0x4b534653` (`KSFS`) | `308f:0026` | `308f:0027` |
| Keystone TKL | `0x4b53544b` (`KSTK`) | `308f:0028` | `308f:0029` |

## Hardware safety during DFU

Keystone uses active-LOW P-MOSFET Hall matrix strobes (`DMG2301LK-7` powered
through a 300 mA `MIC5504-3.3YM5-TR` LDO), an optional active-HIGH solenoid
gate (`PA16`), and dual `IS31FL3743B` LED drivers whose `SDB` pin (`PA15`) also
drives two active-LOW yellow DFU/debug LEDs (`LED118`/`LED119` on Fullsize,
`LED97`/`LED98` on TKL).

Immediately after clock setup, the bootloader:
1. Releases `PB4` (`Strobe5`) and `PB5` (`Strobe6`) from JTAG via `MATRIX->CCFG_SYSIO`.
2. Drives all 22 (Fullsize) or 18 (TKL) Hall strobe pins **HIGH** (inactive) so the 3.3 V LDO cannot overheat.
3. Drives `PA16` (optional solenoid) **LOW** (off).
4. Drives `PA15` (`SDB`) **LOW** (shuts down both `IS31FL3743B` LED drivers and illuminates the yellow DFU indicator LEDs).

## Flash map

| Region | Address range | Size | Purpose |
| --- | --- | ---: | --- |
| Bootloader | `0x00400000–0x00403fff` | 16 KiB | Signed DFU loader |
| Signed application | `0x00404000–0x00477fff` | 464 KiB | RTIC or RMK application |
| Keystone settings | `0x00478000–0x00479fff` | 8 KiB | Shared Hall/actuation/audio settings (2×4 KiB) |
| RMK Vial settings | `0x0047a000–0x0047bfff` | 8 KiB | RMK dynamic keymap storage (2×4 KiB) |
| Signed update journal | `0x0047c000–0x0047dfff` | 8 KiB | Bootloader commit journal (2×4 KiB) |
| Reserved / calibration | `0x0047e000–0x0047ffff` | 8 KiB | Factory/board reserved pages |

## Build and verify size

Provide an uncompressed 65-byte SEC1 P-256 public key for each board variant:

```sh
# Fullsize
DEFMT_LOG=off KIIBOHD_KEYSTONE_FS_SIGNING_PUBLIC_KEY=/absolute/path/keystone-fs.sec1 \
  cargo build --locked --release --target thumbv7em-none-eabi \
  --target-dir target/keystone-fs --manifest-path boards/sam4s8b/Cargo.toml \
  --features flash-keystone-fs --bin sam4s8b-dfu
arm-none-eabi-objcopy -O binary target/keystone-fs/thumbv7em-none-eabi/release/sam4s8b-dfu \
  bootloader-keystone-fs-sam4s8b.bin
test "$(wc -c < bootloader-keystone-fs-sam4s8b.bin)" -le 16384

# TKL
DEFMT_LOG=off KIIBOHD_KEYSTONE_TKL_SIGNING_PUBLIC_KEY=/absolute/path/keystone-tkl.sec1 \
  cargo build --locked --release --target thumbv7em-none-eabi \
  --target-dir target/keystone-tkl --manifest-path boards/sam4s8b/Cargo.toml \
  --features flash-keystone-tkl --bin sam4s8b-dfu
arm-none-eabi-objcopy -O binary target/keystone-tkl/thumbv7em-none-eabi/release/sam4s8b-dfu \
  bootloader-keystone-tkl-sam4s8b.bin
test "$(wc -c < bootloader-keystone-tkl-sam4s8b.bin)" -le 16384
```

## Sign and install an application

```sh
# Fullsize (target KSFS = 0x4b534653, DFU PID 0x0026)
python3 tools/sign-image.py --key keystone-fs-private.pem --target 0x4b534653 \
  --version 1 --address 0x00404000 keystonefs.bin keystonefs-signed.dfu
dfu-suffix --vid 0x308f --pid 0x0026 --add keystonefs-signed.dfu
dfu-util -d 308f:0026 -a 0 -D keystonefs-signed.dfu

# TKL (target KSTK = 0x4b53544b, DFU PID 0x0028)
python3 tools/sign-image.py --key keystone-tkl-private.pem --target 0x4b53544b \
  --version 1 --address 0x00404000 keystonetkl.bin keystonetkl-signed.dfu
dfu-suffix --vid 0x308f --pid 0x0028 --add keystonetkl-signed.dfu
dfu-util -d 308f:0028 -a 0 -D keystonetkl-signed.dfu
```

## Hardware qualification (pending Keystone boards)

1. Back up the full 512 KiB flash over SWD (`P1` J-Link needle header or `P2` 18-pin header) and compare two reads before flashing.
2. Verify NRST tactile switch (`S116` FS / `S95` TKL) enters DFU with yellow `PA15` LEDs lit, RGB LEDs off, strobes idle-HIGH, and LDO cool.
3. Verify `308f:0026` (FS) and `308f:0028` (TKL) DFU enumeration, signed update install, cold boot, and HID-IO `FlashMode` (`0x0016`) GPBR handoff.
4. Verify rejection of cross-board (`KSFS` vs `KSTK`), wrong-key, rollback, and corrupted bundles, plus interrupted-update recovery.
