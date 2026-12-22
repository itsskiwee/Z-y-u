# Contributing

Build instructions and the required toolchains are in [README.md](README.md).
The [native kernel guide](docs/native-kernel.md) describes the separate
experimental x86-64 path. The [development checklist](docs/development-checklist.md)
records the scope of the work and open items.

Run `.\scripts\verify.ps1` from PowerShell before a release. It builds both
targets and runs unit and QEMU integration tests using disposable data images.
QEMU with EDK II firmware, Python 3 and the pinned Rust toolchains are required.
Live-network TLS tests remain opt-in.
The [benchmark methodology](docs/benchmarks.md) describes the host memory
measurements included in the verification script.

Keep changes focused and include tests for new parsers, storage formats and
system calls. Preserve existing data volumes where possible. Document any
format migration and advise users to back up their data image before upgrading.
Hardware claims should identify the configuration tested.

The project is distributed under GPL-3.0-only. Review
[THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt) when changing dependencies.
Report security concerns using the process in [SECURITY.md](SECURITY.md).
