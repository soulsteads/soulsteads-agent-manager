# Internal read-only control-plane HTTP pilot (M2)

This is a test-only follow-up to the SQLite team identity pilot. It demonstrates that distinct synthetic sessions can read only assigned workspaces, machines, agents, and their product/operation metadata. It does not register routes in the Manager binary or enable a second production account.

## Why it matters

An optional Manager control plane should distinguish a downloaded binary, configured product, observed running process and actual readiness result. A successful install receipt is not a readiness check. A pending or unknown operation is not a confirmed success. The local standalone install remains independently useful; team access is an additional explicitly authorized layer, never a universal grant to host or product operations.

The fixture records explicit synthetic observation and check timestamps, process status, readiness, and separate operation outcome/readback timestamps. These are fixed fixture data only, clearly marked `synthetic_fixture`; no real product, process or provider is started or inspected. SQLite is bundled; no PostgreSQL or external database service is required. Production persistence, external identity, actual probe and action authority require separate design and qualification.

## Run the integration tests

```bash
cargo test --locked --features team-control-plane-pilot --test team_identity_pilot
cargo test --locked --no-default-features --features team-control-plane-pilot --test team_identity_pilot
```

The integration test starts a distinct, ephemeral Axum HTTP/1 service bound to the fixture's local loopback address, uses actual HTTP requests, then shuts it down. The test harness creates Alice and Bob as opaque synthetic identity objects in two teams, issues temporary in-memory fixture sessions, and owns a new private temporary database. There is no public login, caller-supplied identity or team selection, credential, configurable destination, production URL, host probe, or write route. The fixture's HTTP routes are not production API designs.

The tests exercise:

- Scoped list, workspace detail, machine detail, agent detail and history, including direct unknown and cross-team IDs. Equal display labels do not establish access, and caller-supplied identity headers cannot change membership. Invalid or expired sessions are denied.
- Explicit product observations that distinguish downloaded/configured/running/not-checked/not-ready/ready; timestamps and synthetic provenance are returned faithfully. Confirmed effect receipts need explicit readback time; pending/unknown receipts are not upgraded to success.
- Transactional workspace revocation removes child machine and agent grants. Regranting a parent does not restore previous child grants; each new child assignment requires explicit fixture authority. Membership revision changes invalidate old sessions across every read path. A revoked membership cannot be silently revived.
- Invalid cross-team grant rolls back, no POST operation is available, and a refused write leaves receipts unchanged. Neither identity reads the other team's metadata or receives evidence of unassigned IDs.

No actual browser flow, existing production console, in-service auth/routing, installation, update, recovery, system process, SSH, Vault, secret, provider, dispatch, or production host authority is qualified. Future Manager integration must review all actual routes, lifecycle operations, readiness evidence and secret/transport boundaries, and keep the default single-owner mode intact.
