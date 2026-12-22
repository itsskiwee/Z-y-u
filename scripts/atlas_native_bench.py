"""Convert native inference measurements into a local ATLAS import report."""
import argparse
import json
from pathlib import Path

FORMAT = "ziyou.atlas.native-inference.v1"
CONDITIONS = ("cpu", "memory", "qemu", "host", "fixture_sha256")
CASE = ("model", "backend", "controller", "prompt_tokens", "generated_tokens")
METRICS = ("prefill_ns", "generation_ns", "workspace_bytes", "kv_bytes")


def load_measurements(path):
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("schema") != 1 or not isinstance(data.get("environment"), dict):
        raise ValueError("Expected native benchmark schema 1 with environment metadata")
    environment = data["environment"]
    if any(not isinstance(environment.get(k), str) or not environment[k]
           for k in (*CONDITIONS, "image_sha256")):
        raise ValueError("Incomplete benchmark environment")
    results = data.get("results")
    if not isinstance(results, list) or not results:
        raise ValueError("Benchmark contains no results")
    cases = {}
    for result in results:
        if not isinstance(result, dict) or result.get("schema") != 1:
            raise ValueError("Invalid benchmark result schema")
        if any(not isinstance(result.get(k), str) or not result[k] for k in CASE[:3]):
            raise ValueError("Invalid benchmark case")
        if any(type(result.get(k)) is not int or result[k] <= 0 for k in CASE[3:]):
            raise ValueError("Token counts must be positive integers")
        if any(type(result.get(k)) is not int or result[k] < 0 for k in METRICS):
            raise ValueError("Metrics must be nonnegative integers")
        if result["generation_ns"] == 0:
            raise ValueError("Generation duration must be positive")
        key = tuple(result[k] for k in CASE)
        if key in cases:
            raise ValueError("Duplicate benchmark case")
        cases[key] = result
    return environment, cases


def create_report(path, baseline=None):
    environment, cases = load_measurements(path)
    previous = None
    if baseline:
        old_environment, previous = load_measurements(baseline)
        if any(environment[k] != old_environment[k] for k in CONDITIONS) or cases.keys() != previous.keys():
            raise ValueError("Baseline conditions or cases differ")
    records = []
    for key, result in sorted(cases.items()):
        metrics = {k: result[k] for k in METRICS}
        metrics["tokens_per_second"] = result["generated_tokens"] * 1_000_000_000 / result["generation_ns"]
        record = {"case": dict(zip(CASE, key)), "metrics": metrics}
        if previous:
            record["baseline_delta"] = {k: result[k] - previous[key][k] for k in METRICS}
        records.append(record)
    report = {"format": FORMAT, "environment": environment, "records": records}
    if baseline:
        report["baseline_image_sha256"] = old_environment["image_sha256"]
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--output", type=Path, required=True, help="new report file")
    args = parser.parse_args()
    try:
        report = create_report(args.input, args.baseline)
        with args.output.open("x", encoding="utf-8") as output:
            json.dump(report, output, indent=2, allow_nan=False)
            output.write("\n")
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
