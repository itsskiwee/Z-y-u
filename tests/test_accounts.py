"""Check account vault provisioning and output validation."""
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
ACCOUNTS = runpy.run_path(str(ROOT / "scripts/accounts.py"))


class AccountVaultTests(unittest.TestCase):
    def test_seal_keeps_passphrase_out_of_arguments_and_never_overwrites(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            database, output = folder / "accounts.bin", folder / "accounts.sealed"
            database.write_bytes(b"ZIYACCT1" + struct.pack("<I", 1) +
                struct.pack("<IIII32s16s32s", 0, 0, 1, 600_000, b"root", b"s" * 16, b"h" * 32))
            sealed = b"ZIYSEAL1" + b"s" * 16 + b"n" * 24 + b"c" * 108 + b"t" * 16
            password = "test vault passphrase"
            with (patch("getpass.getpass", return_value=password), patch("subprocess.run") as run,
                  patch.dict(ACCOUNTS["seal_database"].__globals__, {"protect": lambda _: None})):
                run.return_value = subprocess.CompletedProcess([], 0, stdout=sealed)
                ACCOUNTS["seal_database"](database, output)
                self.assertEqual(output.read_bytes(), sealed)
                self.assertNotIn(password, run.call_args.args[0])
                self.assertIn(password.encode(), run.call_args.kwargs["input"])
                with self.assertRaises(FileExistsError):
                    ACCOUNTS["seal_database"](database, output)

    def test_rejects_invalid_vault(self):
        for blob in (b"", b"ZIYSEAL1" + bytes(156), b"ZIYACCT1" + b"x" * 156):
            with self.assertRaises(ValueError):
                ACCOUNTS["validate_sealed"](blob)


if __name__ == "__main__":
    unittest.main()
