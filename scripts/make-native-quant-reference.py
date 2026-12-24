"""Generate additional GGML quantization vectors from pinned upstream C code."""
import argparse
import os
from pathlib import Path
import runpy
import struct
import subprocess
import tempfile
import urllib.request

base = runpy.run_path(str(Path(__file__).with_name("make-native-kquant-reference.py")))
ROOT = Path(__file__).resolve().parents[1]
DEST = ROOT / "tests/fixtures/native-quant-reference.bin"
CASES = (("q4_1", 20, 32), ("q5_0", 22, 32), ("q5_1", 24, 32),
         ("q2_K", 84, 256), ("q3_K", 110, 256))


def generate(source, compiler):
    header = r'''
#include <stdint.h>
#include <stdio.h>
#include <assert.h>
#include <string.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif
#define QK4_1 32
#define QK5_0 32
#define QK5_1 32
#define QK_K 256
#define GGML_RESTRICT restrict
typedef uint16_t ggml_half;
typedef struct { ggml_half d, m; uint8_t qs[16]; } block_q4_1;
typedef struct { ggml_half d; uint8_t qh[4], qs[16]; } block_q5_0;
typedef struct { ggml_half d, m; uint8_t qh[4], qs[16]; } block_q5_1;
typedef struct { uint8_t scales[16], qs[64]; ggml_half d, dmin; } block_q2_K;
typedef struct { uint8_t hmask[32], qs[64], scales[12]; ggml_half d; } block_q3_K;
'''
    header += r'''
static float half_reference(ggml_half h) {
    unsigned sign = h >> 15, exp = (h >> 10) & 31, mant = h & 1023;
    float value = 1.0f + (float)mant / 1024.0f;
    while (exp > 15) { value *= 2.0f; --exp; }
    while (exp < 15) { value *= 0.5f; ++exp; }
    return sign ? -value : value;
}
#define GGML_FP16_TO_FP32 half_reference
'''
    functions = [base["function"](source, f"void dequantize_row_{name}(") for name, _, _ in CASES]
    dispatch = "\n".join(
        f"case {i}: dequantize_row_{name}((const block_{name} *)block, out, {count}); break;"
        for i, (name, _, count) in enumerate(CASES))
    main = r'''
int main(void) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY); _setmode(_fileno(stdout), _O_BINARY);
#endif
    _Alignas(4) unsigned char block[128]; float out[256];
    int kind = getchar();
    if (fread(block, 1, sizeof(block), stdin) == 0) return 1;
    switch (kind) {
''' + dispatch + r'''
    default: return 2;
    }
    int n = kind < 3 ? 32 : 256;
    return fwrite(out, sizeof(float), n, stdout) == (size_t)n ? 0 : 3;
}
'''
    with tempfile.TemporaryDirectory(prefix="zi-quant-") as temp:
        folder = Path(temp)
        cfile = folder / "reference.c"
        exe = folder / ("reference.exe" if os.name == "nt" else "reference")
        cfile.write_text(header + "\n".join(functions) + main, encoding="utf-8")
        subprocess.run([compiler, "-std=c11", "-O2", str(cfile), "-o", str(exe)], check=True)
        result = bytearray()
        for index, (_, size, count) in enumerate(CASES):
            for sample in range(2):
                block = bytearray(((i * 73 + i * i * 19 + sample * 29) ^ (i >> 2)) & 255
                                  for i in range(size))
                if index < 3:
                    struct.pack_into("<H", block, 0, (0x3c00, 0xb800)[sample])
                    if index != 1:
                        struct.pack_into("<H", block, 2, (0x3800, 0x3400)[sample])
                else:
                    struct.pack_into("<H", block, size - (4 if index == 3 else 2), (0x3c00, 0x3800)[sample])
                    if index == 3:
                        struct.pack_into("<H", block, size - 2, (0x3800, 0x3400)[sample])
                output = subprocess.run([str(exe)], input=bytes([index]) + block,
                                        capture_output=True, check=True).stdout
                if len(output) != count * 4:
                    raise ValueError("Unexpected reference length")
                result.extend(block)
                result.extend(output)
        return bytes(result)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--compiler", default="gcc")
    parser.add_argument("--source", type=Path)
    args = parser.parse_args()
    source = args.source.read_text(encoding="utf-8") if args.source else urllib.request.urlopen(base["URL"]).read().decode()
    result = generate(source, args.compiler)
    if args.check:
        if DEST.read_bytes() != result:
            raise SystemExit("Quantization reference differs")
        print("Quantization reference matches")
    else:
        with DEST.open("xb") as out:
            out.write(result)
        print(f"Wrote {DEST}")


if __name__ == "__main__":
    main()
