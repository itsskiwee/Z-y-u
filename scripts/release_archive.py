"""Write deterministic release archives, with an optional signature beside each one."""
import argparse
import hashlib
from pathlib import Path
import runpy
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parents[1]


def arguments(description):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument("--key", type=Path, help="Ed25519 release key, which signs the archive")
    parser.add_argument("--version", type=int, help="release version to sign")
    parser.add_argument("--development", action="store_true", help="explicitly create an unsigned development archive")
    args = parser.parse_args()
    if (args.key is None) != (args.version is None):
        parser.error("--key and --version must be used together")
    if args.development == (args.key is not None):
        parser.error("choose a release key and version or --development")
    if args.version is not None and not 1 <= args.version <= 0xffff_ffff_ffff_ffff:
        parser.error("release version must be a positive unsigned 64-bit integer")
    return args


def package(output, images, args):
    """Store each image with its checksum. A checksum inside the archive finds
    accidental damage only, so authenticity needs the separate manifest."""
    if not args.key and not getattr(args, "development", False):
        raise ValueError("unsigned archives require explicit development mode")
    output.parent.mkdir(parents=True, exist_ok=True)
    manifest = output.with_name(output.name + ".manifest")
    public = output.with_name(output.name + ".pub")
    checksums = []
    # Finish compression and signing before replacing any previous release.
    with tempfile.TemporaryDirectory(dir=output.parent) as temporary:
        staged = Path(temporary) / output.name
        staged_manifest = staged.with_name(manifest.name)
        staged_public = staged.with_name(public.name)
        with ZipFile(staged, "w", compression=ZIP_DEFLATED, compresslevel=9) as archive:
            for name, image in images:
                checksum = hashlib.sha256(image).hexdigest()
                for filename, data in ((name, image), (name + ".sha256", f"{checksum}  {name}\n".encode())):
                    info = ZipInfo(filename, (1980, 1, 1, 0, 0, 0))
                    info.compress_type = ZIP_DEFLATED
                    archive.writestr(info, data, compresslevel=9)
                checksums.append((name, checksum))
        if args.key:
            sign = runpy.run_path(str(ROOT / "scripts/sign-artifact.py"))["sign"]
            sign(staged, args.key, "package", args.version, staged_manifest, staged_public)
        # An older signature must never be presented with a new archive.
        manifest.unlink(missing_ok=True)
        public.unlink(missing_ok=True)
        staged.replace(output)
        if args.key:
            staged_public.replace(public)
            staged_manifest.replace(manifest)
    for name, checksum in checksums:
        print(f"Packaged {output} with {name} SHA256 {checksum}")
    if args.key:
        print(f"Signed {manifest}. Publish the public key's fingerprint through a separate channel.")
    else:
        print("Unsigned archive. Use --key and --version for a release.")
