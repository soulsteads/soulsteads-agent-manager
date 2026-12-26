# Onboarding, migration and recovery

In **Setup**, choose a task and replace the sample values. Generated instructions are local to this tab. Review them before running them in a private terminal on the indicated machine. The browser, node grant and SSH service key cannot perform filesystem transfers. For first startup see the [console guide](operations.md#start-the-web-console).

## Bring an agent

Choose the path according to where your agent already lives. None of these options starts a replacement runtime automatically.

- **Register** existing products without importing them. Map actual units, paths, native app URLs and shared agent IDs. Paths and service names belong to the node; never place credentials in app URLs. Check the observed scope before granting any control.
- **Create** with the native Agent Home CLI, or **Migrate from Hermes** with its Hermes extra. Select the parent Hermes home and profile, not the live session database. Run inspection, compare selected identity, context, skills and omissions, then apply into a new private directory. Review manual requirements independently. Manager does not add `--include-secrets` or `--allow-partial`. If native inspection blocks, resolve the issue or use the native migration process with an explicit, informed decision. The [Agent Home project](https://github.com/soulsteads/soulsteads-agent-home) owns import behavior.
- **Migrate from OpenClaw** with an Agent Home CLI that provides `import-openclaw`. Select the agent’s **workspace**, not the state directory containing `openclaw.json`. Inspect the proposed documents and omissions before applying into a fresh directory. The generated commands do not opt into curated memory or individual skills. Review the native report; importing a workspace does not transfer an OpenClaw session or start a replacement gateway.
- **Verify** with `soulsteads verify --no-credential-check --format text /absolute/new-home`. A zero exit code can include `needs-review`. A restored clone does not carry the original private migration receipt; preserve that receipt separately. Never take its absence as a passed migration.

## Private, committed Home backups

Use Manager on the machine that holds the **trusted, quiescent** Home. This is a recovery mechanism for a clean standalone Agent Home, not a general profile or database backup. Only use trusted operator-owned physical paths without symlink aliases or concurrent writers, including same-account writers. Use private directories (0700) and a current Git installation. Keep backup locations outside the Home. For example:

```sh
umask 077
soulsteads-agent-manager backup /srv/agents/atlas /srv/backups/atlas-001.bundle --cli /opt/bin/soulsteads
```

This runs the offline verifier, checks Git status, creates a standard Git bundle of HEAD and its reachable history, verifies the bundle, and publishes without overwriting an existing file. Save the printed SHA-256 and commit separately in trusted private storage. A checksum is not proof of who produced an archive. The bundle is **not encrypted**; store it only on private encrypted storage. Tracked history may contain sensitive data, including earlier revisions. Review it before transfer.

### Know what is and is not backed up

| Included | Not guaranteed by this backup |
| --- | --- |
| HEAD and reachable tracked history | Uncommitted and ignored files, local Git settings, other branch tips, untracked submodule content |
| A verified Git bundle and printed digest | Private migration receipts, credentials, conversations, schedules, native session stores, memory and attached services |

Dirty status blocks backup. Check workspace tracking explicitly and do not stage secrets for the backup. Protect excluded data with its owner's backup mechanism, including service databases. Never copy a running SQLite database file as a substitute. No automatic rotation or deletion takes place.

## Relocate, move between systems or rehearse a restore

1. Record the source state and rollback plan. Pause writers and create a fresh backup. For a second machine, use a separate approved transfer channel, a verified SSH key and a new private destination directory. The wizard generates an optional rsync-over-SSH step. It skips existing files; a successful transfer alone is not verification. Never use the restricted node key for file transfer.
2. On the destination, use an absolute path to a trusted, private regular bundle (0600), an **absent** new Home directory under an existing private parent, and the independently recorded digest. Use a trusted source and the same account boundaries. Do not accept an archive and its checksum from an untrusted sender.

```sh
umask 077
soulsteads-agent-manager restore /srv/backups/atlas-001.bundle /srv/agents/atlas-recovered --sha256 "$TRUSTED_DIGEST" --cli /opt/bin/soulsteads
```

3. Compare the printed commit with the original. Restore checks the digest, reserves a fresh directory, clones into it, creates a `recovered` branch, removes the local bundle remote, runs Git integrity and Home verification, and checks the digest again. It does not start anything. If interrupted or verification fails, preserve the original and any partial output. Inspect the destination before doing anything else. Never start an incomplete copy. Rehearse recovery before relying on a backup.
4. Revisit absolute paths, working directories, permissions, native credentials, tools, model routing, memory, schedules and messaging. Test a private turn before activating. Stop the previous owner before enabling any replacement connector or schedule. Update service definitions and node registrations through the owning tools. Verify the new location, runtime and an actual outcome before retiring anything. To roll back, quiesce the new owner and reconcile intervening work before reactivating the original. Manager never removes the source or flips routing.

## Test the recovery path

With `MANAGER_BIN` set to the absolute built executable and `SOULSTEADS_BIN` set to the Agent Home CLI with Hermes support, run `python3 tests/recovery.py`. This uses a synthetic profile and a private temporary directory. It proves a portable tracked definition, not live-agent activation or an automatic cross-host handover.
