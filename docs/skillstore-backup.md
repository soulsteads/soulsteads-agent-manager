# Back up a discovered Hermes profile to a private Skillstore

Use this workflow to preserve a reviewed set of skills from an already enrolled Hermes profile. The private Skillstore registry and host-owned connector must be prepared separately. This is an initial backup, not a profile migration or an automatic synchronization hook.

## Preview and confirm in the console

On the console, open **Hermes**, select the machine and its approved root, then select the discovered profile. **Back up skills to Skillstore** opens its owner-approved destinations. The shortcut in **Setup** opens the same profile chooser. Local and attached SSH profiles use the same review. The machine, root, profile and destination in the review identify where the exact selection will be backed up.

Select **Preview skills**. Compare the skill names, relative paths when available, package digests, file counts and sizes. You can select up to 32 eligible skills for one confirmation. **Select all eligible** applies to the displayed set within that limit. Already backed up, conflicting, invalid and unconfirmed items have their own status. When the confirmation dialog names the expected target and selection count, choose **Save private backup**.

Each selected, eligible package makes at most one initial save attempt per deliberate confirmation. Skillstore stores a private revision with the package's supporting files and normalized executable modes. It verifies the initial revision before reporting coverage. A different initial revision stays a conflict even when the current head matches. Hermes continues using its existing profile files. Any sync hook for future edits requires a separate owner-run setup.

## Enroll the exact profile on its owning machine

1. The owner prepares an active private Skillstore registry and provisions an agent token with own-only tracked access for one exact owner ID. Use a distinct Skillstore owner for each enrolled Hermes profile sharing a registry, including profiles on separate machines. Save the token on the machine executing the connector, outside the Hermes profile, in an owner-only directory. Use a singly linked regular file with mode 0400 or 0600, with no symlink components.
2. Stage the approved Linux native E2-capable `soulsteads-skillstore` executable in a private owner-controlled directory. Verify its SHA-256 against the trusted artifact pin. The connector command must support `tracked bootstrap-hermes`; a displayed version is insufficient. Use an independently qualified private native or portable registry service. Setup's **Install Skillstore** remains the separate owner-approved installation workflow. Activate an installed registry with its existing service controls and check that the private registry is ready before previewing.
3. Add one enrollment under the existing node policy for each intended profile and destination. Review a private staging copy and validate it with `soulsteads-agent-manager check-policy MACHINE /absolute/private/staged.toml` before the owner replaces the active policy. Preserve the prior private policy for rollback.

Example enrollment on the machine that owns the Hermes profile:

```toml
[[hermes_root]]
id = "user"
path = "/home/operator/.hermes"

[[skillstore_backup]]
root = "user"
profile = "atlas"
destination = "private-archive"
binding_id = "REPLACE_WITH_A_NEW_RANDOM_UUID"
executable = "/home/operator/.local/private-skillstore/soulsteads-skillstore"
executable_sha256 = "REPLACE_WITH_THE_APPROVED_64_LOWERCASE_HEX_DIGEST"
registry = "http://127.0.0.1:7421"
store_id = "store-0123456789ab"
owner = "operator-atlas"
credential_file = "/home/operator/.local/private-skillstore/atlas-token"
```

Use the canonical discovered profile ID. The root's own profile uses `default`. Pick a distinct random enrollment UUID for each binding. Protect the policy, the credential and the staged native executable under owner-controlled paths. The helper reads the approved physical profile only. Registry addresses use canonical HTTPS or numeric loopback HTTP, with no trailing slash. A remote loopback address refers to the SSH machine. Supply the actual private registry store ID and the actor already authorized by that registry. Equivalent credential rotation at the same protected path can preserve the binding.

On an attached SSH node, update the installed Manager helper first and keep the fixed restricted command. Vault V1 needs an active SSH approval for this exact machine to reach a Vault-selected node. The private registry token still comes from the machine's protected file. The lean build supports ordinary pinned SSH and local policies, and closes Vault-selected transport when Vault is unavailable. For ordinary SSH, use the exact static `Host` stanza described in [Operations](operations.md), an absolute dedicated identity and a private owner-only `UserKnownHostsFile` containing one direct verified pin for the exact host and port. Ambiguous SSH settings such as dynamic includes, wildcard stanzas, marked keys and alternate key agents are unavailable for backup. Existing inventory retains its existing SSH configuration support.

## Recover an uncertain backup

When you choose **Save private backup**, Manager puts the exact ticket in the browser address before sending the request. Reloading that URL reads the same ticket without sending another save. You can also open **Activity**, expand the backup receipt and choose **Open Skillstore backup**. Save the exact receipt URL if you need to return to it later. Once admitted, the ticket and its original connection kind remain available at that URL even if the machine leaves inventory or the ticket is older than the latest 200 Activity entries. A historical receipt cannot authorize a check on a removed or rebound enrollment.

**Refresh receipt** reads Manager's saved ticket. **Check Skillstore receipt** asks the exact currently authorized binding to verify unresolved items against the initial registry revision. Keep the original ticket if the acknowledgment is lost or Manager restarts. If Manager confirms the request was refused before admission and finds no exact receipt, preview the current selection and review it again. This can happen while an owner’s SSH configuration is unavailable. Restore the approved connection and use **Check approved destinations** if needed. An interrupted or unverified response stays uncertain even if the receipt is temporarily absent. If another tab resolves the same ticket while your reapproval acknowledgment is unavailable, refresh once to see the current outcome for each skill. The receipt preserves the acknowledgment history and shows which packages were backed up, failed validation or had their retry replaced. A pending or partially unresolved receipt still requires reconciliation before another backup action. Removing the local profile still permits registry readback through the unchanged owner-approved binding.

### Reapprove only after a verified absence

When the authorized check proves a selected package has no initial revision, **Review same selection again** shows the unchanged eligible packages for deliberate reapproval under the original receipt. If a selected package has changed, return to the exact profile in **Hermes**, preview its current skills, and deliberately confirm a new backup. Once Manager accepts that new ticket, it replaces the earlier retry for each selected changed skill whose absence was verified under the same binding. The old receipt still shows its original package digest, the absence check, and the replacement ticket. Other unchanged items on the old ticket remain available for that ticket's own reapproval.

### Resolve competing or older receipts

Pending or ambiguous results block new backups to the same verified Skillstore store and owner, even through a different destination label or machine. Reusing a destination label for a different store or owner does not move or unblock the original ticket. If an older unresolved receipt does not yet identify a verified store and owner, Manager cannot rule it out as a competing backup. Use **Check Skillstore receipt** on the original binding to establish the store and owner. If older tickets overlap on a verified-absent skill, reapprove one exact ticket at a time. For a changed package, check the overlapping tickets and confirm a replacement under its original binding. A ticket under another binding is not superseded: it needs a fresh check instead of inheriting the result.

## Restore files and configure later sync

Use Skillstore's authorized **Agent skills → Show revisions** download or the installed `tracked get NAME REVISION OUTPUT` command for the exact private revision. Stage the archive in a new owner-private directory and validate the restored file tree before replacing any live skill. Follow Skillstore's documented restore and named sync procedures if you later opt in. Verify the named hook's exact skill and directory identity before enrollment, especially for a profile with renamed skill directories.

### Roll back the helper without deleting backups

To roll back Manager to a helper that predates initial backups, restore each machine's saved policy from before the `[[skillstore_backup]]` enrollment. The previous Manager can continue reading its existing Activity and Vault data. New backup receipts remain available when the E2-capable binary and matching policy return. Private Skillstore revisions retain their independently stored history.
