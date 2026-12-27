"""Check release packaging rules and signing-key protection."""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
native = runpy.run_path(str(ROOT / "scripts/package-native.py"))
signing = runpy.run_path(str(ROOT / "scripts/sign-artifact.py"))
from release_archive import package

KERNEL = b"ZIYOU native: x86-64 kernel entered"


def record(image, *features):
    return {"sha256": hashlib.sha256(image).hexdigest(), "kernel_features": list(features),
            "profile": "public-preview", "application": "desktop"}


class Packaging(unittest.TestCase):
    def refuse(self, image, build, text):
        with self.assertRaisesRegex(ValueError, text):
            native["check"](image, build)

    def test_native_image_rules(self):
        native["check"](KERNEL, record(KERNEL, "desktop"))
        self.refuse(KERNEL, record(b"other"), "different image")
        self.refuse(KERNEL, {}, "different image")
        self.refuse(b"empty", record(b"empty"), "cannot inspect")
        bad = record(KERNEL, "desktop")
        bad["application"] = "custom"
        self.refuse(KERNEL, bad, "public-preview")
        bad = record(KERNEL, "desktop")
        bad["profile"] = "development"
        self.refuse(KERNEL, bad, "public-preview")
        self.refuse(KERNEL, record(KERNEL, "desktop", "network"), "public-preview")
        for feature in ("authenticated", "sealed-accounts", "recovery", "crash-test", "canary-test"):
            self.refuse(KERNEL, record(KERNEL, "desktop", feature), feature)
        for marker in native["MARKERS"]:
            image = KERNEL + marker
            self.refuse(image, record(image), "contains")

    @unittest.skipUnless(shutil.which("openssl"), "requires OpenSSL")
    def test_signature_is_detached_and_never_stale(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            key, output = folder / "key.pem", folder / "image.zip"
            manifest, public = folder / "image.zip.manifest", folder / "image.zip.pub"
            signing["keygen"](key)
            package(output, [("image", b"one")], argparse.Namespace(key=key, version=2))
            self.assertEqual(signing["verify"](output, manifest, public, "package", 2), 2)
            previous = [path.read_bytes() for path in (output, manifest, public)]
            with self.assertRaises(subprocess.CalledProcessError):
                package(output, [("image", b"two")],
                        argparse.Namespace(key=folder / "missing-key", version=3))
            self.assertEqual([path.read_bytes() for path in (output, manifest, public)], previous)
            output.write_bytes(output.read_bytes() + b"x")
            with self.assertRaises(ValueError):
                signing["verify"](output, manifest, public, "package", 2)
            package(output, [("image", b"two")], argparse.Namespace(key=None, version=None, development=True))
            self.assertFalse(manifest.exists() or public.exists())
            with self.assertRaisesRegex(ValueError, "explicit development"):
                package(output, [("image", b"three")], argparse.Namespace(key=None, version=None))


@unittest.skipUnless(shutil.which("openssl"), "requires OpenSSL")
class SigningKey(unittest.TestCase):
    def test_only_the_owner_can_read_a_key(self):
        with tempfile.TemporaryDirectory() as temp:
            key = Path(temp) / "key.pem"
            signing["keygen"](key)
            self.assertIn(b"PRIVATE KEY", key.read_bytes())
            if os.name != "nt":
                self.assertEqual(key.stat().st_mode & 0o777, 0o600)
                return
            acl = Path(temp) / "acl"
            subprocess.run(["icacls", str(key), "/save", str(acl)], check=True, stdout=subprocess.DEVNULL)
            sddl = acl.read_text(encoding="utf-16-le").splitlines()[1]
            # Protected from inheritance, with entries for the user and SYSTEM only.
            self.assertTrue(sddl.startswith("D:P"), sddl)
            self.assertEqual(sddl.count("("), 2, sddl)
            for group in (";AU)", ";BU)", ";WD)"):
                self.assertNotIn(group, sddl)


if __name__ == "__main__":
    unittest.main()
