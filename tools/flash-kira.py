#!/usr/bin/env python3
"""Flash an Input Club Kira through factory or signed DFU, or install the Rust loader over SWD."""

import argparse
from dataclasses import dataclass
from hashlib import sha256
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
from zlib import crc32

VID, PID = 0x308F, 0x0012
FLASH_BASE, BOOT_SIZE, FLASH_SIZE = 0x00400000, 16 * 1024, 512 * 1024
APP_BASE, APP_SIZE = FLASH_BASE + BOOT_SIZE, 472 * 1024
TARGET, MAGIC, MANIFEST_SIZE = 0x4B495241, b"KIIBLD01", 120


@dataclass(frozen=True)
class DfuDevice:
    product: str
    kind: str
    interface: int
    path: str | None


def run(command, *, capture=False, timeout=120):
    executable = shutil.which(command[0])
    if executable is None:
        raise ValueError(f"Install {command[0]} and put it on PATH.")
    return subprocess.run(
        [executable, *command[1:]], check=True, text=True, capture_output=capture,
        timeout=timeout,
    ).stdout


def find_dfu():
    import usb.core
    import usb.util

    devices = list(usb.core.find(find_all=True, idVendor=VID, idProduct=PID))
    if not devices:
        return None
    if len(devices) != 1:
        raise ValueError("Connect one Kira in DFU mode at a time.")
    device = devices[0]
    try:
        (interface,) = [
            i for config in device for i in config
            if (i.bInterfaceClass, i.bInterfaceSubClass, i.bInterfaceProtocol,
                i.bAlternateSetting) == (0xFE, 1, 2, 0)
        ]
        product = device.product
        name = usb.util.get_string(device, interface.iInterface) if interface.iInterface else ""
        if product == "Kira signed DFU":
            kind = "signed"
        elif product == "Kira" and name in ("Kiibohd DFU", "Kiibohd DFU Secure"):
            kind = "factory-secure" if name.endswith(" Secure") else "factory"
        else:
            raise ValueError(f"Unsupported DFU device {product!r}, interface {name!r}.")
        path = None
        if device.bus is not None and device.port_numbers:
            path = f"{device.bus}-" + ".".join(map(str, device.port_numbers))
        return DfuDevice(product, kind, interface.bInterfaceNumber, path)
    finally:
        usb.util.dispose_resources(device)


def require_dfu(*kinds):
    device = find_dfu()
    if device is None:
        raise ValueError("No Kira in DFU mode. Press Kira’s recessed reset switch.")
    if device.kind not in kinds:
        if device.kind == "factory-secure":
            raise ValueError("Factory DFU requires authorization for this session. Use Kira’s recessed reset switch to enter its documented physical update mode.")
        raise ValueError(f"{device.kind} DFU does not accept this update format.")
    return device


def hidio_devices():
    import hid
    return [
        device for device in hid.enumerate(VID, 0x0013)
        if (device.get("usage_page"), device.get("usage")) == (0xFF1C, 0x1100)
    ]


def enter_dfu():
    import hid
    devices = hidio_devices()
    if len(devices) != 1:
        raise ValueError("Connect one running Kira with a HID-IO interface.")
    device = hid.device()
    try:
        device.open_path(devices[0]["path"])
        request = b"\x00\x00\x02\x16\x00".ljust(65, b"\x00")
        if device.write(request) != len(request):
            raise ValueError("Kira did not receive the complete HID-IO FlashMode request.")
        if bytes(device.read(64, 2000))[:6] != b"\x20\x04\x16\x00\x00\x00":
            raise ValueError("Kira did not acknowledge HID-IO FlashMode.")
    finally:
        device.close()
    return devices[0].get("serial_number")


def reboot_signed():
    import usb.core
    import usb.util

    dfu = require_dfu("signed")
    (device,) = usb.core.find(find_all=True, idVendor=VID, idProduct=PID)
    try:
        # DFU_DETACH is accepted by the new loader only after this session commits
        # a signed update. The control reply is sent before the MCU resets.
        device.ctrl_transfer(0x21, 0, 1000, dfu.interface, timeout=2000)
    finally:
        usb.util.dispose_resources(device)


def reflash(path):
    kind, image = read_update(path)
    if kind != "signed":
        raise ValueError("USB-only reflash requires a signed application bundle.")
    if shutil.which("dfu-util") is None:
        raise ValueError("Install dfu-util and put it on PATH.")
    if find_dfu() is not None:
        raise ValueError("A Kira is already in DFU. Connect one running Kira for USB-only reflash.")

    serial = enter_dfu()
    download(wait_for_signed_dfu(None), image)
    reboot_signed()
    until = time.monotonic() + 25
    while time.monotonic() < until:
        if any(d.get("serial_number") == serial for d in hidio_devices()):
            print("Kira rebooted into its USB application.")
            return
        time.sleep(0.25)
    raise ValueError("The signed update was downloaded, but Kira’s USB application did not return.")


def read_image(path, limit):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{path.name} exceeds {limit} bytes.")
    return data


def check_vectors(data, address):
    if len(data) < 10:
        raise ValueError("The image is shorter than an executable vector table.")
    stack, reset = struct.unpack_from("<II", data)
    if stack % 8 or not 0x20000000 < stack <= 0x20020000:
        raise ValueError("The image does not have a valid Kira stack pointer.")
    if not reset & 1 or not address + 8 <= (reset & ~1) < address + len(data):
        raise ValueError(f"The reset vector is outside the image linked at {address:#010x}.")


def split_suffix(image):
    if image[-8:-5] != b"UFD":
        return image
    if len(image) < 16 or image[-5] != 16:
        raise ValueError("Invalid or unsupported DFU suffix length.")
    _, product, vendor, _ = struct.unpack_from("<HHHH", image[-16:])
    if (vendor, product) != (VID, PID):
        raise ValueError("The DFU suffix targets a different device.")
    if int.from_bytes(image[-4:], "little") != (crc32(image[:-4]) ^ 0xFFFFFFFF):
        raise ValueError("The DFU suffix checksum does not match.")
    return image[:-16]


def with_suffix(image):
    image += struct.pack("<HHHH3sB", 0xFFFF, PID, VID, 0x0110, b"UFD", 16)
    return image + struct.pack("<I", crc32(image) ^ 0xFFFFFFFF)


def read_update(path):
    data = split_suffix(read_image(path, APP_SIZE + MANIFEST_SIZE + 16))
    if not data.startswith(MAGIC):
        if len(data) > APP_SIZE:
            raise ValueError("The raw application exceeds Kira’s 472 KiB application slot.")
        check_vectors(data, APP_BASE)
        return "factory", data

    if len(data) < MANIFEST_SIZE:
        raise ValueError("The signed update header is incomplete.")
    target, _, address, size = struct.unpack_from("<IIII", data, 8)
    image = data[MANIFEST_SIZE:]
    if (target, address, size) != (TARGET, APP_BASE, len(image)) or size > APP_SIZE:
        raise ValueError("The signed manifest does not match the Kira application layout.")
    if sha256(image).digest() != data[24:56]:
        raise ValueError("The signed update’s SHA-256 digest does not match its application.")
    check_vectors(image, APP_BASE)
    return "signed", data


def check_loader(loader, public_key, update):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives import hashes
    from cryptography.hazmat.primitives.asymmetric import ec, utils

    check_vectors(loader, FLASH_BASE)
    if b"Kira signed DFU" not in loader:
        raise ValueError("Expected a flash-linked Kira signed bootloader.")
    if len(public_key) != 65 or public_key[0] != 4 or public_key[1:] not in loader:
        raise ValueError("The uncompressed P-256 public key does not match the bootloader.")
    verifier = ec.EllipticCurvePublicKey.from_encoded_point(ec.SECP256R1(), public_key)
    r, s = (int.from_bytes(update[offset:offset + 32], "big") for offset in (56, 88))
    try:
        verifier.verify(utils.encode_dss_signature(r, s), update[:56], ec.ECDSA(hashes.SHA256()))
    except InvalidSignature as error:
        raise ValueError("The signed update does not match the bootloader’s public key.") from error


def download(device, image):
    command = ["dfu-util", "-d", ",308f:0012", "-i", str(device.interface), "-a", "0"]
    if device.path:
        command += ["-p", device.path]
    # dfu-util removes the standard device suffix before transmitting the image.
    with tempfile.TemporaryDirectory(prefix="kira-dfu-") as temp:
        path = Path(temp) / "kira.dfu"
        path.write_bytes(with_suffix(image))
        run([*command, "-D", str(path)])


def probe_flash(args):
    output = run(["probe-rs", "read", *args, "b32", hex(FLASH_BASE), str(FLASH_SIZE // 4)],
                 capture=True)
    words = output.split()
    if len(words) != FLASH_SIZE // 4 or any(len(word) != 8 for word in words):
        raise ValueError("The SWD backup did not contain exactly 512 KiB of flash words.")
    return struct.pack(f"<{len(words)}I", *(int(word, 16) for word in words))


def write_backup(destination, data):
    with destination.open("xb") as stream:
        stream.write(data)
    if destination.read_bytes() != data:
        raise ValueError("The backup file failed readback verification.")


def wait_for_signed_dfu(path):
    until = time.monotonic() + 20
    last_error = None
    while time.monotonic() < until:
        try:
            device = find_dfu()
        except (OSError, ValueError) as error:
            # USB can be enumerated before the host releases the device to libusb.
            last_error = error
        else:
            if device and device.kind == "signed" and (path is None or device.path == path):
                return device
        time.sleep(0.25)
    hint = f" Last USB error: {last_error}" if last_error is not None else ""
    raise ValueError("Signed DFU did not enumerate. Press the recessed reset switch, then "
                     "retry with the dfu command and the signed bundle." + hint)


def check_journal(journal, kind, image_version):
    if kind.startswith("factory"):
        if journal != b"\xff" * len(journal):
            raise ValueError("The signed journal area is occupied. Review it over SWD before migrating this Kira.")
        return

    records = []
    for offset in (0, 4096):
        # SAM4S stores the publication marker on its own 512-byte page.
        record = journal[offset:offset + 144]
        if journal[offset + 512:offset + 516] != bytes(4):
            continue
        magic, sequence, state, floor, version = struct.unpack_from("<4sIIII", record)
        checksum, = struct.unpack_from("<I", record, 140)
        if (magic != b"KJR1" or sequence == 0 or state not in (0x52445901, 0x504E4401)
                or version < floor or (state == 0x52445901 and version != floor)
                or checksum != crc32(record[:140])):
            raise ValueError("The signed update journal is corrupt. Preserve the backup and inspect it over SWD.")
        records.append((sequence, floor))
    records.sort()
    if len(records) == 2 and (records[0][0] == records[1][0] or records[0][1] > records[1][1]):
        raise ValueError("The signed journal records disagree. Inspect them over SWD.")
    if records and (image_version < records[-1][1] or records[-1][0] >= 0xFFFFFFFE):
        raise ValueError("The signed journal cannot accept the update version or has exhausted its sequence counter.")


def migrate(options):
    kind, image = read_update(options.image)
    if kind != "signed":
        raise ValueError("SWD migration requires the signed application bundle.")
    loader = read_image(options.bootloader, BOOT_SIZE)
    check_loader(loader, read_image(options.public_key, 65), image)
    device = require_dfu("factory", "factory-secure", "signed")
    if options.backup.exists():
        raise ValueError(f"Choose a new backup filename. {options.backup} already exists.")
    args = ["--chip", "ATSAM4S8B", "--protocol", "swd", "--probe", options.probe]
    if shutil.which("dfu-util") is None:
        raise ValueError("Install dfu-util and put it on PATH.")
    before = probe_flash(args)
    check_vectors(before[:BOOT_SIZE], FLASH_BASE)
    marker = b"Kira signed DFU" if device.kind == "signed" else "Kira".encode("utf-16-le")
    if marker not in before[:BOOT_SIZE]:
        raise ValueError("The loader found over SWD does not match the Kira detected over USB.")
    write_backup(options.backup, before)
    print(f"Saved and verified {options.backup} ({len(before)} bytes).", flush=True)
    version, = struct.unpack_from("<I", image, 12)
    check_journal(before[0x7C000:0x7E000], device.kind, version)
    if options.backup_only:
        return

    # Use the exact bytes already validated, rather than reopening the caller's input.
    with tempfile.TemporaryDirectory(prefix="kira-swd-") as temp:
        path = Path(temp) / "bootloader.bin"
        path.write_bytes(loader)
        run(["probe-rs", "download", *args, "--format", "bin", "--base-address", hex(FLASH_BASE),
             "--restore-unwritten", "--verify", str(path)])
    run(["probe-rs", "reset", *args])
    download(wait_for_signed_dfu(device.path), image)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="action", required=True)
    sub.add_parser("identify", help="identify the one Kira currently in DFU mode")
    sub.add_parser("reboot", help="boot a signed update committed in the current DFU session")
    unattended = sub.add_parser("reflash", help="enter DFU, flash a signed bundle and reboot over USB only")
    unattended.add_argument("image", type=Path)
    dfu = sub.add_parser("dfu", help="flash a raw application on factory DFU or a signed bundle on Rust DFU")
    dfu.add_argument("image", type=Path)
    swd = sub.add_parser("migrate", help="back up Kira, install the signed loader and flash the application")
    swd.add_argument("bootloader", type=Path)
    swd.add_argument("image", type=Path)
    swd.add_argument("--public-key", type=Path, required=True, help="uncompressed SEC1 public point compiled into the loader")
    swd.add_argument("--probe", required=True, help="probe-rs VID:PID:SERIAL selector for the probe wired to this Kira")
    swd.add_argument("--backup", type=Path, required=True, help="new file for the original 512 KiB flash image")
    swd.add_argument("--backup-only", action="store_true", help="validate all inputs and save a read-only backup")
    args = parser.parse_args()
    try:
        if args.action == "reboot":
            reboot_signed()
            print("Kira accepted the reboot request.")
            return
        if args.action == "reflash":
            reflash(args.image)
            return
        if args.action == "identify":
            device = require_dfu("factory", "factory-secure", "signed")
            print(f"{device.product} ({device.kind}), interface {device.interface}, port {device.path or 'unavailable'}")
            return
        if args.action == "dfu":
            kind, image = read_update(args.image)
            download(require_dfu(kind), image)
        else:
            migrate(args)
        if args.action != "migrate" or not args.backup_only:
            print("DFU download completed. Power-cycle Kira if it remains in DFU.")
    except (ImportError, OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"Kira update failed: {error}\n")
    except KeyboardInterrupt:
        parser.exit(130, "Kira update interrupted. Keep the backup if you started migration.\n")


if __name__ == "__main__":
    main()
