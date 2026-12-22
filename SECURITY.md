# Security reporting

Report suspected vulnerabilities privately to the repository maintainers.
Use the repository's GitHub security advisory reporting channel when it is
available. If that channel is unavailable, contact a maintainer through an
existing private channel to arrange a secure report.

Include the affected revision, build target, reproduction steps and the
observed impact. Avoid posting exploit details, credentials or private data
in public issues. Maintainers can coordinate a fix and disclosure through the
private report.

The desktop and native kernel are experimental. The native authenticated desktop
supports provisioned accounts and signed kernel images. The default i686 build
does not share those protections. Offline signed ISO staging is available.
In-guest updates and hardware-protected rollback remain unfinished. See [Security coverage](docs/security-coverage.md)
and [the native kernel guide](docs/native-kernel.md).
