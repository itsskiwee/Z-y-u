"""Build the desktop's CP437 bitmap from the bundled OFL-licensed BDF."""
import argparse
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / "vendor/terminus/ter-u16n.bdf"
OUTPUT = ROOT / "crates/desktop/src/font8x16.bin"


def build():
    glyphs = {}
    for block in SOURCE.read_text(encoding="ascii").split("STARTCHAR ")[1:]:
        code = int(re.search(r"^ENCODING (\d+)$", block, re.MULTILINE)[1])
        if "BBX 8 16 0 -4" not in block:
            raise ValueError(f"Unexpected glyph bounds for {code}")
        rows = block.split("BITMAP\n", 1)[1].split("ENDCHAR", 1)[0].splitlines()
        if len(rows) != 16:
            raise ValueError(f"Unexpected glyph height for {code}")
        glyphs[code] = bytes(int(row, 16) for row in rows)
    result = bytearray()
    for byte in range(256):
        code = ord(bytes([byte]).decode("cp437"))
        result.extend(bytes(16) if byte < 32 or byte == 127 else glyphs.get(code, glyphs[ord("?")]))
    return bytes(result)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    font = build()
    if args.check:
        if OUTPUT.read_bytes() != font:
            raise SystemExit("Desktop font differs from the bundled source")
    else:
        OUTPUT.write_bytes(font)
