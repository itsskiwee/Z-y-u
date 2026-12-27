"""Package the native UEFI ISO with its SHA-256 checksum."""
import hashlib
import json

from release_archive import ROOT, arguments, package

# Authenticated images embed password hashes. The test features weaken the
# kernel or stop it during boot.
PRIVATE = {"authenticated", "sealed-accounts", "recovery"}
TEST = {"crash-test", "canary-test"}
MARKERS = {b"ZIYACCT1": "an account database", b"ZIYSEAL1": "an account vault", b"crash dump begin": "crash-test diagnostics",
           b"PRIVATE KEY-----": "a private key"}


def check(image, record, public_release=True):
    """Raise ValueError unless the image is a build that may be published."""
    if record.get("sha256") != hashlib.sha256(image).hexdigest():
        raise ValueError("the build record describes a different image. Rebuild with build-native.ps1")
    features = record.get("kernel_features")
    if not isinstance(features, list) or not all(isinstance(f, str) for f in features):
        raise ValueError("the build record is invalid")
    if refused := sorted((PRIVATE | TEST).intersection(features)):
        raise ValueError(f"refusing to publish a build with: {', '.join(refused)}")
    # The kernel is stored uncompressed, so its embedded data is searchable.
    if b"ZIYOU native: x86-64 kernel entered" not in image:
        raise ValueError("cannot inspect the kernel in this image")
    for marker, meaning in MARKERS.items():
        if marker in image:
            raise ValueError(f"refusing to publish an image that contains {meaning}")
    if public_release and (record.get("profile") != "public-preview"
            or record.get("application") != "desktop" or features != ["desktop"]):
        raise ValueError("public release requires the public-preview desktop build")


def main():
    args = arguments(__doc__)
    name = "ziy-native.iso"
    image = (ROOT / "build" / name).read_bytes()
    try:
        check(image, json.loads((ROOT / "build/ziy-native.build.json").read_text(encoding="ascii")),
              public_release=not args.development)
    except (OSError, ValueError) as exc:
        raise SystemExit(f"Not packaged: {exc}")
    package(ROOT / "dist/ziy-native.zip", [(name, image)], args)


if __name__ == "__main__":
    main()
