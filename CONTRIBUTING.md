# Contributing to Agent Manager

You’re welcome here. You don’t need to know the whole codebase or write code to help: a clear bug report, a tested example, or a documentation correction is enough.

## A good first contribution

Try the first sign-in or inspect a test profile. An unclear setup step, accessibility fix, or small test around health and shared gateways is welcome.

Use a disposable inventory and see the [operations guide](docs/operations.md). Do not point tests at real machines or restart a production agent to reproduce a bug.

If you’re not sure where to start, open an [issue](https://github.com/soulsteads/soulsteads-agent-manager/issues) with what you tried and what you’d like to change. For a small, obvious fix, it’s fine to open a pull request directly. For a larger design or behavior change, start a discussion in an issue before investing a lot of time.

## Send a pull request

1. Fork the repository and create a branch from `main`.
2. Keep the change focused. Include a test or docs update where it will help the next person.
3. Open a PR against `main`. Say what changed, why, and what you verified. Link the issue if there is one. A draft PR is fine, especially if you want feedback early.

Include the OS, install path and whether the service manager was real or simulated. Do not share the Manager key, SSH details, or inventory.

For a bug report, include the version or commit, the steps to reproduce, and what you expected instead. Use disposable data. Don’t post access tokens, private logs, or security-sensitive reproductions in a public issue; ask a maintainer how to share them privately.

## Check your change locally

Use Rust 1.89 or later and Python 3. For service or onboarding changes, run the disposable fixture after building:

```sh
cargo test --locked
cargo build --locked
python3 tests/install.py
```

You don’t need to run the whole CI matrix for a first PR. If you couldn’t run a relevant check, just say which one and why. See the [CI workflow](.github/workflows/ci.yml) for the full setup. Contributions follow the repository’s [license](LICENSE).

## Maintain the standalone installer

The root Bash installer is self-contained. The three marked shared functions
come from [the reviewed Platform commit](https://github.com/soulsteads/soulsteads-platform/tree/3e17c0f9440ac65643f5184431249c865fe5781a),
independently of Manager's runtime Platform gitlink. They are embedded once;
no additional fragment files are distributed here.

From a reviewed Platform checkout, export the exact source components into a
new output directory and verify the source manifest:

```sh
python3 -B tooling/component_bundle.py export --source . --commit 3e17c0f9440ac65643f5184431249c865fe5781a --component installer-release-resolver --component installer-source-checkout --component installer-version-probe --output /tmp/manager-installer-fragments
python3 -B tooling/component_bundle.py verify --bundle /tmp/manager-installer-fragments --commit 3e17c0f9440ac65643f5184431249c865fe5781a --manifest-sha256 435a446300086e3c74dff19b94cedf01ba14d19d6f3e67b17102b3a5480a1084
```

Reproduce the three marked blocks in `install.sh` from the matching files
without changing their bytes. Keep the independent root-script checksum and
fragment checks in `scripts/verify-platform.sh` in sync only with a reviewed
update; do not repin the runtime submodule to update installer fragments.
Manager's release layout, private legal bundle, CLI-only destination,
and service preflight remain product-owned. Run `bash scripts/verify-platform.sh`
and the actual installer smoke to qualify changed installer source.

## Validate a release candidate

Routine PRs and pushes to `main` run Linux native checks automatically.
[Manager installer smoke](.github/workflows/installer-smoke.yml) runs on Linux
when the formula, installer, test, workflow, or tested install instructions change.
It tests the candidate's install entry points against the published release they
reference; it does not install a newly built candidate package.

For deliberate macOS qualification, manually run **CI** and **Manager installer
smoke** on the intended candidate ref. These manual runs include Linux and
macOS. Before publishing, also dispatch [Manager native packages](.github/workflows/release-package.yml)
on the intended release-candidate ref. Verify that all runs report the intended
commit and pass.
Use the `manager-release-assets` artifact from the successful package run: its
collector requires both Linux architectures and both Mac architectures (Apple
Silicon and Intel). Neither workflow publishes a release.
