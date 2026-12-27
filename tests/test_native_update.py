import os
from pathlib import Path
import runpy
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
UPDATE = runpy.run_path(str(ROOT / "scripts/native-update.py"))
ARTIFACT = UPDATE["ARTIFACT"]


def iso_fixture(version):
    # Minimal descriptors for updater validation. Boot integration uses a real ISO.
    block = 2048
    image = bytearray(26 * block)
    image[16 * block:16 * block + 7] = b"\x01CD001\x01"
    image[16 * block + 40:16 * block + 72] = b"ZIYOU".ljust(32, b" ")
    struct.pack_into("<I", image, 16 * block + 80, 26)
    image[17 * block:17 * block + 7] = b"\x00CD001\x01"
    image[17 * block + 7:17 * block + 7 + 23] = b"EL TORITO SPECIFICATION"
    struct.pack_into("<I", image, 17 * block + 71, 22)
    image[18 * block:18 * block + 7] = b"\xffCD001\x01"
    catalog = 22 * block
    image[catalog:catalog + 2] = b"\x01\xef"
    image[catalog + 30:catalog + 32] = b"\x55\xaa"
    checksum = -sum(struct.unpack_from("<16H", image, catalog)) & 0xffff
    struct.pack_into("<H", image, catalog + 28, checksum)
    image[catalog + 32] = 0x88
    struct.pack_into("<I", image, catalog + 40, 24)
    image[-1] = version
    return image


@unittest.skipUnless(shutil.which(os.environ.get("OPENSSL", "openssl")), "OpenSSL is required")
class NativeUpdateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.base = Path(cls.temp.name)
        if os.name == "nt":
            UPDATE["windows_acl"](cls.base, restrict=True)
        cls.private = cls.base / "signing.pem"
        ARTIFACT["keygen"](cls.private)
        cls.releases = {}
        for version in (1, 2, 3):
            image = cls.base / f"source-{version}.iso"
            manifest = cls.base / f"source-{version}.manifest"
            public = cls.base / "public.bin"
            image.write_bytes(iso_fixture(version))
            ARTIFACT["sign"](image, cls.private, "update", version, manifest, public)
            cls.releases[version] = image, manifest
        cls.key = UPDATE["trusted_key"](public)

    @classmethod
    def tearDownClass(cls):
        cls.temp.cleanup()

    def setUp(self):
        self.store = Path(tempfile.mkdtemp(dir=self.base)) / "store"
        UPDATE["initialize"](self.store, self.key)

    def install(self, version):
        return UPDATE["install"](self.store, self.key, *self.releases[version])

    def test_rejects_store_writable_by_other_users(self):
        if os.name == "nt":
            subprocess.run(["icacls.exe", str(self.store), "/grant", "*S-1-1-0:(M)"],
                           check=True, capture_output=True)
        else:
            self.store.chmod(0o777)
        with self.assertRaisesRegex(ValueError, "Unsafe update store permissions"):
            UPDATE["status"](self.store, self.key)

    def test_rejects_unprotected_trust_anchor(self):
        key = self.store.parent / "untrusted-public.bin"
        key.write_bytes(self.key)
        if os.name == "nt":
            subprocess.run(["icacls.exe", str(key), "/grant", "*S-1-1-0:(M)"],
                           check=True, capture_output=True)
        else:
            key.chmod(0o666)
        with self.assertRaisesRegex(ValueError, "Unsafe update store permissions"):
            UPDATE["trusted_key"](key)

    def test_confirm_rollback_and_downgrade_protection(self):
        self.assertEqual(self.install(1), 1)
        with self.assertRaises(ValueError):
            UPDATE["change_selection"](self.store, self.key, confirm=2)
        UPDATE["change_selection"](self.store, self.key, confirm=1)
        self.install(2)
        self.assertEqual(UPDATE["change_selection"](self.store, self.key, rollback=True), 1)
        state = UPDATE["status"](self.store, self.key)
        self.assertEqual((state["active"], state["highest"], state["pending"]), (1, 2, False))
        with self.assertRaises(ValueError):
            self.install(2)
        self.assertEqual(self.install(3), 3)

    def test_tampered_image_manifest_and_key_are_rejected(self):
        image, manifest = self.releases[1]
        damaged = self.store.parent / "damaged.iso"
        damaged.write_bytes(image.read_bytes() + b"tampered")
        with self.assertRaises(ValueError):
            UPDATE["install"](self.store, self.key, damaged, manifest)
        damaged.write_bytes(manifest.read_bytes()[:-1] + bytes([manifest.read_bytes()[-1] ^ 1]))
        with self.assertRaises(subprocess.CalledProcessError):
            UPDATE["install"](self.store, self.key, image, damaged)
        with self.assertRaises(ValueError):
            UPDATE["status"](self.store, bytes(32))
        self.assertIsNone(UPDATE["status"](self.store, self.key)["active"])

    def test_signed_non_iso_is_rejected(self):
        payload = self.store.parent / "not-an-iso"
        manifest = self.store.parent / "wrong.manifest"
        payload.write_bytes(b"signed but invalid")
        ARTIFACT["sign"](payload, self.private, "update", 4, manifest, self.store.parent / "public")
        with self.assertRaises(ValueError):
            UPDATE["install"](self.store, self.key, payload, manifest)

    def test_failed_publish_preserves_previous_selection_and_allows_retry(self):
        self.install(1)
        UPDATE["change_selection"](self.store, self.key, confirm=1)
        replace = os.replace

        def interrupted(source, destination):
            if Path(destination) == self.store / "state.json":
                raise OSError("simulated power loss before selection")
            replace(source, destination)

        with patch.object(os, "replace", side_effect=interrupted):
            with self.assertRaises(OSError):
                self.install(2)
        state = UPDATE["status"](self.store, self.key)
        self.assertEqual((state["active"], state["highest"]), (1, 1))
        self.assertEqual(self.install(2), 2)

    def test_pending_release_never_becomes_fallback(self):
        self.install(1)
        with self.assertRaises(ValueError):
            UPDATE["change_selection"](self.store, self.key, rollback=True)
        self.install(2)
        self.assertIsNone(UPDATE["status"](self.store, self.key)["previous"])
        UPDATE["change_selection"](self.store, self.key, confirm=2)
        self.install(3)
        fallback = self.store / "releases" / "2.iso"
        fallback.write_bytes(b"corrupt")
        with self.assertRaises(ValueError):
            UPDATE["change_selection"](self.store, self.key, rollback=True)

    def test_cli_reports_verified_image(self):
        common = [sys.executable, str(ROOT / "scripts/native-update.py"), "--root", str(self.store),
                  "--trusted-key", str(self.base / "public.bin")]
        image, manifest = self.releases[1]
        subprocess.run([*common, "install", str(image), str(manifest)], check=True, capture_output=True)
        result = subprocess.run([*common, "status"], check=True, capture_output=True, text=True)
        self.assertIn(str(self.store / "releases" / "1.iso").replace("\\", "\\\\"), result.stdout)


if __name__ == "__main__":
    unittest.main()
