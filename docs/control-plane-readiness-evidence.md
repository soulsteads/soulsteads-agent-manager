# Released Manager and Workboard: presence is not readiness

**Status:** observed Linux release qualification and a proposed next step, not a shipped product-readiness feature. The test runs the existing published binaries in a disposable home. It never installs or starts a system/user service, uses SSH or Vault credentials, contacts a provider, or changes an existing installation.

## Why run this test?

Manager should help an operator see whether an assigned product is installed, configured, running and usable. Those are distinct facts. A downloaded file is not an installation receipt. A database file is not configuration validation. A listening port is not a confirmed process, product identity or authenticated read.

Workboard is independently usable without Manager. The useful control-plane goal is to make an owner's existing product observations easier to find and understand, without granting Manager universal product or host authority.

## Reproduce the released-product observation

Use Linux x86-64 suitable for the pinned releases and Python 3.11+. Download these **archive** assets from the official releases, not source builds:

| Product | Published release | Archive SHA-256 |
| --- | --- | --- |
| Agent Manager | [v0.2.0 Linux x86-64](https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-linux-x86_64.tar.gz) | `ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511` |
| Agent Workboard | [v0.5.0 Linux x86-64](https://github.com/soulsteads/soulsteads-agent-workboard/releases/download/v0.5.0/soulsteads-agent-workboard-linux-x86_64.tar.gz) | `24df7ab7f52292b6a3bcff2b7483242bde33898a4f176368b05e63d3fe688a01` |

The values are the corresponding published GitHub release asset digests. Do not substitute a different version. The script checks byte counts, SHA-256 of the full archive and the exact regular executable member before running any release code.

From a trusted checkout with a new private scratch directory, download the assets above or use these commands:

```bash
mkdir -m 700 readiness-fixture
curl -fsSL https://github.com/soulsteads/soulsteads-agent-manager/releases/download/v0.2.0/soulsteads-agent-manager-v0.2.0-linux-x86_64.tar.gz -o readiness-fixture/manager.tar.gz
curl -fsSL https://github.com/soulsteads/soulsteads-agent-workboard/releases/download/v0.5.0/soulsteads-agent-workboard-linux-x86_64.tar.gz -o readiness-fixture/workboard.tar.gz
python3 -B tests/released_control_plane.py \
  --manager-archive readiness-fixture/manager.tar.gz \
  --workboard-archive readiness-fixture/workboard.tar.gz \
  --scratch "$PWD/readiness-fixture"
```

The test accepts only an owned physical private scratch directory with trusted ancestors. It extracts just the reviewed executable from each verified archive, creates and later removes a fresh private home, generates only disposable fixture keys in memory or mode-0600 files, and uses the products' documented foreground commands. It does not run either installer. There is no real user-service manager, remote machine, provider, live user account, external event delivery, or browser. Only the two ephemeral IPv4 loopback listeners it creates are used; the printable result contains statuses and runner timestamps, never keys or private paths. The archives remain for repeat qualification.

This is an opt-in test, not an automated release pipeline. The fixture does not fetch dependencies or credentials itself.

## Observed results

Actual run: 2026-12-26, 23:10 UTC, Linux x86-64, glibc 2.41, Python 3.12.16. Both archive checks and actual `--version` passed; Manager 0.2.0 and Workboard 0.5.0. The source tags resolve to [Manager db22711](https://github.com/soulsteads/soulsteads-agent-manager/tree/db227114cf811850c6fab4c31192de4901bdf235) and [Workboard 0f53120](https://github.com/soulsteads/soulsteads-agent-workboard/tree/0f531205e95c93ebf9b0315d888373fef56da2ba).

Manager's documented `check-inventory` reported one local policy, three resources, one app binding and zero SSH nodes. Its actual `GET /api/fleet` rejected missing/wrong keys (401) and admitted the private fixture key (200). The app binding already existed while both Workboard files were missing.

| Actual stage | Manager executable path | Manager DB path | Manager TCP | Independent product evidence |
| --- | --- | --- | --- | --- |
| Before placement | Missing | Missing | Closed | No Workboard in the designated product directory |
| Verified executable placed | Present | Missing | Closed | Exact release executable reports version 0.5.0 |
| Native setup completed | Present | Present | Closed | Workboard creates its private SQLite DB and LOCAL project |
| Native foreground server started | Present | Present | Listening | Owned Workboard foreground process reports listener |
| Wrong product key | Present | Present | Listening | Actual Workboard session request denied (401) |
| Approved fixture key | Present | Present | Listening | Workboard session and LOCAL project read succeed (200) |
| Foreground stopped | Present | Present | Closed | Database remains; no product process launched by Manager |

In every row, Manager reported no service observation (`service: null`) and advertised no actions; no systemd unit was enrolled. Manager's resource revision was **identical** when the Workboard authentication attempt failed and when the actual authenticated project read succeeded. Those native reads are independent of Manager's TCP signal and are not evidence of every Workboard operation. Finally, restarted Workboard still served the authenticated LOCAL read after stopping Manager. That verifies standalone operation under the tested conditions.

The pass/fail assertions compare resource IDs and exact observations, require the product-native negative/positive authorization results and the known seeded project, verify Manager's unchanging revision across the two product read states, and ensure the standalone read after Manager exit.

The same unchanged fixture passed again on 2026-12-27 at 07:28 UTC after reconciliation onto Manager source commit `764de271fcccea8e0ba9e9bc8f7eeee8d54310d4`, using the same checksum-pinned published releases on Linux x86-64 (glibc 2.41, Python 3.12.16). All seven snapshots, denied and admitted native reads, unchanged Manager revision, and standalone Workboard read after stopping Manager were observed again. A same-size modified archive and a nonprivate scratch directory were both refused; no private fixture home remained. This rerun qualifies the published binaries and fixture, not the newer Manager source runtime. The final tested fixture removed its temporary home. No browser, installed-service, physical-device, remote host, macOS, real application account, update or recovery qualification is claimed.

## Smallest proposed read-only correlation slice

Existing current-main sources deliberately separate native installation receipts from runtime evidence. [Native-install observation and status](https://github.com/soulsteads/soulsteads-agent-manager/blob/764de271fcccea8e0ba9e9bc8f7eeee8d54310d4/src/messaging_artifact.rs#L361-L457) returns archive/receipt outcomes; [the install receipt](https://github.com/soulsteads/soulsteads-agent-manager/blob/764de271fcccea8e0ba9e9bc8f7eeee8d54310d4/src/messaging_artifact.rs#L545-L556) explicitly does not certify runtime or service startup. [Node inspection](https://github.com/soulsteads/soulsteads-agent-manager/blob/764de271fcccea8e0ba9e9bc8f7eeee8d54310d4/src/node.rs#L323-L399) has separately opted-in Messaging/Hindsight evidence, not Workboard authenticated readiness. [Inventory](https://github.com/soulsteads/soulsteads-agent-manager/blob/764de271fcccea8e0ba9e9bc8f7eeee8d54310d4/src/web.rs#L870-L921) returns the registered machine's observations, while [native install status](https://github.com/soulsteads/soulsteads-agent-manager/blob/764de271fcccea8e0ba9e9bc8f7eeee8d54310d4/src/web.rs#L482-L515) is a distinct admitted read. Current local display hints are excluded from the strict SSH status wire shape; they do not change readiness or action authority. Existing install-stage guidance is separate work; do not reinterpret those receipts.

The first source integration should be a **pure, internal projection**, not a new probe or endpoint:

- Take a host-approved exact machine/resource/product/instance binding, catalog/install receipt identity if one is available, current inventory observation and an optional already-verified product-native read receipt. Do not correlate by display name, service-name resemblance, a shared agent label or a caller-supplied URL/ID alone. Absent/mismatched bindings are unknown.
- Keep separate fields for verified artifact/install receipt, validated configuration evidence (if available), actual service/process observation (unknown if not observed), TCP observation, and native read outcome. No affirmative inference of a later stage from an earlier one.
- A future read receipt needs a trusted product-local or explicitly authorized owner verifier, exact expected product instance/binding and policy generation, check method, observed/check timestamp, and bounded outcome. The Workboard example is a verified session and expected project read, not a universal readiness test. Keep secrets, raw responses, private paths and request tokens out of the projection; Manager should not obtain arbitrary product keys or probe arbitrary destinations.
- Return **not checked / verified read / check failed / unknown / stale** separately from transport. Authentication denial only establishes that the particular check failed, not that the product is stopped. A missing or untrusted receipt, offline machine or changed binding is unknown; elapsed validity, restart or clock discontinuity must not preserve a “ready now” claim. Preserve timestamp and last-known evidence only when clearly labeled and still bound to the same resource.
- Add no action, service-control grant, automatic retry, downstream login privilege or new transport. Keep time/readiness evidence outside action-authority revision calculations as the existing node inspection does for explicit endpoint evidence. Old helpers or missing optional evidence must safely display unknown; negotiate any future wire extension rather than assuming old receivers accept new fields.

Start with a separate test-only projection over synthetic inputs and the above real-release evidence. Qualify mismatches (two resources with matching labels), missing observations, stale/revoked/replaced binding, incorrect read vs successful read at identical TCP status, offline transitions, and no change to ordinary single-user behavior. Later wire only independently reviewed display metadata into existing inventory/Software; a real product-owned readiness adapter, auth lifecycle, migration, tenant-scoped receipt access, and Mac/real service checks need separate implementation and qualification. A verified read is evidence for that check only, never authority to install, update, restart or recover anything.
