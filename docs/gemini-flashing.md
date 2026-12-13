# Gemini Dusk/Dawn signed DFU bootloader

Gemini uses the ATSAM4S8B. The Rust loader fits the factory 16 KiB region
at `0x00400000` and exposes USB DFU as `308f:0014` with manufacturer
`Hexgears`. It probes both USB connectors via PA12 while the device is
unaddressed and carries the selected port through the application handoff.
The factory Esc switch uses PB1 and PA26. Hold Esc during power-on to enter
DFU, or release it and press it again in DFU to retry booting.

| Region | Address range |
| --- | --- |
| Bootloader | `0x00400000–0x00403fff` |
| Signed application | `0x00404000–0x00477fff` |
| RTIC settings | `0x00478000–0x00479fff` |
| RMK settings | `0x0047a000–0x0047bfff` |
| Signed update journal | `0x0047c000–0x0047dfff` |

This implementation builds and passes host tests. Testing on a Gemini is
pending. Use the [original C bootloader board code][c-board] and
[Kiibohd PCB repository][pcb] to check your board's revision and pins.

## Build and install over SWD

Build with an uncompressed 65-byte SEC1 P-256 public key. For a qualification
build, keep a disposable private key for signing the test application.

```sh
DEFMT_LOG=off KIIBOHD_GEMINI_SIGNING_PUBLIC_KEY=/absolute/path/gemini.sec1 \
  cargo build --locked --release --target thumbv7em-none-eabi \
  --target-dir target/gemini --manifest-path boards/kira-sam4s8b/Cargo.toml \
  --features flash-gemini --bin kira-sam4s8b-dfu
elf=target/gemini/thumbv7em-none-eabi/release/kira-sam4s8b-dfu
arm-none-eabi-readelf -l "$elf"
arm-none-eabi-objcopy -O binary "$elf" bootloader-gemini-sam4s8b.bin
test "$(wc -c < bootloader-gemini-sam4s8b.bin)" -le 16384
```

Kira and Gemini share the Cargo board harness and have distinct feature
selections, signing targets and public-key inputs. The ELF above is the
Gemini build. Connect a CMSIS-DAP or J-Link probe using the
[SWD and recovery guide](flash-and-debug.md). Back up and verify the full
512 KiB flash before installing the bootloader. Program only the linker
regions listed by `readelf` and verify the programmed bytes. The
original factory application stays in flash until a signed update is
written. The Rust loader requires a valid signed journal to boot it.

## Install a matching signed application

Build a Gemini RTIC or RMK application from
[kiibohd-firmware](https://github.com/kiibohd/kiibohd-firmware). Supply the
raw application binary to the signing tool, before adding a DFU suffix.
Choose a signed version at least as high as the installed version.
The application can request DFU through the factory backup-register marker,
including its HID-IO FlashMode action. Alternatively, hold Esc while
plugging in the board.

```sh
python3 tools/sign-image.py --key gemini-private.pem --target 0x47454d49 \
  --version 1 --address 0x00404000 gemini-app.bin gemini-signed.dfu
dfu-suffix --vid 0x308f --pid 0x0014 --add gemini-signed.dfu
dfu-util -d 308f:0014 -a 0 -D gemini-signed.dfu
```

After a successful download, power-cycle, or press Esc briefly from DFU
with Esc released beforehand. The application should enumerate as
`308f:0015`. This bundle format is for the signed Rust loader. Use the
factory firmware's suffixed artifact when the original C loader is installed.

## Hardware qualification

1. Back up the factory loader, application and settings over SWD. Save and
   compare two full reads before programming.
2. Check DFU on each USB connector with one cable at a time. Check that
   holding Esc starts DFU and a new Esc press restarts the loader.
3. Install a signed Gemini application over each connector. Cold-boot and
   verify that the firmware starts, the settings ranges match the backup,
   and application-triggered DFU works on each connector.
4. Verify rejection of a different key, Kira target, lower version and a
   corrupted payload. Interrupt a signed update, verify that the loader
   stays in DFU, and recover by installing a matching signed bundle.
5. Restore the complete original backup if using a temporary qualification
   key. Verify flash readback and the original application's cold boot.

[c-board]: https://github.com/kiibohd/controller/blob/master/Bootloader/Devices/Gemini_Dusk_Dawn.c
[pcb]: https://github.com/kiibohd/pcb
