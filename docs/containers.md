# Observe and control Docker containers

Use **Containers** to inspect Docker inventory on enrolled machines. Start with observation; add lifecycle permissions only for the exact containers you intend to control.

- Filter by group, machine, lifecycle or access, or search by name, image or ID.
- Open a container to see its owner, full copyable ID, image ID, health and lifecycle timestamps.
- Expand **Machine coverage** to see when each engine was checked.

Manager discovers created, running and stopped containers when you open the
page. Set **Automatic inventory refresh in seconds** in Manager product
settings to keep the visible list current. Zero disables polling. Automatic
reads wait for confirmations and pending actions. Use **Refresh** for an
immediate check. Discovery never grants control over a new ID.

Manager shows up to the latest 200 containers per machine and reports incomplete results. Last known readings are read only.

## Enroll one engine on an existing machine

Use a Containers-capable Manager locally and on each enrolled SSH node. An SSH node uses the installed executable in the [existing restricted command and pinned SSH connection](operations.md#additional-machines). On the owning machine, choose one trusted Unix socket serving Docker Engine API 1.44, supported by Docker Engine 25 and later releases whose API range includes 1.44. The helper account needs permission to connect. Access to a rootful Docker socket is privileged. The Manager grants below govern what the helper exposes through the console.

Run the following steps on the owning machine as the same Unix account that runs the installed helper. For a local machine, use the Manager service account and the active path configured for that machine. For SSH, use the account, executable and policy path from the machine’s restricted command.

### Prepare a private policy

Make a private staging copy next to the active [node policy](operations.md#node-helper). Use mode `0600` for the file and mode `0700` for its containing directory. Both must belong to the helper account. Use an absolute path with no symlinks and a policy file with a single hard link. Each directory on the path must belong to root or the helper account, with group and other writes blocked. A root-owned sticky ancestor such as `/tmp` on Linux is allowed.

Preserve the existing entries and add the following section. Replace the socket with the actual absolute path on this machine. **Setup → Enroll Docker containers** shows the same steps in the console.

```toml
[docker]
observe = true
socket = "/run/docker.sock"
```

This enables read-only inventory. The owner can omit the section or set `observe = false` with no controls to disable Docker for this machine.

### Check the staged policy and engine

Set `manager` to the absolute executable path, `machine` to the existing machine ID and `policy` to the absolute path of the staging copy. Run both commands as the helper account.

```sh
manager=/path/to/installed/soulsteads-agent-manager
machine=local
policy=/path/to/private/staged-node.toml
"$manager" check-policy "$machine" "$policy" &&
printf '{"op":"docker","node":"%s","request":{"kind":"inventory"}}\n' "$machine" |
  "$manager" node "$policy"
```

`check-policy` validates policy structure and grants. The second command reads Docker inventory through the installed helper and checks the policy path, permissions and engine access. Require the expected machine ID and `"ready"` at `response.report.status` before installing the policy. A `policy_unavailable` status calls for checking ownership, permissions and the physical path. For `permission_denied` or `unavailable`, check socket access as the helper account and confirm the engine is running.

### Activate and verify observation

Keep a private copy of the former policy and install the staging copy at the configured path. Set `policy` to that exact active path and repeat the read-only check. Then open **Containers**, select **Refresh**, and expand **Machine coverage** to confirm the owning machine is reporting. Complete this observation check before adding lifecycle grants.

## Enable a lifecycle action

Open the intended container in the verified inventory and copy its full 64-character lowercase hexadecimal ID. Add one grant per intended container in a new staging copy. A replacement container has a new ID even when it retains the same name and image. The owner reviews and grants any new ID separately.

```toml
[[docker.control]]
id = "REPLACE_WITH_CONTAINER_ID"
actions = ["start", "stop", "restart"]
```

Repeat the staged and active inventory checks for the revised policy. In Containers, confirm the exact ID shows the intended actions for its current lifecycle state. Upgrade an older SSH helper before enrolling that machine. To roll back to a helper that predates Docker enrollment, restore the former policy before replacing the binary.

## Understand confirmations and receipts

| Observed lifecycle | Available action if granted |
| --- | --- |
| Created or exited | Start |
| Running | Stop or restart |
| Other | Read only |

 Each confirmation names the owning machine, the current container and its exact ID. Docker uses the container’s configured stop settings. Manager checks the grant, Docker engine and observed state again before dispatch. Docker can resolve an absent ID as a name, so Manager also checks for a name matching the ID before sending the action. Docker checks and lifecycle actions are separate API calls. Coordinate concurrent Docker administration on a managed engine.

### Read the result safely

Activity records one ticket for an admitted request. **Verified by Docker** means the same ID was observed running with a changed start timestamp or exited with a changed finish timestamp. Check the workload separately for readiness. A lost connection, timeout or inconclusive readback can leave the outcome **Unconfirmed**. Check the exact ticket in Activity, refresh the inventory and verify the effect directly on the owning engine. Manager sends each request once and refuses a new ticket for the same unconfirmed action against the same observation.
