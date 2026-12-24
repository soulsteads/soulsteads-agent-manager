# Manage credentials in Vault

Open **Vault** in the Agent Manager console. On first use, choose a separate passphrase of at least 12 UTF-8 bytes. Keep the passphrase available to the operator who reopens the vault. Manager stores credentials in encrypted age containers in the private `vault.db` state file.

Use **Add credential** to store an API secret or an SSH private key under an operator label. Paste a complete unencrypted SSH private key into the masked entry field. Manager parses the key locally, encrypts the value and displays its public fingerprint. A credential page shows the label, type, fingerprint where available, and last update. Use **Rotate** to replace the value under the same entry, or **Delete** to remove an entry after revoking its SSH approvals.

Access Vault through Manager's loopback console or the documented private SSH tunnel. Unlocking enables the current signed-in tab for up to 15 minutes. **Lock vault** or **Sign out** closes that access promptly when Manager is reachable. A lost connection leaves the session bounded by its original expiration. A new unlock replaces the previous unlock session. A restart begins locked. The access key and the vault passphrase serve separate purposes.

## Open Model Router already signed in

This adapter is for Manager and Router dashboards on the same trusted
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

Do not expose either launch endpoint through a proxy. Remote Vault-backed
launches are not supported. Router links without this binding still open
normally.

For development, build both repositories and run `python3 -B tests/router_login.py`
with `MANAGER_BIN`, `ROUTER_BIN`, and `ROUTER_SOURCE` set to absolute paths.
Use Playwright Chromium (or set `NODE_PATH` and `CHROMIUM_BIN` for a local
installation). The fixture uses synthetic credentials and disposable local
state; it checks the locked-Vault case and actual desktop and mobile-width
browser navigation.

## Open a companion app already signed in

After unlocking, **Vault → Dashboard sign-ins** shows registered dashboards, the
label of a linked credential, and what is missing. “Credential linked” only
means the entry exists; it does not mean the service has accepted its key.
A registered dashboard does not import, discover or copy its credentials.
Save the key as an API secret, copy its credential ID, then explicitly pin it
to the registered app. A new entry will not silently replace a missing pinned
credential.

Skillstore, Workboard, and Messaging Private Workspace use the same private
handoff when the companion build supports it. Use the companion's operator
instructions to enable its launch socket and authorize the exact Manager
origin. Use distinct ports on `127.0.0.1`, the same trusted OS user, and a
private `launch.sock` as above. Don't point a binding at a chat widget, an
embedded application, or a remote machine.
Use Manager's direct `http://127.0.0.1:PORT` console on that same machine.
When Manager is configured behind an HTTPS reverse proxy, these companion
links are available for manual sign-in only.

Save that app's own dashboard access key as an API secret in Vault, then add
`vault_launch` to its local application entry. For example:

```toml
[[app]]
node = "my-machine"
resource = "skillstore"
name = "Skillstore"
url = "http://127.0.0.1:4020/"
vault_launch = { product = "skillstore", credential = "00000000-0000-0000-0000-000000000000", socket = "/run/user/1000/skillstore-console/launch.sock" }
```

Set `product` to `skillstore`, `workboard`, or `messaging` and use the exact
Vault credential ID and socket path for that application. The destination must
be that product's dashboard root (`/`). Do not combine `vault_launch` with the
older Router-specific fields. Leaving the binding out keeps manual sign-in.

With Vault unlocked, select **Open**. The browser receives a one-time ticket,
not the access key. The companion decides whether to accept the key and what
the resulting session can access; Vault does not change the app's permissions.
If support is missing, the credential is rejected, or the socket cannot be
trusted, Manager cannot sign in for you. Use **Open in new tab** from the
link's context menu to sign in manually.

For the stable Skillstore dashboard, use a matching Skillstore build that
exposes `X-Skillstore-Launch: tab-v1` to Manager on successful redemption.
Manager puts the ticket in the landing fragment, not the query string;
Skillstore clears the fragment on load and claims the launch in that tab.
If the handshake is missing or does not match, use manual sign-in.

For development, `python3 -B tests/vault_app_launch.py` exercises Manager's
private issuer transport against synthetic peers. Run it with `MANAGER_BIN`
set to the absolute path of a Vault-enabled build.
Set `VAULT_DASHBOARD_BROWSER=1` with Playwright Chromium installed to also
check the Dashboard sign-ins UI at narrow and desktop widths. Set
`VAULT_DASHBOARD_ONLY=1` too if the test environment cannot bind Unix sockets;
that verifies the view, not the issuer transport.
Set `VAULT_LAUNCH_BROWSER=1` with Playwright Chromium to exercise the Manager
launch flow with synthetic Skillstore and Workboard redemption responses.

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

For rotation, authorize the replacement public key on the remote node first. Rotate the stored private key and recheck the machine before removing the old public key from the node. **Revoke** removes Manager's approval and drops active vault-backed connections. A remote operation already received by the helper can still complete. Review Activity and the target before retrying an uncertain action. To remove the public key's remote access, update the remote authorized keys separately.

Changing the configured host, user, port or host key invalidates the previous approval. Revoke it and review the new settings before approving again. Removed targets remain visible for revocation. An opted-in machine stays unavailable to a tab with a locked vault or missing approval. Existing SSH machines outside `[machine.vault_ssh]` still use their configured SSH aliases.

Storage preserves the previous reading when Vault access prevents a check. A real connection or helper failure during an approved check is recorded separately. Service actions refused before dispatch leave Activity unchanged.

## Back up the encrypted store

Stop Manager before copying `vault.db` to a trusted private backup destination. Keep the passphrase separate from the backup copy. Restore to a private Manager state directory with mode `0600` on the database and start Manager to unlock and review the restored approvals. A backup captures the credentials that existed when the copy was made. Revoke or rotate a credential at its issuing service when its access needs to end.

The standard build includes Vault. A source build with `cargo build --release --locked --no-default-features` keeps the rest of Manager available and disables connections for vault-enrolled SSH targets. Switch back to a standard build to unlock the existing store and use those targets.

## Connect a self-hosted Vaultwarden account

Provider connections currently support a self-hosted Vaultwarden account with the official Bitwarden CLI 2026.11.2 Linux x86-64 standalone executable. Manager requires a physical Linux `tmpfs` at `/dev/shm` for the temporary CLI profile. Local credentials and SSH remain available where the provider runtime is unavailable. Use a dedicated provider account with access limited to the items intended for Manager. In Vaultwarden, **Settings → Security → Keys → View API key** shows its personal client ID and client secret. Record the account UUID from `user.<account UUID>` for configuration. Keep the client secret and that account's master passphrase available for fresh entry in the private Manager console. Manager's local vault passphrase is separate.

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
cli_sha256 = "35b8adf1738aae8a3887513617855cd6fde7396770e073b1d85018fd52edad26"
# Include only for a self-hosted instance whose CA requires explicit trust.
# ca_file = "/owner/ca/vault-ca.pem"

[[provider.item]]
id = "aaf96f65-dd96-4142-9b6b-25987708a36f"
kind = "ssh_private_key"
```

Pin the HTTPS DNS hostname and the exact destination IP. The CLI verifies the origin's certificate using its normal trust chain or the separately configured CA. Configure each exact provider item UUID before reviewing it. Manager supports `api_secret` from the Password field of a native Login item and `ssh_private_key` from a native SSH Key item. The CLI syncs the provider account's encrypted data. Manager requests an exact configured item without displaying the account contents in the console. Run `check-inventory` and restart Manager after changing the policy.

Unlock the local Vault, find **Provider connections**, and review the hostname before choosing **Connect**. Enter the personal client secret and the provider master passphrase. In **Inspect item**, enter the approved UUID and type. Review the source and choose a local label to save an encrypted copy. Use **SSH bindings** separately to approve the imported SSH key for a pinned machine. No provider operation changes SSH accounts, machine grants or authorized keys.

Encrypted copies remain available through the existing local vault when their provider connection ends. **Disconnect** ends the provider session and discards temporary CLI state. **Revoke import** deletes the usable sealed value and removes its Manager SSH bindings. After changing a provider item, select **Refresh from provider**, review the exact replacement and confirm. A bound SSH refresh closes active leases so subsequent calls use the new key. Authorize the replacement public key at the destination first.

When inspection or confirmation completes a provider sync and finds the item in Trash or permanently deleted, Manager refuses the import and revokes any existing local copy and its SSH bindings. An interrupted sync leaves the last reviewed copy intact. Restoring an item in Vaultwarden leaves its former local copy revoked. To use the restored item, delete the revoked record, approve a new import and separately approve its SSH binding. Change the issuing service itself to revoke access outside Manager.

Provider connections last up to five minutes within the current Vault unlock. Manager clears their private CLI profiles on disconnect, lock or expiry. On abrupt exit, temporary state can remain in this instance's memory-backed directory until restart or reboot. The host's swap configuration can affect memory-backed files. Keep the Manager account and its host restricted to trusted operators.

The first provider import upgrades the encrypted database format. An earlier Manager build will refuse to use this upgraded vault. Ordinary machines and Manager pages remain available. Restore the current build to access it again, or restore a private pre-upgrade database backup while Manager is stopped.
