#!/usr/bin/env python3
"""Measure SWD reset to Kira application USB enumeration."""

import argparse
import errno
from pathlib import Path
import statistics
import subprocess
import time


def read_attribute(device, name):
    try:
        return (device / name).read_text().strip()
    except OSError as error:
        if error.errno not in (errno.ENOENT, errno.ENODEV):
            raise
        return None


def measure(device, probe, product):
    previous = read_attribute(device, "devnum")
    start = time.monotonic()
    with subprocess.Popen([
        "probe-rs", "reset", "--chip", "ATSAM4S8B", "--protocol", "swd", "--probe", probe,
    ]) as reset:
        while time.monotonic() - start < 30:
            if reset.poll() not in (None, 0):
                raise ValueError("SWD reset failed")
            number = read_attribute(device, "devnum")
            if number not in (None, previous) and read_attribute(device, "product") == product:
                return time.monotonic() - start
            time.sleep(0.01)
        reset.kill()
    raise ValueError(f"timed out waiting for {product!r}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("device", type=Path, help="/sys/bus/usb/devices/<Kira port>")
    parser.add_argument("--probe", required=True, help="probe-rs selector VID:PID:SERIAL")
    parser.add_argument("--product", required=True, help="USB product string from the signed application")
    args = parser.parse_args()
    try:
        ids = tuple(read_attribute(args.device, name) for name in ("idVendor", "idProduct"))
        if ids not in (("308f", "0012"), ("308f", "0013")):
            raise ValueError("select the attached Kira application or its signed loader")
        samples = [measure(args.device, args.probe, args.product) for _ in range(3)]
        print("Reset-to-USB samples:", ", ".join(f"{sample:.3f} s" for sample in samples))
        print(f"Median: {statistics.median(samples):.3f} s")
    except (OSError, ValueError) as error:
        parser.exit(1, f"Kira timing failed: {error}\n")


if __name__ == "__main__":
    main()
