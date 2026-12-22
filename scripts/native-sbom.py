"""Generate a deterministic CycloneDX inventory from native Cargo lockfiles.

The inventory includes all locked targets and optional dependencies. It is a
conservative source inventory, not a list of code proven present in the image.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import tomllib
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
LOCKS = tuple(ROOT / "native" / name / "Cargo.lock" for name in (
    "kernel", "loader", "init", "desktop", "example", "security", "file-crypto", "network", "tensor"))
DEPENDENCY = re.compile(r"^([A-Za-z0-9_-]+)(?: ([^ ()]+))?(?: \((.+)\))?$")
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def digest(path):
    value = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            value.update(block)
    return value.hexdigest()


def identity(package):
    return package["name"], package["version"], package.get("source", "")


def reference(key):
    raw = json.dumps(key, separators=(",", ":")).encode()
    return "urn:sha256:" + hashlib.sha256(raw).hexdigest()


def inventory(locks, image, version):
    if not 1 <= version <= (1 << 64) - 1:
        raise ValueError("Release version must be a positive 64-bit integer")
    packages, edges = {}, {}
    for lock in sorted(locks, key=str):
        with lock.open("rb") as source:
            data = tomllib.load(source)
        records = data.get("package", [])
        by_name = {}
        for record in records:
            key = identity(record)
            by_name.setdefault(key[0], []).append(key)
            checksum = record.get("checksum")
            if checksum is not None and not re.fullmatch(r"[0-9a-f]{64}", checksum):
                raise ValueError(f"Invalid checksum for {key[0]} in {lock}")
            if key in packages and packages[key] != checksum:
                raise ValueError(f"Conflicting checksums for {key[0]}")
            packages[key] = checksum
            edges.setdefault(key, set())
        for record in records:
            key = identity(record)
            for dependency in record.get("dependencies", []):
                match = DEPENDENCY.fullmatch(dependency)
                if not match:
                    raise ValueError(f"Invalid dependency {dependency} in {lock}")
                name, dep_version, origin = match.groups()
                candidates = [candidate for candidate in by_name.get(name, [])
                              if (not dep_version or candidate[1] == dep_version)
                              and (not origin or candidate[2] == origin)]
                if len(candidates) != 1:
                    raise ValueError(f"Ambiguous or missing dependency {dependency} in {lock}")
                edges[key].add(candidates[0])
    components = []
    for key, checksum in sorted(packages.items()):
        name, ver, source = key
        component = {"type": "library", "bom-ref": reference(key), "name": name, "version": ver}
        if source == REGISTRY:
            component["purl"] = f"pkg:cargo/{quote(name, safe='')}@{quote(ver, safe='')}"
        if checksum:
            component["hashes"] = [{"alg": "SHA-256", "content": checksum}]
        component["properties"] = [{"name": "ziyou:cargo:source", "value": source or "local"}]
        components.append(component)
    image_hash = digest(image)
    image_ref = "urn:sha256:" + image_hash
    root = {"type": "operating-system", "bom-ref": image_ref, "name": image.name,
            "version": str(version), "hashes": [{"alg": "SHA-256", "content": image_hash}]}
    dependencies = [{"ref": image_ref, "dependsOn": sorted(reference(k) for k in packages if not k[2])}]
    dependencies += [{"ref": reference(key), "dependsOn": sorted(reference(d) for d in deps)}
                     for key, deps in sorted(edges.items())]
    return {"bomFormat": "CycloneDX", "specVersion": "1.5", "version": 1,
            "metadata": {"component": root, "properties": [{"name": "ziyou:inventory:scope",
                "value": "All packages in selected Cargo lockfiles, including optional and host dependencies"}]},
            "components": components, "dependencies": dependencies}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--image", type=Path, required=True)
    parser.add_argument("--version", type=int, required=True)
    parser.add_argument("--output", type=Path, required=True, help="new CycloneDX JSON file")
    parser.add_argument("--lock", type=Path, action="append", help="override default lockfiles, repeatable")
    args = parser.parse_args()
    try:
        result = inventory(args.lock or LOCKS, args.image, args.version)
        with args.output.open("x", encoding="utf-8", newline="\n") as output:
            json.dump(result, output, indent=2, sort_keys=True)
            output.write("\n")
    except (OSError, ValueError, KeyError) as exc:
        parser.exit(1, f"SBOM generation failed: {exc}\n")


if __name__ == "__main__":
    main()
