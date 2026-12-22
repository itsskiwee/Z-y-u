import hashlib
from pathlib import Path
import runpy
import tempfile
import unittest

SBOM = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/native-sbom.py"))


class NativeSbomTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.image = self.root / "native.iso"
        self.image.write_bytes(b"release image")
        self.lock = self.root / "Cargo.lock"
        self.lock.write_text('''version = 4
[[package]]
name = "kernel"
version = "1.0.0"
dependencies = ["dep 1.0.0"]
[[package]]
name = "dep"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "''' + "a" * 64 + '"\n', encoding="utf-8")

    def test_inventory_is_deterministic_and_bound_to_image(self):
        first = SBOM["inventory"]([self.lock], self.image, 7)
        self.assertEqual(first, SBOM["inventory"]([self.lock], self.image, 7))
        self.assertEqual(first["metadata"]["component"]["hashes"][0]["content"],
                         hashlib.sha256(b"release image").hexdigest())
        self.assertEqual(len(first["components"]), 2)
        refs = {c["bom-ref"] for c in first["components"]}
        refs.add(first["metadata"]["component"]["bom-ref"])
        for edge in first["dependencies"]:
            self.assertIn(edge["ref"], refs)
            self.assertTrue(set(edge["dependsOn"]) <= refs)
        self.image.write_bytes(b"different image")
        self.assertNotEqual(first["metadata"]["component"]["bom-ref"],
                            SBOM["inventory"]([self.lock], self.image, 7)["metadata"]["component"]["bom-ref"])

    def test_missing_dependency_and_invalid_version_fail_closed(self):
        self.lock.write_text('version = 4\n[[package]]\nname = "kernel"\nversion = "1"\ndependencies = ["missing"]\n')
        with self.assertRaises(ValueError):
            SBOM["inventory"]([self.lock], self.image, 1)
        with self.assertRaises(ValueError):
            SBOM["inventory"]([self.lock], self.image, 0)


if __name__ == "__main__":
    unittest.main()
