"""Collect the license files shipped with the locked Cargo dependencies."""
import hashlib
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def main():
    all_packages = {}
    for manifest in ("Cargo.toml", "native/kernel/Cargo.toml"):
        metadata = json.loads(subprocess.check_output(
            ["cargo", "+1.99.0-x86_64-pc-windows-gnu", "metadata", "--locked", "--format-version", "1", "--manifest-path", manifest], cwd=ROOT
        ))
        for package in metadata["packages"]:
            all_packages[package["id"]] = package
    packages = sorted(
        (p for p in all_packages.values() if p["source"] or
         Path(p["manifest_path"]).parent == ROOT / "vendor/embedded-tls"),
        key=lambda p: (p["name"], p["version"]),
    )
    texts = {}
    lines = ["Ziyou Cargo dependency licenses", "",
             "Includes dependencies from the complete Cargo.lock, including optional packages.", ""]
    for package in packages:
        folder = Path(package["manifest_path"]).parent
        files = {p for p in folder.iterdir() if p.is_file() and
                 p.name.upper().startswith(("LICENSE", "COPYING", "NOTICE", "UNLICENSE"))}
        if package.get("license_file"):
            files.add(folder / package["license_file"])
        lines.append(f"{package['name']} {package['version']} ({package['license'] or 'see license'})")
        if package.get("repository"):
            lines.append(f"  {package['repository']}")
        for path in sorted(files):
            content = "\n".join(
                line.rstrip() for line in path.read_text(encoding="utf-8", errors="replace").splitlines()
            ).strip()
            digest = hashlib.sha256(content.encode()).hexdigest()[:16]
            texts[digest] = content
            lines.append(f"  {path.name} [{digest}]")
        if not files:
            lines.append("  License file not included in the published package.")
    for digest, content in sorted(texts.items()):
        lines.extend(["", f"License text [{digest}]", "=" * 40, content])
    (ROOT / "THIRD_PARTY_NOTICES.txt").write_text("\n".join(lines) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
