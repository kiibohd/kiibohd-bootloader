#!/usr/bin/env python3
"""Check signed and tampered downloads on a SAM4S SRAM diagnostic."""

import argparse
from pathlib import Path
import re
import subprocess
import tempfile


def fixture_bytes(source, name):
    match = re.search(rf"pub const {name}: \[u8; \d+\] = \[(.*?)\];", source, re.S)
    if not match:
        raise ValueError(f"missing {name} in the diagnostic fixture")
    return bytes(int(value, 16) for value in re.findall(r"0x[\da-fA-F]+", match[1]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("port", help="Linux USB port path, such as 3-1")
    args = parser.parse_args()
    if not re.fullmatch(r"\d+-\d+(?:\.\d+)*", args.port):
        parser.error("expected a Linux USB port path")
    device = Path("/sys/bus/usb/devices") / args.port
    try:
        identity = tuple((device / name).read_text().strip()
                         for name in ("idVendor", "idProduct", "product"))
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

        with tempfile.TemporaryDirectory() as scratch:
            image = Path(scratch) / "fixture.dfu.bin"
            for data, final_status in (
                (valid, "DFU state(2) = dfuIDLE, status(0)"),
                (tampered, "DFU state(10) = dfuERROR, status(2)"),
                (valid, "DFU state(2) = dfuIDLE, status(0)"),
            ):
                image.write_bytes(data)
                subprocess.run(
                    ["dfu-suffix", "-a", str(image), "-v", "308f", "-p", "0012"],
                    check=True, stdout=subprocess.DEVNULL, timeout=5,
                )
                transfer = subprocess.run(
                    ["dfu-util", "-d", "308f:0012", "-p", args.port, "-a", "0", "-D", str(image)],
                    capture_output=True, text=True, timeout=10,
                )
                _, separator, final_response = transfer.stdout.partition("Download done.")
                if not separator or final_status not in final_response:
                    raise ValueError(f"unexpected DFU result:\n{transfer.stdout}\n{transfer.stderr}")
        print("Signed image accepted, changed payload rejected, signed retry accepted.")
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"DFU qualification failed: {error}\n")


if __name__ == "__main__":
    main()
