# Kiibohd bootloader

Rust firmware-update and boot-verification core for Kiibohd SAM4S and MK20
keyboards. The current crate builds without an allocator or standard library
and has host tests for signed images and update failure handling.

The attached SAM4S development board was identified as an ATSAM4SD32C
(CHIPID `0x29a70ee0`) over its onboard J-Link. The target USB connection is
monitored by a Beagle USB 12. The SAM4SD32C USB DFU diagnostic has been exercised over the Beagle.
The deployable SAM4S and MK20 flash drivers, startup/handoff code, and
persistent metadata are still pending.
This repository does not yet produce a replacement bootloader binary.

## Build and test

```sh
cargo test --locked
cargo test --locked --no-default-features --features compact-p256
cargo check --locked --target thumbv7em-none-eabi --no-default-features --features compact-p256
```

The Cortex-M4 target check compiles the portable core. Board builds and
physical qualification are separate. See the [update design and legacy
review](docs/update-security.md) for port requirements and test cases.

## SAM4SD32C SRAM test

Run `tools/run-sam4sd32c-smoke.sh` with the evaluation board's J-Link
connected, the Rust Cortex-M4 target installed, and J-Link Commander
and ARM binutils on PATH. The script loads a diagnostic into SRAM,
checks rejection of a changed signature and acceptance of a signed
image, reads the result via SWD, then resets the board. A passing result
is `4b424c01`. The fixture's public key is for this test only. This build
uses a 16 KiB link limit and requires an ARM C compiler to build the
vendored signature verifier.

## SAM4SD32C USB DFU test

From the repository root, build the SRAM diagnostic with the 16 KiB link limit:

```sh
DEFMT_LOG=off cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/sam4sd32c-smoke/Cargo.toml --features usb-dfu --bin sam4sd32c-dfu
```

Use J-Link to reset and halt the development board. Load the raw diagnostic
binary at `0x20000000` in SRAM, set MSP to `0x20028000`, and set PC to the
ELF entry point reported by `arm-none-eabi-readelf -h`. Resume and find the
`SAM4SD32C SRAM DFU diagnostic` USB product (`308f:0012`). Run
`python3 tools/qualify-sam4s-dfu.py <port>` with USB access. It checks
a valid bundle, rejection of a changed payload, and a successful retry
after clearing the error. Check the returned DFU status because dfu-util
can exit successfully even when the device reports an error.

The diagnostic accepts only the evaluation fixture's signing key. It
stages at most 4 KiB in SRAM and does not program flash or start the
downloaded image. Reset the development board to exit the diagnostic.

## SAM4SD32C flash journal test

The `sam4sd32c-flash` binary uses the same SRAM loader procedure as the
USB diagnostic. It checks that bank 1 addresses `0x005fe000–0x005fffff` are
erased before writing either of the two scratch erase units. The test
publishes and reads a pending and committed journal record, erases those
scratch units, and verifies they are blank again. Read the
`FLASH_SMOKE_RESULT` symbol via J-Link. A passing result is `4b424c02`.
Run this only on the ATSAM4SD32C development board with that scratch region
available. The test leaves the installed application and bootloader alone.

## CI and tagged releases

The GitHub Actions workflow tests both crypto backends and enforces 75%
Rust line coverage. It uploads one LCOV report per backend and builds the
SAM4SD32C and Kira diagnostic images individually. The coverage gate covers the
host-testable Rust core. Hardware paths use the J-Link and USB diagnostics.

A `v*` tag runs the same checks, then publishes production binaries and
`SHA256SUMS` to the GitHub release. The release job requires deployable
binaries for ATSAM4SD32C, ATSAM4S8B, MK20DX128VLF5, and MK20DX256VLH7.
Those production targets are pending, so tagging currently stops before
publication. SRAM diagnostics are available as CI artifacts.

## Kira ATSAM4S8B USB DFU test

Kira's application starts at `0x00404000`; the diagnostic has the same
16 KiB link limit as the factory boot region. It links to SRAM and keeps
the original bootloader and application flash available.

```sh
DEFMT_LOG=off cargo build --locked --release --target thumbv7em-none-eabi   --manifest-path boards/kira-sam4s8b/Cargo.toml
```

With the Kira debug cable connected, select ATSAM4S8B in J-Link Commander.
Use the same SRAM procedure as for the evaluation board, with MSP set to
`0x20020000` and the entry point from the Kira ELF. The product string is
`Kira SRAM DFU diagnostic`. Run `python3 tools/qualify-sam4s-dfu.py <port>`
to exercise its Kira-specific fixture. Reset to return to the installed
firmware. The test uses a separate evaluation key and a 4 KiB SRAM
staging buffer. Production installation and boot handoff are pending.
