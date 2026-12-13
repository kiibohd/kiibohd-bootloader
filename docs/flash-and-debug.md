# Flashing and debugging Kiibohd bootloaders

Use the KiCad project and PCB revision matching your board. Modern KiCad
can open the legacy `.pro`, `.sch`, and `.kicad_pcb` files. The MCU sheets
identify the SWD nets, reset switch, reference voltage, and ground.
[Kiibohd PCB repository](https://github.com/kiibohd/pcb)

| Hardware | probe-rs chip | Bootloader flash start | Schematics |
| --- | --- | --- | --- |
| Kira | `ATSAM4S8B` | `0x00400000` | [Kira KiCad](https://github.com/kiibohd/pcb/tree/master/Kira) |
| Gemini Dusk/Dawn | `ATSAM4S8B` | `0x00400000` | [Gemini-specific build and SWD procedure](gemini-flashing.md) |
| SAM4SD32C evaluation board | `ATSAM4SD32C` | `0x00400000` in the normal bank mapping | Use the evaluation board manual and its board revision |
| K-Type | `MK20DX256VLH7` or the exact name in your probe's target database | `0x00000000` | [K-Type KiCad](https://github.com/kiibohd/pcb/tree/master/K-Type) |
| Infinity 60% MK20 | `MK20DX128VLF5` or the exact name in your probe's target database | `0x00000000` | [Infinity IC60 KiCad](https://github.com/kiibohd/pcb/tree/master/IC60) |

The SAM4S SRAM diagnostics have vectors linked at `0x20000000`.
Kira and Gemini also have flash-linked bootloaders at `0x00400000`.
Match the programming procedure to the ELF address and keyboard.

## Recommended development path for all targets

Use a dedicated SWD probe such as MCU-Link in CMSIS-DAP mode or a SEGGER
J-Link. Connect probe ground, target voltage reference, SWDIO, and SWCLK.
Connect target nRESET if the board exposes it, to support attaching under
reset. On the keyboard schematics the signals appear as `SWD_DIO`,
`SWD_CLK`, and `MCU_RESET`. Power the target using its normal supply
and match the probe's voltage reference. Check the connector pinout in
the schematic and PCB view before attaching a cable. On an evaluation
board with an onboard debugger, use that debugger's USB port for SWD and
the separate target USB port for DFU. [NXP MCU-Link documentation](https://docs.nxp.com/bundle/LPCXpresso55S36UM/page/topics/onboard_debugger.html)

List available probes and select one explicitly if several are connected.

```sh
probe-rs list
probe-rs chip list
probe-rs info --probe PROBE_SELECTOR --protocol swd --speed 1000
```

For SAM4S, read the chip ID at `0x400e0740`. Kira's tested ATSAM4S8B
reported `0x28ac0ae0`; the ATSAM4SD32C evaluation board reported
`0x29a70ee0`. Check the table against the board and the chip marking
before using a target-specific image.

```sh
probe-rs read --chip ATSAM4S8B --probe PROBE_SELECTOR --protocol swd b32 0x400e0740 2
```

### SRAM debugging with MCU-Link or J-Link

Build the correct diagnostic using the commands in the [README](../README.md),
then extract the raw bytes and inspect the ARM ELF entry point. Use only the
SRAM-linked diagnostic for this procedure.

```sh
arm-none-eabi-objcopy -O binary path/to/diagnostic.elf /tmp/kiibohd-dfu-sram.bin
arm-none-eabi-readelf -h -l path/to/diagnostic.elf
probe-rs gdb --chip ATSAM4S8B --probe PROBE_SELECTOR --protocol swd \
  --reset-halt --gdb-connection-string 127.0.0.1:1338
```

In another terminal, open GDB with ARM support and the same ELF. Replace
`ENTRY_FROM_READELF` with the actual entry point.

```gdb
target extended-remote 127.0.0.1:1338
restore /tmp/kiibohd-dfu-sram.bin binary 0x20000000
set $sp = 0x20020000
set $pc = ENTRY_FROM_READELF
continue
```

Kira uses stack top `0x20020000`; the ATSAM4SD32C diagnostic uses
`0x20028000`. Leaving GDB connected and using `continue` is important
with probe-rs because detaching can leave the core halted. Run the USB
qualification in another terminal. On Linux, substitute the actual USB
port from `dfu-util -l`.

```sh
python3 tools/qualify-sam4s-dfu.py 3-1
```

For J-Link Commander, the equivalent steps are `r`, `h`,
`loadbin /tmp/kiibohd-dfu-sram.bin, 0x20000000`, `wreg MSP, STACK_TOP`,
`SetPC ENTRY_FROM_READELF`, and `g`. Interrupt or halt the CPU to inspect
registers and memory. Reset the target to leave the SRAM diagnostic.

### Kira scratch-flash install test

Build the optional `kira-sam4s8b-install` SRAM diagnostic and load it with
the same debugger procedure as the USB diagnostic. This test checks that
`0x00478000–0x0047afff` is entirely erased before touching it. It rejects a
changed bundle, installs the matching test bundle and journal records,
verifies the resulting boot vectors, and transfers control to the signed
scratch fixture. The fixture reports the MSP it observed to the SRAM
harness, which verifies MSP and VTOR and erases all three scratch units.
The factory bootloader, application start, and reserved tail configuration
pages stay outside the write range.

```sh
DEFMT_LOG=off cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/kira-sam4s8b/Cargo.toml --features install-smoke \
  --bin kira-sam4s8b-install
```

After loading the SRAM image and setting the stack and PC, use:

```gdb
continue
x/wx &KIRA_INSTALL_RESULT
```

Result `0x4b424c04` means install, verification, execution from the
scratch fixture, and cleanup passed.
The signature checks can take about a minute at the reset clock. If the
debug server does not report the SRAM breakpoint, interrupt the session
and inspect the result word after execution reaches `kira_install_done`.
Result `1` means the scratch region was occupied and was left untouched.
Result `2` indicates a failed tamper check. Result `3` means install or
verification failed but cleanup passed. Result `4` means cleanup could not
be verified. Result `5` means the handoff cookie, MSP, or VTOR did not match.
If debugging an interruption, inspect the scratch contents before retrying.

### Kira USB DFU scratch-flash test

Build the USB diagnostic with the scratch installer enabled:

```sh
DEFMT_LOG=off cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/kira-sam4s8b/Cargo.toml --features usb-install-smoke \
  --bin kira-sam4s8b-dfu
```

Use the same SRAM loading procedure and Kira MSP as above. This variant
enumerates as `Kira scratch DFU diagnostic`. Run
`python3 tools/qualify-sam4s-dfu.py 3-1` with the board's USB port. The
test sends a signed fixture, a copy with a changed payload, and the
signed fixture again. For an accepted transfer, Kira stages the complete
payload, checks it, programs the scratch image and journal, verifies the
committed image, and erases the three sectors before reporting success.
The range and blank preflight are the same as for the SWD install test.
The SWD install test above separately exercises the jump into the fixture.

The diagnostic uses a control-endpoint-only USB driver to fit the 16 KiB
factory boot region, and still links to SRAM for this test. Reset Kira when the USB test finishes to resume the installed
firmware. If a transfer is interrupted during a flash operation, inspect
the scratch region over SWD before retrying.

### Build the flash-linked Kira candidate

The candidate links the bootloader at `0x00400000` with a 16 KiB limit.
It accepts up to 472 KiB of signed application data at
`0x00404000–0x00479fff`. The loader authenticates the manifest and checks the
version floor before either recording a pending update or erasing an application
sector. It streams data to the application slot using one 512-byte page
buffer, verifies the SHA-256 digest and vectors from flash, then commits the
manifest and version together. The reserved ranges are
`0x0047a000–0x0047bfff` for RMK settings, `0x0047c000–0x0047dfff` for the
signed journal, and `0x0047e000–0x0047ffff` for legacy settings.

Choose a P-256 development signing key first. Export the uncompressed
65-byte SEC1 public point and pass its path when building.

```sh
openssl ec -in dev-signing-key.pem -pubout -conv_form uncompressed -outform DER |
  tail -c 65 > /tmp/kira-dev-public.sec1
KIIBOHD_KIRA_SIGNING_PUBLIC_KEY=/tmp/kira-dev-public.sec1 DEFMT_LOG=off \
  cargo build --locked --release --target thumbv7em-none-eabi \
  --manifest-path boards/kira-sam4s8b/Cargo.toml --features flash-kira \
  --bin kira-sam4s8b-dfu
```

The CI flash-link artifact uses a disposable key and serves as a link
and footprint check. Hardware qualification uses a separately built
candidate and its matching signed application. Back up the factory flash
before installing the candidate. It requires its own committed and
authenticated manifest to boot an application. Entry into DFU uses the
recessed reset switch, the existing firmware-to-bootloader backup-register
marker, or recovery after boot verification fails. All of these paths
apply the same signature policy.

Sign the raw application linked at `0x00404000`, then send the signed
bundle to the `Kira signed DFU` device.

```sh
python3 tools/sign-image.py --key dev-signing-key.pem --target 0x4b495241 \
  --version 1 --address 0x00404000 application.bin kira-signed-update.bin
dfu-util -d 308f:0012 -p 3-1 -a 0 -D kira-signed-update.bin
```

Check the final DFU status, then power-cycle Kira to exercise verification
and boot. To test tamper and rollback handling, sign two versions of an
application and pass both raw signed bundles while Kira is in DFU.

```sh
python3 tools/qualify-sam4s-dfu.py 3-1 --kira-persistent kira-v1.bin kira-v2.bin
```

This test writes the newer application and raises the persistent version
floor. Use a newer version at or above the device’s current floor. The
tool tests an invalid signature, a truncated download, a changed payload, a
valid newer image, and rejection of the older image. Reset and verify that the new application
enumerates. Once an update starts modifying the application slot, a failed
transfer leaves the keyboard in signed DFU. Retry the signed bundle from
block zero. A rejected manifest leaves the installed application intact.

Boot verification runs after the PLL is configured. The loader switches the
CPU to the main crystal before handing off, since the application may
reconfigure the PLL. For a reset-to-USB benchmark, use the same signed test
payload and signing key with the old and new loaders, then run the timing
tool against each loader.

```sh
python3 tools/measure-kira-boot.py /sys/bus/usb/devices/3-1 \
  --probe VID:PID:SERIAL --product 'Kira (bring-up)'
```

This measurement includes the debugger reset and USB enumeration. A warm
SWD reset can retain the previous clock configuration. Use a physical power
cycle and an independent timer to compare cold-start verification itself.

On Kira, a power-cycle comparison of instrumented loaders with the same
signed 96 KiB image measured 9,431 RTT ticks before the change and 378 ticks
after it, a 24.9× reduction from loader entry to authenticated handoff
readiness. This interval ends before the application's USB enumeration.
The uninstrumented loader also cold-booted a 152,376-byte signed RMK image.

### Qualify recovery from an interrupted Kira update

Use a development board with a verified flash backup, a known-good
signed application, and a matching signed bundle at a higher version.
Run each interruption as a separate update. Attach GDB over SWD using the
exact ELF programmed on the keyboard. In another terminal, start the
higher-version DFU download. Use a flash hardware breakpoint in either
of these locations.

- Stop after `ApplicationFlash::write` returns for the first 512-byte
  application page. Locate the return from the application write loop
  in the ELF disassembly. Metadata writes also use the page programmer.
- Stop at the call that publishes the ready journal record, after flash
  readback and image verification. The earlier journal publication
  writes the pending record before the first erase.

Save the application and both journal slots over SWD before resetting.
The first case should contain a partial application. The second should
contain the complete signed payload. In both cases the latest journal
record should be pending and retain the previous committed version floor.

Reset through SWD and check that the device enumerates as
`Kira signed DFU`. Check that an image below the previous version floor
is rejected, retry the interrupted signed image, and verify USB
enumeration into the application after reset. Both breakpoint tests
passed on Kira. To qualify a supply loss during an active flash command,
cut power during erase or programming with an externally controlled
switch and repeat the recovery checks.

### Persistent programming with SWD

1. Confirm the board identity and have the corresponding factory
   recovery image available. Back up the readable flash and any
   configuration to retain before replacing the bootloader.
2. Verify every ELF load segment with `arm-none-eabi-readelf -l`.
   The image must be linked to that board's bootloader region.
   Verify the application start separately. In particular, older MK20
   configurations can use either a 4 KiB or an 8 KiB application offset.
3. Program and verify the matched flash-linked ELF. With probe-rs, use
   the exact supported target name. With J-Link Commander, select the
   device, then use `loadfile` on the matched ELF or HEX and reset. Use a
   sector-scoped operation to preserve unrelated flash.
4. Confirm the processor starts from flash and that the expected DFU
   identity appears when entering recovery. For a provisioned signed
   bootloader, confirm it rejects a changed image and boots the signed
   application after reset.

```sh
probe-rs download --chip TARGET --probe PROBE_SELECTOR --protocol swd \
  --verify path/to/flash-linked-bootloader.elf
probe-rs reset --chip TARGET --probe PROBE_SELECTOR --protocol swd
```

On MK20, SWD is the recommended bootloader replacement path. Check the
image's Kinetis flash configuration field at `0x400` before programming.
It affects debug access and recovery. Use the board's exact target
description and keep a known-good image for that variant.
[Legacy controller bootloader notes](https://github.com/kiibohd/controller/tree/master/Bootloader)

## SAM4S recovery without a debug probe

SAM4S has a built-in **SAM-BA ROM monitor**. This is the simplest recovery
path without a dedicated probe if the board exposes its erase/recovery
mechanism. Use BOSSA or Microchip's SAM-BA tooling over the target USB
connection. Kira's recessed reset button normally enters the Kiibohd DFU
bootloader. Entering SAM-BA via the hardware ERASE mechanism is a separate
operation and can erase the existing bootloader, application, and
configuration. Check the exact board revision before using the ERASE
connection. Kira's schematic library labels the MCU signal
`ERASE/PB12`. [Kira KiCad project](https://github.com/kiibohd/pcb/tree/master/Kira) · [Kiibohd SAM-BA notes](https://kiibohd.github.io/2018/03/17/Engineering-Update-March-2018.html)

1. Save the matching factory recovery image and any readable data first.
   Enter the ROM monitor using the board's documented ERASE/reset path,
   then confirm the target's USB serial port.
2. Run BOSSA's read-only identification command with that port and
   confirm the chip is the intended SAM4S.
3. On an erased device, write and verify the matched raw bootloader
   binary at flash offset zero. Enable boot from flash and reset.
   If using a factory image that includes the application, confirm the
   complete image layout before programming.

```sh
bossac --port /dev/ttyACM0 --info
bossac --port /dev/ttyACM0 --offset 0 --write --verify --boot=1 --reset bootloader.bin
```

Use the options supported by your BOSSA build. Once the bootloader runs,
use its application DFU interface for the matching application image.
[BOSSA project and supported targets](https://github.com/shumatech/BOSSA)
