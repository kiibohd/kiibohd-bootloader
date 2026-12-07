"""Host-side format checks and migration ordering for flash-kira.py."""

import argparse
import importlib.util
from hashlib import sha256
from pathlib import Path
import struct
import sys
import tempfile
import unittest
from unittest.mock import patch

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric import ec, utils

SPEC = importlib.util.spec_from_file_location("flash_kira", Path(__file__).with_name("flash-kira.py"))
flash = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = flash
SPEC.loader.exec_module(flash)


def image(address):
    return struct.pack("<II", 0x20020000, address + 9) + b"\x00" * 8


def signed(application, key):
    body = (flash.MAGIC + struct.pack("<IIII", flash.TARGET, 1, flash.APP_BASE, len(application))
            + sha256(application).digest())
    r, s = utils.decode_dss_signature(key.sign(body, ec.ECDSA(hashes.SHA256())))
    return body + r.to_bytes(32, "big") + s.to_bytes(32, "big") + application


class FlashKiraTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.directory = Path(temp.name)
        self.app = image(flash.APP_BASE)
        self.key = ec.generate_private_key(ec.SECP256R1())
        self.public_key = self.key.public_key().public_bytes(
            serialization.Encoding.X962, serialization.PublicFormat.UncompressedPoint)
        self.bundle = signed(self.app, self.key)
        self.loader = image(flash.FLASH_BASE) + b"Kira signed DFU" + self.public_key[1:]

    def file(self, name, data):
        path = self.directory / name
        path.write_bytes(data)
        return path

    def test_raw_and_signed_formats_share_the_application(self):
        self.assertEqual(flash.read_update(self.file("raw.bin", self.app)), ("factory", self.app))
        wrapped = flash.with_suffix(self.bundle)
        kind, update = flash.read_update(self.file("bundle.dfu", wrapped))
        self.assertEqual(kind, "signed")
        self.assertEqual(update[flash.MANIFEST_SIZE:], self.app)
        self.assertEqual(flash.split_suffix(wrapped), self.bundle)

    def test_modified_and_wrong_address_images_are_rejected(self):
        invalid = self.bundle[:-1] + b"z"
        with self.assertRaisesRegex(ValueError, "digest"):
            flash.read_update(self.file("tampered.bin", invalid))
        with self.assertRaisesRegex(ValueError, "reset vector"):
            flash.read_update(self.file("sram.bin", image(0x20000000)))
        wrapped = flash.with_suffix(self.app)
        with self.assertRaisesRegex(ValueError, "checksum"):
            flash.split_suffix(wrapped[:-1] + bytes([wrapped[-1] ^ 1]))

    def test_migration_requires_matching_signature(self):
        flash.check_loader(self.loader, self.public_key, self.bundle)
        wrong = signed(self.app, ec.generate_private_key(ec.SECP256R1()))
        with self.assertRaisesRegex(ValueError, "signed update does not match"):
            flash.check_loader(self.loader, self.public_key, wrong)

    def test_dfu_refuses_a_mismatched_loader(self):
        with patch.object(flash, "find_dfu", return_value=flash.DfuDevice("Kira", "factory", 0, "1-2")):
            with self.assertRaisesRegex(ValueError, "does not accept"):
                flash.require_dfu("signed")

    def test_wait_retries_transient_usb_descriptor_failure(self):
        rust = flash.DfuDevice("Kira signed DFU", "signed", 0, "1-2")
        with (patch.object(flash, "find_dfu", side_effect=[ValueError("no langid"), rust]),
              patch.object(flash.time, "sleep")):
            self.assertEqual(flash.wait_for_signed_dfu("1-2"), rust)

    def test_existing_journal_preserves_rollback_floor(self):
        body = struct.pack("<4sIIII", b"KJR1", 1, 0x52445901, 5, 5) + bytes(120)
        record = body + struct.pack("<I", flash.crc32(body))
        journal = (record.ljust(512, b"\xff") + bytes(4)).ljust(8192, b"\xff")
        flash.check_journal(journal, "signed", 5)
        with self.assertRaisesRegex(ValueError, "cannot accept"):
            flash.check_journal(journal, "signed", 4)
        with self.assertRaisesRegex(ValueError, "occupied"):
            flash.check_journal(journal, "factory", 5)

    def test_reflash_enters_dfu_and_waits_for_same_runtime_serial(self):
        update = self.file("signed.bin", self.bundle)
        rust = flash.DfuDevice("Kira signed DFU", "signed", 0, "1-2")
        actions = []
        with (patch.object(flash.shutil, "which", return_value="dfu-util"),
              patch.object(flash, "find_dfu", return_value=None),
              patch.object(flash, "enter_dfu", side_effect=lambda: (actions.append("entry") or "kira")),
              patch.object(flash, "wait_for_signed_dfu", return_value=rust),
              patch.object(flash, "download", side_effect=lambda *_: actions.append("download")),
              patch.object(flash, "reboot_signed", side_effect=lambda: actions.append("reboot")),
              patch.object(flash, "hidio_devices", side_effect=[
                  [{"serial_number": "different"}], [{"serial_number": "kira"}],
              ]) as runtime,
              patch.object(flash.time, "sleep")):
            flash.reflash(update)
        self.assertEqual(actions, ["entry", "download", "reboot"])
        self.assertEqual(runtime.call_count, 2)

    def test_migration_saves_backup_before_programming(self):
        factory = image(flash.FLASH_BASE) + "Kira".encode("utf-16-le")
        original = factory.ljust(flash.FLASH_SIZE, b"\xff")
        options = argparse.Namespace(
            image=self.file("signed.bin", self.bundle), bootloader=self.file("loader.bin", self.loader),
            public_key=self.file("key.sec1", self.public_key), probe="abcd:1234:serial",
            backup=self.directory / "backup.bin", backup_only=False)
        device = flash.DfuDevice("Kira", "factory", 0, "1-2")
        rust = flash.DfuDevice("Kira signed DFU", "signed", 0, "1-2")
        with (patch.object(flash, "find_dfu", return_value=device),
              patch.object(flash.shutil, "which", return_value="dfu-util"),
              patch.object(flash, "probe_flash", return_value=original),
              patch.object(flash, "wait_for_signed_dfu", return_value=rust),
              patch.object(flash, "download") as download,
              patch.object(flash, "run", side_effect=self.assert_backup(options.backup, original)) as run):
            flash.migrate(options)
        self.assertEqual(run.call_args_list[0].args[0][:2], ["probe-rs", "download"])
        self.assertEqual(run.call_args_list[1].args[0][:2], ["probe-rs", "reset"])
        download.assert_called_once_with(rust, self.bundle)

    def assert_backup(self, path, original):
        def check(_command):
            self.assertEqual(path.read_bytes(), original)
        return check


if __name__ == "__main__":
    unittest.main()
