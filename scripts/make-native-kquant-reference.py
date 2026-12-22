"""Reproduce K-quant test vectors using pinned upstream GGML dequantizers.

Requires network access and a C compiler. Normal tests use the checked-in data.
"""
import argparse
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
COMMIT = "1b7fc2e968acd728a254926a97e673ce375e0942"
URL = f"https://raw.githubusercontent.com/ggml-org/ggml/{COMMIT}/src/ggml-quants.c"
FIXTURE = ROOT / "tests/fixtures/native-kquant-reference.bin"


def function(source, signature):
    start = source.index(signature)
    opening = source.index("{", start)
    depth = 1
    for pos in range(opening + 1, len(source)):
        depth += (source[pos] == "{") - (source[pos] == "}")
        if depth == 0:
            return source[start:pos + 1]
    raise ValueError("Unterminated upstream function")


def generate(source, compiler):
    header = r'''
#include <stdint.h>
#include <stdio.h>
#include <assert.h>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif
#define QK_K 256
#define GGML_RESTRICT restrict
typedef uint16_t ggml_half;
typedef struct { ggml_half d, dmin; uint8_t scales[12], qs[128]; } block_q4_K;
typedef struct { ggml_half d, dmin; uint8_t scales[12], qh[32], qs[128]; } block_q5_K;
typedef struct { uint8_t ql[128], qh[64]; int8_t scales[16]; ggml_half d; } block_q6_K;
static float half_reference(ggml_half h) {
    unsigned sign = h >> 15, exp = (h >> 10) & 31, mant = h & 1023;
    float value = 1.0f + (float)mant / 1024.0f;
    while (exp > 15) { value *= 2.0f; --exp; }
    while (exp < 15) { value *= 0.5f; ++exp; }
    return sign ? -value : value;
}
#define GGML_FP16_TO_FP32 half_reference
'''
    functions = [function(source, "static inline void get_scale_min_k4(")]
    functions += [function(source, f"void dequantize_row_q{n}_K(") for n in (4, 5, 6)]
    main = r'''
int main(void) {
#ifdef _WIN32
    _setmode(_fileno(stdin), _O_BINARY); _setmode(_fileno(stdout), _O_BINARY);
#endif
    int kind = getchar();
    union { block_q4_K q4; block_q5_K q5; block_q6_K q6; } block;
    size_t size = kind == 4 ? sizeof(block.q4) : kind == 5 ? sizeof(block.q5) : sizeof(block.q6);
    float result[256];
    if (fread(&block, 1, size, stdin) != size) return 1;
    if (kind == 4) dequantize_row_q4_K(&block.q4, result, 256);
    else if (kind == 5) dequantize_row_q5_K(&block.q5, result, 256);
    else if (kind == 6) dequantize_row_q6_K(&block.q6, result, 256);
    else return 2;
    return fwrite(result, sizeof(float), 256, stdout) == 256 ? 0 : 3;
}
'''
    with tempfile.TemporaryDirectory(prefix="zi-kquant-") as temporary:
        folder = Path(temporary)
        cfile, executable = folder / "reference.c", folder / ("reference.exe" if os.name == "nt" else "reference")
        cfile.write_text(header + "\n".join(functions) + main, encoding="utf-8")
        subprocess.run([compiler, "-std=c11", "-O2", str(cfile), "-o", str(executable)], check=True)
        output = bytearray()
        for kind, size in ((4, 144), (5, 176), (6, 210)):
            for sample in range(2):
                block = bytearray(((i * 73 + i * i * 19 + sample * 29) ^ (i >> 2)) & 255
                                  for i in range(size))
                if kind == 6:
                    struct.pack_into("<H", block, 208, (0x3c00, 0xb800)[sample])
                else:
                    struct.pack_into("<HH", block, 0, (0x3c00, 0x3800)[sample], (0x3800, 0x3400)[sample])
                result = subprocess.run([str(executable)], input=bytes([kind]) + block,
                                        capture_output=True, check=True).stdout
                if len(result) != 256 * 4:
                    raise ValueError("Unexpected reference output")
                output.extend(block)
                output.extend(result)
        return bytes(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--compiler", default="gcc")
    parser.add_argument("--source", type=Path, help="local copy of the pinned ggml-quants.c")
    args = parser.parse_args()
    source = args.source.read_text(encoding="utf-8") if args.source else urllib.request.urlopen(URL).read().decode()
    result = generate(source, args.compiler)
    if args.check:
        if FIXTURE.read_bytes() != result:
            raise SystemExit("K-quant fixture differs")
        print("K-quant reference fixture matches")
    else:
        with FIXTURE.open("xb") as output:
            output.write(result)
        print(f"Wrote {FIXTURE}")


if __name__ == "__main__":
    main()
