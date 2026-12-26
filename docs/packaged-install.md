# Install a packaged Agent Manager

Use the [service installer](service.md) for an ordinary first install. Choose this guide if you need a specific downloaded release archive, or a Debian package that is managed by your package manager.

## Install from a release archive

A release archive contains the Manager executable, the optional user-service installer, and release notices. Use the archive for your operating system and architecture. Compare its SHA-256 with the matching entry in the release's `SHA256SUMS` before unpacking.

Extract the archive, then run `bin/soulsteads-agent-manager --version` from its top-level directory. To configure a user service, run `bash install.sh --binary "$PWD/bin/soulsteads-agent-manager"` from that directory. The same archive layout is used on Linux and macOS. See the [service guide](service.md) for first sign-in and safe upgrades.

## Install a Debian package

Linux Debian packages install the CLI and the optional service installer without starting a service. After verifying the release checksum, install the package with your package manager and run `soulsteads-agent-manager --version`. To configure a user service, run `bash /usr/share/soulsteads-agent-manager/install.sh --binary /usr/bin/soulsteads-agent-manager` as your own account. The optional user service uses the new per-user configuration and executable paths described in [service setup](service.md). Debian itself remains a CLI-only package and retains its package-managed binary location; a system service with separate configuration and durable state is not configured by this installer.

## Dependency notices

The archive includes a `dependency-notices` directory with the license and
attribution files for the locked Cargo dependency graph selected for its build
target. The Debian package installs the same files under
`/usr/share/doc/soulsteads-agent-manager/dependency-notices`.
The index identifies the target and the directory for each dependency.
