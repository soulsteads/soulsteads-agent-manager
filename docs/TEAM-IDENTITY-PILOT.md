# Internal team identity pilot

This opt-in test target is an isolated implementation of the proposed M1 identity and metadata model. It is not part of the public Manager binary or its normal setup. Do not use it to enroll a real person or machine.

## Purpose

Manager is the eventual optional control plane for a Soulsteads deployment: install, configure, inspect versions and health, obtain updates, recover, and see the actual readiness of agents and machines rather than merely the presence of executables. Products remain useful independently for single-user self-hosting. For team deployments, inventory and audit visibility must follow explicit team membership and resource assignments, while an actual action still requires its independently approved host and product policy. Manager sign-in must never become universal downstream owner or Vault authority.

This pilot takes one small step toward that boundary. A private, disposable SQLite database stores synthetic users, team memberships and machine assignments. A fixture-created opaque identity selects an explicitly admitted team. The projection returns assigned machine IDs and labels only. No production enrollment, authentication, operation, readiness probe, transport, secret or actual inventory is activated.

## Run the synthetic qualification

From a development checkout, using the repository's locked dependencies:

```bash
cargo test --locked --features team-identity-pilot --test team_identity_pilot
cargo test --locked --no-default-features --features team-identity-pilot --test team_identity_pilot
```

The target itself creates and removes its own private temporary database; it accepts no existing Manager product directory, accounts, or credentials. Both commands are part of native Linux/macOS CI. The regular binary does not import this code, even if the feature is selected through Cargo.

The tests qualify concurrent singleton bootstrap, equal display labels in two different teams, explicit assignments, tenant-qualified foreign keys, atomic rollback, stale revision refusal, revocation and no re-enrollment over a tombstone, restart, cross-fixture refusal, private DB permissions and invalid file/schema refusal. The fixture identity is an internal test object, not a production authentication token or a format for asserted identities.

SQLite is bundled by default in the proposed deployment model; PostgreSQL is a later opt-in implementation requiring separate concurrency, isolation, backup and revocation qualification. No separate database service is required to run this pilot.

## Not qualified

No real account, identity provider, production session, machine enrollment, transport, Vault decrypt, downstream app launch, action, service, recovery or readiness operation was used. Those require separately reviewed product-level authorization and acceptance tests. Do not expose another console account based on these tests alone.
