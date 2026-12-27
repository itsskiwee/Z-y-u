"""Package the built boot image for distribution."""
from release_archive import ROOT, arguments, package


def main():
    args = arguments(__doc__)
    name = "ziy-boot.img"
    package(ROOT / "dist/ziy-boot.zip", [(name, (ROOT / "build" / name).read_bytes())], args)


if __name__ == "__main__":
    main()
