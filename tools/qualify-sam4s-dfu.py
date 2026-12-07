#!/usr/bin/env python3
"""Qualify signed SAM4S USB downloads on a diagnostic or a provisioned Kira."""

import argparse
from pathlib import Path
import re
import struct
import subprocess
import tempfile


def fixture_bytes(source, name):
    match = re.search(rf"pub const {name}: \[u8; \d+\] = \[(.*?)\];", source, re.S)
    if not match:
        raise ValueError(f"missing {name} in the diagnostic fixture")
    return bytes(int(value, 16) for value in re.findall(r"0x[\da-fA-F]+", match[1]))


def kira_bundle(path):
    data = Path(path).read_bytes()
    if len(data) < 128:
        raise ValueError(f"{path}: incomplete signed bundle")
    magic, product, version, address, length = struct.unpack_from("<8sIIII", data)
    if (magic, product, address) != (b"KIIBLD01", 0x4B495241, 0x00404000):
        raise ValueError(f"{path}: expected a signed Kira application bundle")
    if length != len(data) - 120 or length > 472 * 1024:
        raise ValueError(f"{path}: unexpected application length")
    return version, data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", help="Linux USB port path, such as 3-1")
    parser.add_argument(
        "--kira-persistent", nargs=2, metavar=("OLDER", "NEWER"),
        help="program NEWER to Kira’s only application slot and test signed DFU rejection",
    )
    args = parser.parse_args()
    if not re.fullmatch(r"\d+-\d+(?:\.\d+)*", args.port):
        parser.error("expected a Linux USB port path")
    device = Path("/sys/bus/usb/devices") / args.port
    try:
        identity = tuple((device / name).read_text().strip()
                         for name in ("idVendor", "idProduct", "product"))
        accepted = "DFU state(2) = dfuIDLE, status(0)"
        rejected = "DFU state(10) = dfuERROR, status(2)"
        if args.kira_persistent:
            if identity != ("308f", "0012", "Kira signed DFU"):
                raise ValueError("the selected device is not running the signed Kira bootloader")
            (older_version, older), (newer_version, valid) = map(kira_bundle, args.kira_persistent)
            if older_version >= newer_version:
                raise ValueError("OLDER must have a lower signed version than NEWER")
            tampered = valid[:-1] + bytes([valid[-1] ^ 1])
            bad_signature = valid[:56] + bytes([valid[56] ^ 1]) + valid[57:]
            checks = (
                ("changed manifest signature rejected", bad_signature, rejected),
                ("truncated download rejected", valid[:120 + 512], rejected),
                ("changed payload rejected", tampered, rejected),
                ("newer signed image installed", valid, accepted),
                ("older signed image rejected", older, rejected),
            )
        else:
            fixtures = {
                "SAM4SD32C SRAM DFU diagnostic": "sam4sd32c-smoke/src/fixture.rs",
                "Kira SRAM DFU diagnostic": "kira-sam4s8b/src/fixture.rs",
                "Kira scratch DFU diagnostic": "kira-sam4s8b/src/install_fixture.rs",
                "Kira scratch install DFU diagnostic": "kira-sam4s8b/src/install_fixture.rs",
            }
            fixture_path = fixtures.get(identity[2])
            if identity[:2] != ("308f", "0012") or fixture_path is None:
                raise ValueError("the selected device is not a SAM4S SRAM diagnostic")
            root = Path(__file__).resolve().parent.parent
            fixture_file = root / "boards" / fixture_path
            fixture = fixture_file.read_text()
            if fixture_file.stem == "install_fixture":
                payload = fixture_file.with_suffix(".bin").read_bytes()
            else:
                payload = fixture_bytes(fixture, "IMAGE")
            valid = fixture_bytes(fixture, "MANIFEST") + payload
            tampered = valid[:-1] + bytes([valid[-1] ^ 1])
            checks = (
                ("signed image accepted", valid, accepted),
                ("changed payload rejected", tampered, rejected),
                ("signed retry accepted", valid, accepted),
            )

        with tempfile.TemporaryDirectory() as scratch:
            image = Path(scratch) / "fixture.dfu.bin"
            for label, data, final_status in checks:
                image.write_bytes(data)
                subprocess.run(
                    ["dfu-suffix", "-a", str(image), "-v", "308f", "-p", "0012"],
                    check=True, stdout=subprocess.DEVNULL, timeout=5,
                )
                transfer = subprocess.run(
                    ["dfu-util", "-d", "308f:0012", "-p", args.port, "-a", "0", "-D", str(image)],
                    capture_output=True, text=True, timeout=60,
                )
                # Invalid signatures and rollback are rejected during DNLOAD,
                # before dfu-util reaches its final "Download done." message.
                statuses = re.findall(r"DFU state\(\d+\) = \w+, status\(\d+\)", transfer.stdout + transfer.stderr, re.I)
                expected = final_status.lower()
                passed = bool(statuses) and statuses[-1].lower() == expected
                if final_status == accepted:
                    passed = passed and transfer.returncode == 0 and "Download done." in transfer.stdout
                if not passed:
                    raise ValueError(f"{label}: unexpected DFU result:\n{transfer.stdout}\n{transfer.stderr}")
                print(label.capitalize() + ".")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"DFU qualification failed: {error}\n")


if __name__ == "__main__":
    main()
