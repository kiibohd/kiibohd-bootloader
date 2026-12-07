# Update security and board ports

## Legacy C review

Kira's installed bootloader identifies as `0x0407`. The matching local
controller revision is `90681c7b5ecc31652173ece6bf5d7af4725d268a`. The
current C checkout retains the same basic update authorization design.

- The SAM4S and MK20 code checks two 32-bit words from the first DFU block
  against values saved across reset. This checks possession of a session
  token. The token is independent of the firmware bytes, and the loader
  programs later blocks without a publisher signature or signed digest.
- The physical reset and other recovery conditions can permit unsigned
  flashing. This helps recover a board and removes publisher authentication
  from those paths. Device identifiers used for ROM-loader entry are
  identifiers rather than credentials.
- The C write path operates in place. An interrupted update can leave an
  incomplete application. The handoff checks blank flash and reset state
  without authenticating the application bytes at boot. The DFU image
  suffix CRC checks accidental corruption and supplies no authenticity.

Sources are
[the installed revision's SAM4S policy](https://github.com/kiibohd/controller/blob/90681c7b5ecc31652173ece6bf5d7af4725d268a/Bootloader/Devices/sam4s8b.c),
[the MK20 policy](https://github.com/kiibohd/controller/blob/master/Bootloader/Devices/mk20dx256vlh7.c),
and [the DFU write path](https://github.com/kiibohd/controller/blob/master/Bootloader/main.c).

## Signed updates

A production bootloader will pin an ECDSA P-256 public key. SAM4S
uses the opt-in `compact-p256` backend for the SRAM diagnostic. It
calls the verification entry point from Apache-2.0-licensed p256-m at
the revision recorded in `vendor/p256-m/UPSTREAM`. Signing and RNG code
are discarded at link time. The default host build uses RustCrypto. The release
signing key stays on the signing system. Use a separate development key
with debug hardware. The release signing tool is
`tools/sign-image.py`. It writes the manifest followed by the raw application
bytes. Kira’s flash-linked build accepts an explicit public key. Release key
provisioning and the release signing workflow are pending.

The wire format is a fixed 120-byte manifest. Integers are little-endian.
The signature covers the first 56 bytes using ECDSA P-256 with SHA-256.

| Bytes | Field |
| --- | --- |
| 0–7 | ASCII magic `KIIBLD01` |
| 8–11 | Provisioned product identifier |
| 12–15 | Monotonic release version |
| 16–19 | Application load address |
| 20–23 | Application payload length |
| 24–55 | SHA-256 of exact application bytes |
| 56–119 | Raw signature `r \|\| s`, 32 big-endian bytes per component |

The portable core authenticates the manifest and checks the product,
rollback floor, and application range before accepting payload bytes. The
DFU block decoder handles manifests split across transfers, validates
block order, and forwards bounded payload bytes to the selected writer.
Kira uses the in-place writer. It verifies the digest and vectors from
programmed flash before committing. Staged diagnostics also verify the
full payload before touching the destination. Boot verifies the committed
manifest and application bytes again on every boot.

Board implementations must store the commit record and rollback floor
so that an interrupted write fails closed. A successful commit must
never lower the version floor. Recovery uses the same signature policy
and remains available if the application is missing or fails validation.
The public key, bootloader, and version floor need an appropriate hardware
protection and provisioning design on each MCU. Debug-port access and
full-chip erase are outside the software authenticity guarantee until
those protections are configured and validated. Keep the evaluation
board's debug access available during development.

## Commit journal

The Rust core alternates 148-byte records across two separate erase units.
A record is published by programming its four-byte completion word last.
Before the first application erase, it publishes a recovery record holding
the previous version floor. After signed readback passes, it publishes the
new manifest and higher version floor together. Boot verification checks
the committed signature, payload hash, and reset vectors again.

The record checksum detects accidental damage. Corrupt complete records
fail closed rather than allowing fallback to an older version floor.
Board storage must keep metadata protected from application writes and
must reserve space for two independently erasable slots. Fault-injection
tests cover cuts at every byte of body and marker programming. Actual
SAM4S erase/program interruption and protection still require hardware tests.

The published SAM4S HAL 0.3.1 offset-based flash implementation indexes some
caller buffers using the flash offset, and its write path rejects offsets
outside bank 0. The board port needs corrected operations before it uses
nonzero offsets for metadata or the second bank for staging.

## Hardware

The legacy application addresses are references for compatibility.
A signed bootloader, metadata, and staging region may require a new
partition layout. Measure the linked bootloader and available storage
before choosing any new application offset. The compact
SAM4SD32C verification diagnostic occupies 7,048 bytes including its
vector table and fixture. The linker rejects a diagnostic over 16 KiB.
USB and flash code are outside this measurement.

| Target | Legacy application start |
| --- | --- |
| Kira ATSAM4S8B | `0x00404000` |
| ATSAM4SD32C development board | `0x00404000` in the legacy linker configuration |
| MK20DX128VLF5 | `0x00001000` |
| MK20DX256VLH7, including K-Type | `0x00002000` |

Kira streams updates into one application slot and keeps two reserved
journal sectors. An invalid manifest leaves the installed image intact.
Once the loader records a pending update and starts overwriting the slot,
a reset or transfer failure leaves Kira in signed DFU until a valid image
is installed. The loader hashes flash readback and checks the boot vectors
before committing the manifest and raising the rollback floor. Application
writes stay below the RMK settings partition.

With the Beagle attached, qualify power-on, USB DFU enumeration, signed
installation, rejection of unsigned or wrong-board images, interruption
during flash writes, rollback rejection, and recovery back to DFU. Repeat
on Kira and on each MK20 variant before distributing binaries. Each target
needs its own flash map and hardware protection qualification.
