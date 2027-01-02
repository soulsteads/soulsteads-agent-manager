# Manage credentials in Vault

Vault lets the operator keep approved API secrets and SSH login keys outside individual agent settings. Manager stores the values in encrypted age containers in its private `vault.db` state file.

## Set up and use Vault

1. Open **Vault** in the console.
2. On first use choose a separate passphrase of at least 12 UTF-8 bytes.
3. Keep it available to the operator who needs to reopen the vault.

Use **Add credential** to store an API secret or an SSH private key under an operator label. Paste a complete unencrypted SSH private key into the masked entry field. Manager parses the key locally, encrypts the value and displays its public fingerprint. A credential page shows the label, type, fingerprint where available, and last update. Use **Rotate** to replace the value under the same entry, or **Delete** to remove an entry after revoking its SSH approvals.

### Unlock and lock

Access Vault through Manager's loopback console or the documented private SSH tunnel. Unlocking enables the current signed-in tab for up to 15 minutes. **Lock vault** or **Sign out** closes that access promptly when Manager is reachable. A lost connection leaves the session bounded by its original expiration. A new unlock replaces the previous unlock session. A restart begins locked. The access key and the vault passphrase serve separate purposes.

## Open Model Router already signed in

This first adapter is for Manager and Router dashboards on the same trusted
machine, opened in a local browser. In Vault, save the Router **dashboard
operator key** as an API secret, then copy the credential ID from its card.
An inference or legacy status key cannot sign in.

Set `SOULSTEADS_ROUTER_DASHBOARD_MANAGER_ORIGIN` in Router to the exact
Manager origin, for example `http://127.0.0.1:7310`. Keep the Router console
on its own loopback port in key or both authentication mode. In Manager's
private `fleet.toml`, add the credential ID to the existing local app binding:

```toml
[[app]]
node = "my-machine"
resource = "model-router"
name = "Model Router"
url = "http://127.0.0.1:4012/dashboard"
router_dashboard_key = "00000000-0000-0000-0000-000000000000"
router_dashboard_socket = "/run/user/1000/router-console/launch.sock"
```

Replace the IDs, ports, and socket path with yours, then restart Manager and
Router. Use a Router build that creates `launch.sock` inside its dashboard state
directory. Both services must run as the same trusted OS user, and the socket
must be in a private directory. Its ancestors must be real directories protected
from replacement by other users (root-owned sticky directories are allowed).
If a binding has a key but no socket setting, its link opens for manual sign-in.
If a configured socket is unavailable or untrusted, Manager does not fall back to TCP.
Unlock Vault and click the app's normal **Open** link. Manager sends the key only
through the private socket; the browser exchanges a short-lived ticket for the normal
Router session. Neither appears in the URL. Use **Open in new tab** from
the link's context menu for normal manual sign-in. Locking Vault prevents
new launches; existing Router sessions end when you sign out there.

Do not expose either launch endpoint through a proxy. When Manager is configured
with an HTTPS proxy origin, Router links open for manual sign-in only and the
Manager launch endpoint is unavailable. Remote Vault-backed launches need
separate product-specific support. Other apps and Router links without this
binding still open normally.

For development, build both repositories and run `python3 -B tests/router_login.py`
with `MANAGER_BIN`, `ROUTER_BIN`, and `ROUTER_SOURCE` set to absolute paths.
Use Playwright Chromium (or set `NODE_PATH` and `CHROMIUM_BIN` for a local
installation). The fixture uses synthetic credentials and disposable local
state; it checks the locked-Vault case and actual desktop and mobile-width
browser navigation.

## Add a machine from the console

### Prepare a new Linux host

**Do not use this preview on a live host.** Independent qualification of owner-session revocation, concurrent authorization-file changes, interruption recovery and distributed-helper provenance is still outstanding. A successful quick preflight is not proof of those properties.

Use a private Manager console with Vault enabled. The host needs a reachable SSH server, a non-root account you administer with a private home directory and an existing key-based login. Obtain the server’s **host public key** from its trusted console or owner. Check its fingerprint independently. Your **login private key** authenticates you to the account. Do not put it in the host public key field.

1. Unlock **Vault**. Open **Machines → Add machine**, choose a machine ID, enter the host, account, SSH port and verified host key, then save. The machine appears immediately.
2. Choose **Open Vault → Add credential**. Give the credential a name and select **Generate a dedicated SSH key**. Manager stores the new Ed25519 private key in Vault.
3. Choose **Review binding** for the new machine. Check the SSH identity, host fingerprint and dedicated credential before approving. The machine can appear offline until its helper is installed.
4. Choose **Prepare host** on that binding. Check the helper version and both fingerprints. Expand **Stage optional packages** to select releases for this installation. Each selection permits an installation into a new versioned directory. Leave the list empty for inventory only.
5. Paste the existing login key into the masked setup field. This requires an unencrypted OpenSSH private key. Prefer a temporary setup login key. Manager uses this key only for setup and does not store it in Vault. Confirm **Install restricted helper**.
6. Look for **Restricted SSH inventory verified** and refresh **Machines**. The normal connection now uses the dedicated key. If you authorized a temporary login key, the host owner can remove that key after checking access.
7. In **Software**, select the machine, check each staged package, review its destination, confirm once, then check the receipt again. Messaging, Workboard, Router, Harness, Gateway and Forge also report binary presence after a refresh. ACP and Computer use the package receipt. Configuration and service startup are separate.

The console copies its running Linux executable, so the target must support the same CPU architecture and runtime libraries. The console needs OpenSSH tools and, for packages, HTTPS access to the pinned GitHub releases through `/usr/bin/curl`. The remote account needs a standard Linux shell, coreutils and an executable home filesystem. Use an owner-only `.ssh` directory and `authorized_keys` file. The home path must contain only letters, digits, slashes, underscores, dots and hyphens.

### Discover Docker containers

During **Prepare host**, set **Docker discovery** to **Rootless** for the remote account’s `/run/user/<uid>/docker.sock` or **System** for `/run/docker.sock`. Leave it **Off** to skip Docker. Only select an engine that the account is already trusted to access. The helper uses the remote account’s UID and grants observation only.

After setup, open **Containers** and select the machine. Check **Machine coverage** for the engine status. A verified SSH connection alone does not establish Docker availability. The inventory includes stopped containers. Lifecycle actions need separate grants on the owning host.

### Prepare the Workboard dashboard

If the account uses systemd user services, select **Workboard** and **Prepare a Workboard user service** during initial setup. Manager writes `~/.config/systemd/user/soulsteads-managed-workboard.service`. The unit uses the selected release, listens on `127.0.0.1:7878` and requires an existing board at `~/.soulsteads-node/workboard/workboard.sqlite3`. Keep the option off if you already use a different board, port or service.

Install the package in **Software**. The host owner still needs to initialize that database with Workboard, retain the initial key and start the unit through their user service manager. Manager observes the unit and port. A listening port alone cannot identify the application. Preparing the unit never creates a board, issues keys, enables the service or starts it.

### Recover an interrupted setup

An interrupted setup has an uncertain outcome. If `~/.soulsteads-node/authorization.pending` exists, setup refuses another attempt. The host owner should compare its proposed line with `~/.ssh/authorized_keys`, reconcile any incomplete line while preserving unrelated edits and remove the marker only after confirming the intended state. The append lock is advisory. Pause other editors during recovery.

For the disposable host test, supply `MANAGER_HELPER_SHA256` from the reviewed build manifest separately from `MANAGER_BIN`. The test checks both the local binary and installed helper against that digest. The transfer checksum alone establishes no build provenance.

Do not retry automatically or assume that a failed response means no changes occurred. Concurrent authorization-file edits, preservation of unrelated entries after interruption, and retry safety have not yet been independently qualified. Keep this preview out of live-host use until those checks pass. A failed transfer can leave verified archives under `~/.soulsteads-node/archives`. The dedicated login is authorized only after the helper and policy are published.

The account holds one setup under `~/.soulsteads-node`. Its `manager` executable reads the private `node.toml` policy. Its dedicated public key in `~/.ssh/authorized_keys` is restricted to that command. There are no service control grants. Revoking a binding in Vault ends Manager’s access. To retire the login on the host, remove its matching restricted entry there as well. Preserve other login keys.

### Use a previously prepared helper

If the host owner already configured the [restricted node helper](operations.md#additional-machines), use its existing machine ID and verified host key. In Vault add or select the dedicated SSH credential whose public half the owner authorized. Approve the binding and check **Machines**. Skip **Prepare host**.

The hostname or IP identifies the machine in the console; the stable ID still links its policies and receipts. Manager never uses ordinary SSH identities as a fallback for these enrollments. Browser enrollments are saved separately in the private Manager state directory as `enrolled-machines.json`; include it with the fleet configuration backup. It stores only connection details and **public** host pins. Private keys are only in the encrypted Vault, not in enrollment records. Remove an enrollment from that file while Manager is stopped (keep a backup), then revoke the separate binding in Vault.

## Approve an SSH credential for a machine

1. Configure the [remote node helper and restricted authorized key](operations.md#additional-machines). Obtain the host public key from a trusted operator or trusted machine channel. The SSH key you add to Vault must have its corresponding public key authorized for the helper's restricted command.
2. In Manager's private `fleet.toml`, keep the machine's existing ID and SSH alias. Add its exact SSH connection settings and the trusted host public key to its machine entry. Replace the example values.

   ```toml
   [[machine]]
   id = "lab"
   ssh = "lab"

   [machine.vault_ssh]
   host = "lab.example.com"
   port = 22
   user = "manager"
   host_key = "ssh-ed25519 REPLACE_WITH_TRUSTED_PUBLIC_KEY_BLOB"
   ```

3. Run `check-inventory` and restart Manager to load the configuration. Open **Vault**, unlock it, and find **SSH bindings**. Review the machine, login and pinned host fingerprint. Choose the credential and approve the binding.
4. Check the machine in **Agent inventory** from that tab. Manager uses a temporary private OpenSSH agent and the configured host pin for calls to the existing restricted helper. The remote machine owner controls which resource operations the helper grants. Other enrolled vault credentials and the ordinary SSH identity files are outside this machine's vault connection.

### Rotate or revoke an SSH credential

For rotation, authorize the replacement public key on the remote node first. Rotate the stored private key and recheck the machine before removing the old public key from the node. **Revoke** removes Manager's approval and drops active vault-backed connections. A remote operation already received by the helper can still complete. Review Activity and the target before retrying an uncertain action. To remove the public key's remote access, update the remote authorized keys separately.

### If the machine changes or becomes unavailable

Changing the configured host, user, port or host key invalidates the previous approval. Revoke it and review the new settings before approving again. Removed targets remain visible for revocation. An opted-in machine stays unavailable to a tab with a locked vault or missing approval. Existing SSH machines outside `[machine.vault_ssh]` still use their configured SSH aliases.

Storage preserves the previous reading when Vault access prevents a check. A real connection or helper failure during an approved check is recorded separately. Service actions refused before dispatch leave Activity unchanged.

## Back up the encrypted store

Stop Manager before copying `vault.db` to a trusted private backup destination. Keep the passphrase separate from the backup copy. Restore to a private Manager state directory with mode `0600` on the database and start Manager to unlock and review the restored approvals. A backup captures the credentials that existed when the copy was made. Revoke or rotate a credential at its issuing service when its access needs to end.

The standard build includes Vault. A source build with `cargo build --release --locked --no-default-features` keeps the rest of Manager available and disables connections for vault-enrolled SSH targets. Switch back to a standard build to unlock the existing store and use those targets.

## Connect a self-hosted Vaultwarden account

Provider connections currently support a self-hosted Vaultwarden account with the official Bitwarden CLI 2026.11.2 Linux x86-64 standalone executable. Manager requires a physical Linux `tmpfs` at `/dev/shm` for the temporary CLI profile. Local credentials and SSH remain available where the provider runtime is unavailable. Use a dedicated provider account with access limited to the items intended for Manager. In Vaultwarden, **Settings → Security → Keys → View API key** shows its personal client ID and client secret. Record the account UUID from `user.<account UUID>` for configuration. Keep the client secret and that account's master passphrase available for fresh entry in the private Manager console. Manager's local vault passphrase is separate.

### Configure the provider on the host

Place the pinned executable in a trusted private or system-installed path and verify its approved archived binary checksum. Put `vault-providers.toml` in the private Manager state directory with mode `0600`. Replace the example addresses, paths, UUIDs and item kinds. The executable and certificate paths must be absolute, with non-writable-to-others physical parents and trusted ownership.

```toml
[[provider]]
id = "lab-vault"
label = "Lab Vaultwarden"
kind = "vaultwarden"
origin = "https://vault.example.com"
address = "192.0.2.10"
account_id = "65bf2f7c-f208-4b09-80ad-6c8ce643ec1c"
cli = "/owner/bin/bw"
cli_sha256 = "REPLACE_WITH_VERIFIED_SHA256"
# Include only for a self-hosted instance whose CA requires explicit trust.
# ca_file = "/owner/ca/vault-ca.pem"

[[provider.item]]
id = "aaf96f65-dd96-4142-9b6b-25987708a36f"
kind = "ssh_private_key"
```

Pin the HTTPS DNS hostname and the exact destination IP. The CLI verifies the origin's certificate using its normal trust chain or the separately configured CA. Configure each exact provider item UUID before reviewing it. Manager supports `api_secret` from the Password field of a native Login item and `ssh_private_key` from a native SSH Key item. The CLI syncs the provider account's encrypted data. Manager requests an exact configured item without displaying the account contents in the console. Run `check-inventory` and restart Manager after changing the policy.

### Connect and import an exact item

Unlock the local Vault, find **Provider connections**, and review the hostname before choosing **Connect**. Enter the personal client secret and the provider master passphrase. In **Inspect item**, enter the approved UUID and type. Review the source and choose a local label to save an encrypted copy. Use **SSH bindings** separately to approve the imported SSH key for a pinned machine. No provider operation changes SSH accounts, machine grants or authorized keys.

### Refresh, disconnect or revoke an import

Encrypted copies remain available through the existing local vault when their provider connection ends. **Disconnect** ends the provider session and discards temporary CLI state. **Revoke import** deletes the usable sealed value and removes its Manager SSH bindings. After changing a provider item, select **Refresh from provider**, review the exact replacement and confirm. A bound SSH refresh closes active leases so subsequent calls use the new key. Authorize the replacement public key at the destination first.

When inspection or confirmation completes a provider sync and finds the item in Trash or permanently deleted, Manager refuses the import and revokes any existing local copy and its SSH bindings. An interrupted sync leaves the last reviewed copy intact. Restoring an item in Vaultwarden leaves its former local copy revoked. To use the restored item, delete the revoked record, approve a new import and separately approve its SSH binding. Change the issuing service itself to revoke access outside Manager.

### Session limits and recovery

Provider connections last up to five minutes within the current Vault unlock. Manager clears their private CLI profiles on disconnect, lock or expiry. On abrupt exit, temporary state can remain in this instance's memory-backed directory until restart or reboot. The host's swap configuration can affect memory-backed files. Keep the Manager account and its host restricted to trusted operators.

The first provider import upgrades the encrypted database format. An earlier Manager build will refuse to use this upgraded vault. Ordinary machines and Manager pages remain available. Restore the current build to access it again, or restore a private pre-upgrade database backup while Manager is stopped.
