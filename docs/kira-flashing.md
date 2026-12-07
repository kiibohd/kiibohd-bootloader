# Flash Kira from Windows, Linux, or macOS

This guide is for Input Club Kira keyboards with an ATSAM4S8B. The
application runs at `0x00404000` on both supported bootloaders. Use a
flash-linked application build.

| Installed loader | Update file |
| --- | --- |
| Original C Kira loader | Raw `kira-rmk.bin`, or that binary with a Kira DFU suffix |
| Current Rust signed loader | The same raw application in a signed `KIIBLD01` bundle |
| Early experimental Rust SRAM-staging loader | This RMK build exceeds its 96 KiB limit |

One release can ship one raw application and one release-signed bundle of
those exact bytes. The signed bundle is reusable across Kiras whose
loaders trust the same release key, provided the firmware version
satisfies each keyboard’s rollback floor. Keys are selected when building
the Rust loader. The CI link-test artifact uses a disposable key and
cannot verify production updates.

## Install the host tools

Install Python 3.10 or newer and `dfu-util` 0.11 or newer. In a Python
virtual environment, install PyUSB and the signature verification
package. HIDAPI supplies the runtime HID-IO connection for USB-only
reflash.

```sh
python -m pip install pyusb cryptography hidapi
```

Use `python3` where that is the name of your Python executable. Put
`dfu-util` on `PATH` and make the libusb 1.0 library available to PyUSB.
Linux users may need a udev rule or access to the DFU device. On macOS,
Homebrew supplies `dfu-util` and libusb. On Windows use a matching
libusb-1.0 DLL and associate WinUSB with **only** Kira's DFU mode device
(`308f:0012`). Leave the runtime keyboard HID driver attached.
[Official dfu-util platform notes](https://dfu-util.sourceforge.net/)

For SWD migration, also install [probe-rs](https://probe.rs/docs/getting-started/installation/).
Use a build that supports ATSAM4S8B and exposes `download --restore-unwritten
--verify`. A CMSIS-DAP probe such as MCU-Link or a J-Link can connect to
Kira's SWDIO, SWCLK, GND, and target voltage reference. For pin locations see
the [Kira KiCad project](https://github.com/kiibohd/pcb/tree/master/Kira)
and the [flash and debug guide](flash-and-debug.md#connect-a-debug-probe).

## Update the application over USB DFU

1. Connect Kira by USB and press its recessed reset switch. On RMK the
   HID-IO FlashMode command also enters DFU. Use the recessed switch for
   the factory loader's physical update session.
2. Run `python tools/flash-kira.py identify`. The factory and signed
   loaders both use `308f:0012`, so the tool checks the USB product and
   DFU interface. Keep one Kira in DFU at a time.
3. Pass the file for the installed loader. Power-cycle the keyboard after
   a successful download if it remains in DFU. The RMK runtime is
   `308f:0013`.

```sh
# Original C loader
python tools/flash-kira.py dfu kira-rmk.bin

# Rust signed loader
python tools/flash-kira.py dfu kira-rmk-signed.bin
```

The tool checks the Kira load address via its vectors, the signed bundle
length and digest, and the device’s update format before downloading.
The Rust loader verifies the release signature on the device and
enforces the rollback floor. The original loader's factory update may
clear legacy settings and the SAM4S user signature as part of its
normal update sequence.

To sign the application for a loader you built, use its corresponding
private release key. Keep that key separate from the binaries and host
update tool. The distributor can give users the signed bundle without
sharing the key.

```sh
python tools/sign-image.py --key release-key.pem --target 0x4b495241 --version 1 --address 0x00404000 kira-rmk.bin kira-rmk-signed.bin
```

## Reflash a running RMK keyboard over USB

After installing the current Rust loader, use this command for updates
from running RMK. The tool sends HID-IO FlashMode, waits for signed DFU,
downloads the signed application, and sends DFU_DETACH to reboot. The
loader accepts that reboot request only after the session commits a
verified update. The tool waits for the keyboard’s original USB serial
number to reappear.

```sh
python tools/flash-kira.py reflash kira-rmk-signed.bin
```

Leave the SWD ribbon off for normal use and application updates. Use it
for bootloader replacement, debugging, and recovery that needs SWD. If
the application cannot enter DFU, use the recessed reset switch to enter
signed DFU, then run the `dfu` and `reboot` commands.

The Kira **DFU** custom keycode can be assigned in Vial. Pressing that key
enters DFU, as does Escape while holding Right Ctrl + Right Shift on the
factory map. For unattended updates, use the HID-IO `reflash` command.

## Install the current Rust loader over SWD

1. Obtain the flash-linked Rust loader binary, its 65-byte uncompressed
   SEC1 public key, and a signed application bundle from the same release
   key. The [flash and debug guide](flash-and-debug.md#build-the-flash-linked-kira-candidate)
   covers building this set yourself.
2. Connect Kira's USB cable and the SWD probe to the **same** keyboard.
   Enter its DFU mode. Identify the probe selector with
   `probe-rs list`.
3. Run the command below with a new backup filename. Add
   `--backup-only` to do the preflight and take a backup without
   changing the keyboard. Use a different filename for a later migration.
4. After the download finishes, power-cycle Kira and confirm it
   enumerates as an RMK keyboard.

```sh
python tools/flash-kira.py migrate kira-loader.bin kira-rmk-signed.bin --public-key kira-release.sec1 --probe VID:PID:SERIAL --backup kira-original-flash.bin
```

Migration checks the loader, verifies that the signed bundle matches the
loader’s public key, and captures the original 512 KiB of main flash
before programming. For a factory Kira it checks that the signed journal
region is erased. For an earlier Rust loader it checks the journal and
the incoming version, preserving the rollback floor. Installing a
loader with a different release key enrolls the key in that loader.
The initial SWD write covers only the first 16 KiB and verifies it by
readback. The tool then resets into the Rust loader and sends the
application through signed DFU, which commits its update journal. The
migration keeps the legacy settings, existing RMK settings, user
signature, and boot-selection bits outside that write.

If the bootloader programming succeeds and the signed download is
interrupted, enter signed DFU using the recessed reset switch and run
the `dfu` command with the matching signed bundle again. Retain the SWD
backup. If you need to recover a factory keyboard from a failed loader
write, program the verified 512 KiB backup at the flash base and
reset through the same probe. This restores the firmware and settings
captured at backup time.

```sh
probe-rs download --chip ATSAM4S8B --protocol swd --probe VID:PID:SERIAL --format bin --base-address 0x00400000 --restore-unwritten --verify kira-original-flash.bin
probe-rs reset --chip ATSAM4S8B --protocol swd --probe VID:PID:SERIAL
```

Use the [SAM-BA ROM recovery procedure](flash-and-debug.md#sam4s-recovery-without-a-debug-probe)
when you need ROM recovery and have accounted for any erase required
to enter it.

## Hardware qualification

On Linux, the original C loader (USB device revision `0x04f9`) accepted
a 161,472-byte RMK application. The same bytes were installed through
signed DFU after SWD migration. SWD readback matched the application
after both updates. Each loader booted the application and Vial
responded over USB. The migration preserved both settings ranges.
An installed RMK build also completed a second signed update using
`reflash` and answered Vial again, with no SWD commands or physical reset.

Run `python tools/test_flash_kira.py` for host-side checks covering
image formats, signatures, retries, and backup ordering. CI schedules
these checks on Windows, Linux, and macOS. The attached-keyboard run
above used Linux.
