# Kiibohd bootloader

Rust firmware-update and boot-verification core for Kiibohd SAM4S and MK20
keyboards. The current crate builds without an allocator or standard library
and has host tests for signed images and update failure handling.

The attached SAM4S development board was identified as an ATSAM4SD32C
(CHIPID `0x29a70ee0`) over its onboard J-Link. The target USB connection is
monitored by a Beagle USB 12. The SAM4S and MK20 USB transports, flash
drivers, startup/handoff code, and persistent metadata are still pending.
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
