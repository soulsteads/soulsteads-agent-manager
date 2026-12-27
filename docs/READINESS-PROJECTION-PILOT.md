# Internal Manager readiness projection pilot

**Test-only. Not production readiness support.** This is a bounded source follow-up to the independent published Manager/Workboard observation in [the release fixture design](https://github.com/soulsteads/soulsteads-agent-manager/pull/57). It is compiled only into an explicitly selected binary test target; the production Manager binary neither imports it nor registers any new route.

The first product-specific projection is Workboard. It takes the existing Manager `node::Item` and native installation `Status` together with a trusted, independently established fixture binding (machine, resource, Workboard product, instance, policy generation, archive identity and binary identity). A separate verified-read receipt is also fixture-only. No public constructor or serialization scheme for asserted actor, product or receipt identity exists. The pilot does not implement credential verification, a product-owned receipt issuer, a persistence format or runtime enrollment.

The output deliberately separates:

- Registered marker presence, native archive/install receipt status, observed service/process state, and TCP listening.
- An independently verified Workboard native read result (verified read, denied, check failed), a missing registered marker, not checked, unknown or stale.
- Observation and check timestamps, without secret, credential, private path, raw response, product ID or action metadata.

A denied product read does not say the service is down. A verified archive, matching install receipt, running service or listening port never infers a verified product read. Existing `runtime_checked`, `install_granted` and action revision are neither used as receipt authority nor changed. Unknown, missing, offline, foreign/mismatched, changed instance/policy/artifact, future timestamp, invalid clock and stale/out-of-order observations fail closed. A past valid read cannot override a now-closed listener or known stopped enrolled process. Workboard independently installed outside Manager can have an admitted verified read only if the separate exact trusted binding and current receipt match; no Manager installation grant is required.

## Run the deterministic fixtures

```bash
cargo test --locked --no-default-features --features readiness-projection-pilot --bin soulsteads-agent-manager readiness_projection::tests
cargo test --locked --features readiness-projection-pilot --bin soulsteads-agent-manager readiness_projection::tests
```

The tests decode actual current Manager inventory/service and strict five-field node installation-status wire types using synthetic data and a deterministic fixture clock with trusted per-binding latest inventory/check watermarks, including a monotonic check generation. An older within-age or same-timestamp success cannot replace a newer denied check; a conflicting receipt for the same generation is refused. No source IO, DB, HTTP, native probe, actual product, system service, credential, Vault, SSH, provider or host action occurs. The fixture verifies exact type boundaries, cross-identity and artifact mismatch, missing vs current signal, wrong-key denial vs successful read at identical service/TCP, stale/future/clock rollback and independently installed product. It never returns evidence from a foreign receipt. Local-only display hints are not accepted as node wire fields and do not establish readiness.

## Integration later

Keep this projection internal until independently reviewed. A future adapter must establish actual approved product instance and artifact identity, bind the receipt to a trusted product-local verifier and explicit user/tenant/host authority, enforce time/restart/clock provenance, and qualify the actual native read and safe product-controlled credential use. No arbitrary URL/probe, generic readiness inference or universal operator entitlement. Preserve existing single-user default and independent standalone products. Any future optional inventory wire fields require compatibility negotiation; readiness evidence must never enlarge service action authority. No PostgreSQL, browser, real readiness, native deployment or production multiuser support is qualified by these pure tests.
