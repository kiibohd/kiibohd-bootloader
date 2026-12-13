# MK20 recovery loader

The standalone loader uses the MK20 USB controller and FTFL driver from
[mk20dx-hal](https://github.com/kiibohd/mk20dx-hal/tree/kiibohd-dev).
It accepts a raw application linked at `0x2000` over USB DFU. It invalidates
the application record before erasing application flash. It verifies the
written image and vector table before committing, and checks both again on
boot. An interrupted update leaves the device in DFU. The application
start address is fixed, and the final flash erase sector holds the commit
record.

CRC detects accidental corruption. USB DFU does not authenticate images or
implement rollback protection. Treat this as a development recovery loader.
Switching from a factory loader requires a debugger and a new application
upload. Factory applications and existing bootloader records cannot be
reused as an installation of this loader.

| Profile | Flash geometry | Measured loader size | Application range |
| --- | --- | --- | --- |
| MK20D5 on FRDM-K20D50M | 128 KiB, 1 KiB sectors | 6,776 bytes | `0x2000–0x1fbff` |
| MK20D5 keyboard | 128 KiB, 1 KiB sectors | 6,780 bytes | `0x2000–0x1fbff` |
| MK20D7 | 256 KiB, 2 KiB sectors | 6,780 bytes | `0x2000–0x3f7ff` |

Both profiles have an 8 KiB link limit. The loader exceeds the historical
4 KiB limit used by the original Infinity 60% application's linker script.
An Infinity-family port with this loader requires an application linked at
`0x2000`. The FRDM uses an 8 MHz crystal and the keyboard profiles use
16 MHz.

## Build and program

Install the Rust `thumbv7em-none-eabi` target, ARM binutils, dfu-util, and a
debugger tool that supports the target. From the repository root, build
the matching target:

```sh
cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/mk20dx/Cargo.toml --features frdm
cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/mk20dx/Cargo.toml --no-default-features --features mk20d7
```

To build for an MK20D5 keyboard, omit `--features frdm`. Back up all
target flash over SWD before programming. The ELF contains the reset
vectors and the required flash configuration at `0x400`. Program the ELF
at its linked addresses using the debugger. The FRDM's on-board CMSIS-DAP
can be used with pyOCD's `k20d50m` target. Use the board's target USB
connector to find the DFU device. The recovery device uses development
VID:PID `cafe:4021`.

```sh
dfu-util -l -d cafe:4021
dfu-util -d cafe:4021 -a 0 -D application.bin
```

A blank target starts in DFU. External pin reset and the C firmware's
retained `RESET TO LOADER` mailbox also enter DFU. The application should
return to DFU if its image is corrupted. Qualify an installation by
downloading an application spanning more than one erase sector, checking
one cold boot, interrupting a subsequent download, and checking that the
loader stays in DFU after reset. Verify that a later valid download
recovers and that the bootloader flash remains unchanged.

On the FRDM-K20D50M, the target enumerated through a Beagle USB 12.
A 1,124-byte DFU test image crossed the 1 KiB sector boundary, committed,
and wrote the expected SRAM marker. Clearing the marker and issuing a
system reset confirmed a second application handoff. Changing a byte in
the application while preserving the commit sector returned the target to
DFU after reset. Restoring the application restored normal handoff.
The host's dfu-util 0.11 reported successful manifestation before returning
exit code 74 in its post-download USB reset step. The SRAM marker verified
the handoff independently.

To reproduce the FRDM handoff, build and download the fixture after
backing up the target:

```sh
arm-none-eabi-as -mcpu=cortex-m4 -mthumb -o frdm-handoff.o boards/mk20dx/fixtures/frdm-handoff.S
arm-none-eabi-ld -Ttext=0x2000 -e 0x2009 -o frdm-handoff.elf frdm-handoff.o
arm-none-eabi-objcopy -O binary frdm-handoff.elf frdm-handoff.bin
dfu-util -d cafe:4021 -a 0 -D frdm-handoff.bin
```

The FRDM should leave DFU. Halt the target via SWD and check for
`0x4b323044` at `0x20001000`. Read the commit record at `0x0001fc00`
before resuming. Physical keyboard qualification and a power-interruption
test during flash writes remain.

See [kiibohd/controller](https://github.com/kiibohd/controller/tree/master/Bootloader)
for the factory C loader and [kiibohd/pcb](https://github.com/kiibohd/pcb)
for published keyboard schematics.
