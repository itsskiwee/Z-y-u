"""Generate the small, deterministic GGUF used by native tensor tests."""
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]


def string(value):
    data = value.encode()
    return struct.pack("<Q", len(data)) + data


def fixture():
    data = bytearray(b"GGUF" + struct.pack("<IQQ", 3, 1, 2))
    data += string("general.alignment") + struct.pack("<II", 4, 32)
    data += string("test.tokens") + struct.pack("<IIQ", 9, 8, 2) + string("one") + string("two")
    data += string("test.weight") + struct.pack("<IQQIQ", 2, 32, 2, 2, 0)
    data += bytes((-len(data)) % 32)
    data += struct.pack("<H", 0x3c00) + bytes([0xa9] * 16)
    data += struct.pack("<H", 0x3800) + bytes([0xc6] * 16)
    return data


if __name__ == "__main__":
    path = ROOT / "tests/fixtures/native-q4.gguf"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(fixture())
