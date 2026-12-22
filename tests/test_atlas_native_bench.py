import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("atlas_native_bench", ROOT / "scripts/atlas_native_bench.py")
atlas = importlib.util.module_from_spec(spec)
spec.loader.exec_module(atlas)


class AtlasNativeBenchTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name)
        self.data = {
            "schema": 1,
            "environment": {**{k: "same" for k in atlas.CONDITIONS}, "image_sha256": "new"},
            "results": [{"schema": 1, "model": "fixture", "backend": "sse2", "controller": "ATA",
                         "prompt_tokens": 2, "generated_tokens": 2, "prefill_ns": 10,
                         "generation_ns": 20, "workspace_bytes": 100, "kv_bytes": 50}],
        }

    def save(self, name):
        path = self.path / name
        path.write_text(json.dumps(self.data), encoding="utf-8")
        return path

    def test_report_and_matched_baseline(self):
        self.data["environment"]["image_sha256"] = "old"
        baseline = self.save("old.json")
        self.data["environment"]["image_sha256"] = "new"
        self.data["results"][0]["generation_ns"] = 10
        report = atlas.create_report(self.save("new.json"), baseline)
        self.assertEqual(report["baseline_image_sha256"], "old")
        self.assertEqual(report["records"][0]["baseline_delta"]["generation_ns"], -10)
        self.assertEqual(report["records"][0]["metrics"]["tokens_per_second"], 200_000_000)

    def test_rejects_unmatched_conditions(self):
        baseline = self.save("old.json")
        self.data["environment"]["cpu"] = "different"
        with self.assertRaises(ValueError):
            atlas.create_report(self.save("new.json"), baseline)

    def test_rejects_duplicate_and_invalid_metrics(self):
        self.data["results"].append(self.data["results"][0].copy())
        with self.assertRaises(ValueError):
            atlas.create_report(self.save("duplicate.json"))
        self.data["results"].pop()
        self.data["results"][0]["generation_ns"] = 0
        with self.assertRaises(ValueError):
            atlas.create_report(self.save("zero.json"))


if __name__ == "__main__":
    unittest.main()
