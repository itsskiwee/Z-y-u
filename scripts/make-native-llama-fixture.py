"""Build a tiny deterministic dense Llama GGUF and independent reference logits."""
import argparse
import math
from pathlib import Path
import struct

ROOT = Path(__file__).resolve().parents[1]
DEST = ROOT / "tests/fixtures/native-llama.gguf"
D, F, HEADS, KV_HEADS, LAYERS, VOCAB, CONTEXT = 4, 6, 2, 1, 2, 5, 4
EPS, BASE = 1e-5, 10000.0


def u32(x):
    return struct.pack("<I", x)


def u64(x):
    return struct.pack("<Q", x)


def string(s):
    b = s.encode()
    return u64(len(b)) + b


def weights(rows, cols, seed):
    return [[((r * 7 + c * 3 + seed * 5 + r * c * 2) % 19 - 9) / 16
             for c in range(cols)] for r in range(rows)]


def make():
    tensors = {"token_embd.weight": weights(VOCAB, D, 1),
               "output_norm.weight": [1.0, 1.0625, 0.9375, 1.0],
               "output.weight": weights(VOCAB, D, 2)}
    for i in range(LAYERS):
        prefix = f"blk.{i}."
        for name, shape, seed in (
            ("attn_q", (D, D), 3), ("attn_k", (D // HEADS * KV_HEADS, D), 4),
            ("attn_v", (D // HEADS * KV_HEADS, D), 5), ("attn_output", (D, D), 6),
            ("ffn_gate", (F, D), 7), ("ffn_up", (F, D), 8), ("ffn_down", (D, F), 9),
        ):
            tensors[prefix + name + ".weight"] = weights(*shape, seed + i * 11)
        for name in ("attn_norm", "ffn_norm"):
            tensors[prefix + name + ".weight"] = [1.0] * D
    meta = [("general.architecture", 8, string("llama"))]
    for key, value in (("embedding_length", D), ("feed_forward_length", F),
                       ("block_count", LAYERS), ("attention.head_count", HEADS),
                       ("attention.head_count_kv", KV_HEADS), ("context_length", CONTEXT),
                       ("rope.dimension_count", D // HEADS)):
        meta.append(("llama." + key, 4, u32(value)))
    for key, value in (("attention.layer_norm_rms_epsilon", EPS), ("rope.freq_base", BASE)):
        meta.append(("llama." + key, 6, struct.pack("<f", value)))
    meta.extend([
        ("tokenizer.ggml.model", 8, string("llama")),
        ("tokenizer.ggml.scores", 9, u32(6) + u64(5) + struct.pack("<5f", -4, -3, -3, 1, 2)),
        ("tokenizer.ggml.tokens", 9, u32(8) + u64(5) + b"".join(map(string, ["▁", "a", "b", "▁a", "ab"]))),
        ("tokenizer.ggml.token_type", 9, u32(5) + u64(5) + u32(1) * 5),
        ("tokenizer.ggml.bos_token_id", 4, u32(1)),
    ])
    header = b"GGUF" + u32(3) + u64(len(tensors)) + u64(len(meta))
    for key, ty, value in meta:
        header += string(key) + u32(ty) + value
    data = bytearray()
    for name, tensor in tensors.items():
        while len(data) % 32:
            data.append(0)
        offset = len(data)
        if isinstance(tensor[0], list):
            dims = [len(tensor[0]), len(tensor)]
            flat = [v for row in tensor for v in row]
        else:
            dims, flat = [len(tensor)], tensor
        header += string(name) + u32(len(dims)) + b"".join(u64(d) for d in dims) + u32(0) + u64(offset)
        data.extend(struct.pack("<" + "f" * len(flat), *flat))
    header += bytes((-len(header)) % 32)
    return header + data, tensors


def reference(tensors, tokens):
    def mv(matrix, vector):
        return [sum(a * b for a, b in zip(row, vector)) for row in matrix]

    def rms(x, w):
        scale = 1 / math.sqrt(sum(v * v for v in x) / len(x) + EPS)
        return [v * scale * weight for v, weight in zip(x, w)]

    def rope(x, pos):
        out = x[:]
        width = D // HEADS
        for start in range(0, len(x), width):
            for j in range(0, width, 2):
                angle = pos * BASE ** (-j / width)
                a, b = x[start + j:start + j + 2]
                out[start + j] = a * math.cos(angle) - b * math.sin(angle)
                out[start + j + 1] = a * math.sin(angle) + b * math.cos(angle)
        return out

    cache = [[] for _ in range(LAYERS)]
    outputs = []
    for pos, token in enumerate(tokens):
        x = tensors["token_embd.weight"][token][:]
        for i in range(LAYERS):
            def weight(name):
                return tensors[f"blk.{i}.{name}.weight"]
            norm = rms(x, weight("attn_norm"))
            q = rope(mv(weight("attn_q"), norm), pos)
            k = rope(mv(weight("attn_k"), norm), pos)
            v = mv(weight("attn_v"), norm)
            cache[i].append((k, v))
            width = D // HEADS
            attention = []
            for h in range(HEADS):
                group = h // (HEADS // KV_HEADS)
                scores = [sum(q[h * width + j] * key[group * width + j] for j in range(width))
                          / math.sqrt(width) for key, _ in cache[i]]
                exps = [math.exp(s - max(scores)) for s in scores]
                attention.extend(sum(e * val[group * width + j] for e, (_, val) in zip(exps, cache[i]))
                                 / sum(exps) for j in range(width))
            proj = mv(weight("attn_output"), attention)
            x = [a + b for a, b in zip(x, proj)]
            norm = rms(x, weight("ffn_norm"))
            gate, up = mv(weight("ffn_gate"), norm), mv(weight("ffn_up"), norm)
            ff = [g / (1 + math.exp(-g)) * u for g, u in zip(gate, up)]
            x = [a + b for a, b in zip(x, mv(weight("ffn_down"), ff))]
        outputs.append(mv(tensors["output.weight"], rms(x, tensors["output_norm.weight"])))
    return outputs


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    image, tensors = make()
    if args.check:
        if DEST.read_bytes() != image:
            raise SystemExit("GGUF fixture differs")
    else:
        DEST.write_bytes(image)
    print("Reference logits:", reference(tensors, [1, 3, 2]))
