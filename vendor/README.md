# Pinned Soulsteads Platform source

The fixed `platform/` Git submodule pins
[Soulsteads Platform at b5716aa](https://github.com/soulsteads/soulsteads-platform/tree/b5716aabd2b0).
Only the selected generated source snapshots are retained for reproducible
builds and standalone source archives.

- `rust-desktop-session` pairs a revocable UI session cookie with the current native window. The product controls sign-in, expiry, and permissions.
- `rust-owner-input` supplies the username and password rules for local browser accounts. Enrollment, storage, and sign-in stay in this product.
- `python-release` supplies the release build helper; its source bytes are unchanged.
- `python-cargo-deps` supplies the linked Cargo dependency-graph traversal for the notice collector. Manager still owns target-filtered metadata, dependency license/provenance admission, and native package checks.
- `rust-systemd-literal` supplies pure inert Skillstore unit ExecStart argument formatting. Manager retains all product-specific policy, permissions, path admission, lifecycle and receipt checks.

- `rust-database` provides the common driver interface. The SQLite and PostgreSQL adapters, storage editor, CLI prompts and one-use browser reviews are bundled for independent operation.
- The typed product and Messaging adapters validate portable preferences. Manager owns host grants, authentication, remote transport and audit.

The bundle manifest SHA-256 is `7b8ff53ee2ac…`.
The root LICENSE covers the same Apache-2.0 terms and the root NOTICE
retains the exact Platform attribution. Each is distributed once.
The compiled Manager requires no running Platform service.

## Verify a fresh Git checkout

From the repository root, with the reviewed Gitlink and no initialized
submodule, run the same preflight as CI. It checks the exact canonical
declaration and pinned commit before initializing only `platform/`
(nonrecursive), then verifies the snapshot against committed Platform source.

```bash
bash scripts/verify-platform.sh
```

For an already initialized clean checkout, or when refreshing the reviewed
pin, follow the [canonical component distribution guide](https://github.com/soulsteads/soulsteads-platform/blob/b5716aabd2b0/docs/component-distribution.md).
Update the exact Gitlink, selected bundle, independent manifest pin, and
companion checksums together. Keep product-specific native packaging,
provenance, digest and publication gates in place.

## Verify a standalone source archive

A source archive includes the generated snapshot, not the submodule checkout.
No network or Git history is required to use these build inputs. Verify the
committed fallback bytes and consolidated root LICENSE/NOTICE pins before release tests:

```bash
(cd vendor && shasum -a 256 -c soulsteads-platform.sha256)
```

Do not use the archive-only check as a substitute for the Git checkout
source-verification gate in CI.

The build also includes the exact `rust-strict-json` component for bounded parsing with duplicate-key rejection. The `rust-product-settings` contract validates the fields and edits used by local and remote product configuration.

[Full verification digests](../verification-digests.tsv) are indexed by the prefixes shown here.
