# Kiibohd bootloader

[Flash or migrate a Kira](docs/kira-flashing.md) · [Build and qualify the Gemini bootloader](docs/gemini-flashing.md) · [Build and qualify the Keystone bootloaders](docs/keystone-flashing.md) · [MK20 development recovery](docs/mk20-recovery.md)

Rust firmware-update and boot-verification core for Kiibohd SAM4S and MK20
keyboards. The current crate builds without an allocator or standard library
and has host tests for signed images and update failure handling.

The attached SAM4S development board was identified as an ATSAM4SD32C
(CHIPID `0x29a70ee0`) over its onboard J-Link. The target USB connection is
monitored by a Beagle USB 12. The SAM4SD32C USB DFU diagnostic has been exercised over the Beagle.
Kira’s flash-linked development candidate has passed signed installation,
cold boot, rollback rejection, and recovery from debugger resets during
updates on hardware. Supply-loss tests during an active flash command and
the other board ports are pending.

## Original C firmware and Rust status

The original keyboard firmware and factory DFU bootloaders live in
[kiibohd/controller](https://github.com/kiibohd/controller). The scope
below lists the keyboard targets for this Rust bootloader project.

| Keyboard | Original C application | Original C bootloader | Rust status |
| --- | --- | --- | --- |
| Kira (ATSAM4S8B) | [Kira build](https://github.com/kiibohd/controller/blob/master/Keyboards/kira.bash) | [Kira bootloader build](https://github.com/kiibohd/controller/blob/master/Bootloader/Builds/kira.bash) | Signed DFU streams into one 472 KiB application slot and verifies flash readback before committing. The loader fits the 16 KiB boot region and requires an explicit signing key. |
| Gemini Dusk/Dawn (ATSAM4S8B) | [Gemini build](https://github.com/kiibohd/controller/blob/master/Keyboards/geminiduskdawn.bash) | [Gemini bootloader build](https://github.com/kiibohd/controller/blob/master/Bootloader/Builds/geminiduskdawn.bash) | Signed DFU uses a 464 KiB application slot and preserves both firmware settings regions. The 16 KiB build includes both USB connectors and Esc recovery. Hardware qualification is pending. |
| Keystone Fullsize and TKL (ATSAM4S8B) | [Keystone firmware](https://github.com/kiibohd/kiibohd-firmware/tree/main/inputclub/keyboards/keystone) | [Keystone bootloader guide](docs/keystone-flashing.md) | Signed DFU builds for Fullsize (`308f:0026`, `KSFS`) and TKL (`308f:0028`, `KSTK`) with a 464 KiB application slot, preserved RTIC/RMK settings regions, and idle-HIGH Hall strobe / PA15 SDB / PA16 solenoid safety init. Hardware qualification is pending. |
| K-Type (MK20DX256VLH7) | [K-Type build](https://github.com/kiibohd/controller/blob/master/Keyboards/k-type.bash) | [K-Type bootloader build](https://github.com/kiibohd/controller/blob/master/Bootloader/Builds/ktype.bash) | An 8 KiB USB DFU development loader builds. Keyboard qualification is pending. |
| Infinity 60% and Infinity 60% LED (MK20DX128VLF5) | [Infinity build](https://github.com/kiibohd/controller/blob/master/Keyboards/infinity.bash), [Infinity LED build](https://github.com/kiibohd/controller/blob/master/Keyboards/infinity_led.bash) | [Infinity bootloader build](https://github.com/kiibohd/controller/blob/master/Bootloader/Builds/infinity.bash), [Infinity LED bootloader build](https://github.com/kiibohd/controller/blob/master/Bootloader/Builds/infinity_led.bash) | The 8 KiB development loader requires a matching application offset. The historical 4 KiB layout is pending. |

The C releases use a per-session DFU token and allow unsigned images
through factory recovery. The Rust design authenticates a publisher-signed
manifest and payload, checks the product and minimum version, and verifies
the image again before boot. The update formats differ. The Rust
diagnostics stage only small signed evaluation images in SRAM. For
application behavior and keymaps, use the linked controller application
sources.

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
publication. CI publishes SRAM diagnostics and a Kira flash-link test artifact
with a disposable key.

## Kira ATSAM4S8B USB DFU test

Kira's application starts at `0x00404000`; the diagnostic has the same
16 KiB link limit as the factory boot region. It links to SRAM and keeps
the original bootloader and application flash available.

```sh
DEFMT_LOG=off cargo build --locked --release --target thumbv7em-none-eabi   --manifest-path boards/sam4s8b/Cargo.toml
```

With the Kira debug cable connected, select ATSAM4S8B in J-Link Commander.
Use the same SRAM procedure as for the evaluation board, with MSP set to
`0x20020000` and the entry point from the Kira ELF. The product string is
`Kira SRAM DFU diagnostic`. Run `python3 tools/qualify-sam4s-dfu.py <port>`
to exercise its Kira-specific fixture. Reset to return to the installed
firmware. The test uses a separate evaluation key and a 4 KiB SRAM
staging buffer. The USB scratch installer and SWD handoff test use a separate fixture.
The flashing guide covers both diagnostics and the flash-linked candidate.

See [flashing and debugging](docs/flash-and-debug.md) for KiCad schematic
links, the SAM-BA recovery path, and MCU-Link or J-Link development steps.

## Releases

Push a `vX.Y.Z` tag to build and publish the deployable Kira bootloader,
its public key, the flashing tool, and checksums. Set the GitHub repository
variable `KIRA_RELEASE_PUBLIC_KEY_HEX` to the hex encoding of the
uncompressed 65-byte SEC1 P-256 public point. Keep the matching private
key offline and use it to sign RMK application bundles. The CI link test
uses a disposable key. SAM4SD32C diagnostic images are available as CI
artifacts. MK20 production binaries will be added when implemented.

With `GEMINI_RELEASE_PUBLIC_KEY_HEX` configured, the same tag also publishes
the Gemini bootloader binary and its public key. Keep Gemini and Kira private
keys offline. The CI Gemini flash-link artifact embeds a disposable key and
is intended for build verification.
