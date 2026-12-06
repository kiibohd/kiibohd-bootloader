#!/usr/bin/env python3
"""Build a Kiibohd signed update from a raw application binary and a P-256 PEM key."""

import argparse
from hashlib import sha256
from pathlib import Path
import struct
import subprocess

# DER OBJECT IDENTIFIER for prime256v1 in an OpenSSL SubjectPublicKeyInfo.
P256_OID = bytes.fromhex("06082a8648ce3d030107")


def raw_p256_signature(der):
    if len(der) < 8 or der[0] != 0x30 or der[1] != len(der) - 2:
        raise ValueError("invalid ECDSA signature sequence")
    offset = 2
    scalars = []
    for _ in range(2):
        if offset + 2 > len(der) or der[offset] != 0x02:
            raise ValueError("missing ECDSA scalar")
        length = der[offset + 1]
        scalar = der[offset + 2:offset + 2 + length]
        if len(scalar) != length or not scalar or scalar[0] & 0x80:
            raise ValueError("invalid ECDSA scalar")
        value = int.from_bytes(scalar, "big")
        if value == 0 or value.bit_length() > 256:
            raise ValueError("ECDSA scalar does not fit P-256")
        scalars.append(value.to_bytes(32, "big"))
        offset += 2 + length
    if offset != len(der):
        raise ValueError("trailing bytes after ECDSA signature")
    return b"".join(scalars)


def signed_update(image, pem, target, version, address):
    if len(image) < 8:
        raise ValueError("application is shorter than its vector table")
    public_key = subprocess.check_output(
        ["openssl", "pkey", "-in", str(pem), "-pubout", "-outform", "DER"]
    )
    if P256_OID not in public_key[:32]:
        raise ValueError("signing key must use P-256 (prime256v1)")
    body = (
        b"KIIBLD01"
        + struct.pack("<IIII", target, version, address, len(image))
        + sha256(image).digest()
    )
    der = subprocess.check_output(["openssl", "dgst", "-sha256", "-sign", str(pem)], input=body)
    return body + raw_p256_signature(der) + image


def u32(value):
    parsed = int(value, 0)
    if not 0 <= parsed <= 0xFFFFFFFF:
        raise argparse.ArgumentTypeError("expected a 32-bit unsigned integer")
    return parsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--key", required=True, type=Path)
    parser.add_argument("--target", required=True, type=u32)
    parser.add_argument("--version", required=True, type=u32)
    parser.add_argument("--address", required=True, type=u32)
    parser.add_argument("application", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    try:
        result = signed_update(
            args.application.read_bytes(), args.key, args.target, args.version, args.address
        )
        with args.output.open("xb") as output:
            output.write(result)
    except (OSError, ValueError, struct.error, subprocess.CalledProcessError) as error:
        parser.exit(1, f"Signing failed: {error}\n")


if __name__ == "__main__":
    main()
