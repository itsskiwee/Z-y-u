"""Package the verified UEFI boot media and their SHA-256 checksums."""
from release_archive import ROOT, arguments, package


def main():
    args = arguments(__doc__)
    names = ("ziy-hybrid.img", "ziy-uefi.iso")
    package(ROOT / "dist/ziy-uefi.zip", [(name, (ROOT / "build" / name).read_bytes()) for name in names], args)


if __name__ == "__main__":
    main()
