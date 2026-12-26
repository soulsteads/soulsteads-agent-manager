# Manage a self-hosted Hindsight server

If several agents share a Hindsight server, enroll it once on the machine that
runs it. Manager can show whether its database is ready, who uses the service,
and where to open the Hindsight dashboard. Hindsight runs independently of Manager.

## Register the API listener

In that machine's private `node.toml`, add the API listener:

```toml
[[resource]]
id = "memory"
kind = "hindsight"
port = 8888
hindsight_health = true
# agents = ["research", "support"]
# unit = "hindsight.service"
# control = true
```

Replace the example port and unit with your actual values. Leave `control` off
to monitor only. If Hindsight runs as a systemd user service, the host owner
can opt into Manager's existing start, stop, and restart controls by specifying
that exact unit and setting `control = true`. This does not grant Docker engine
access. If you manage Hindsight in Docker or Podman, the port check still works
with a locally published API port; leave the unit unset unless the host
operator already manages it via a systemd user unit.

## Link the dashboard

In Manager's `fleet.toml`, optionally link the Control Plane. Use a URL your
browser can reach, not a node-local URL unless Manager, Hindsight, and your
browser are on the same machine:

```toml
[[app]]
node = "lab"
resource = "memory"
name = "Hindsight dashboard"
url = "http://127.0.0.1:9999"
```

See [Application registration](operations.md#connect-native-applications). The dashboard
handles its own sign-in; Manager does not forward Vault credentials.

## Interpret readiness

Manager checks the fixed, unauthenticated `GET /health` on IPv4 loopback.
A ready badge requires HTTP 200 and Hindsight's healthy/connected JSON.
A listening port with no matching response appears under **Hindsight readiness
findings**. This checks database readiness, not model access, worker queues,
memory-bank permissions, or recovery of an individual job. Manager does not read
memory contents, store Hindsight secrets, install Hindsight, or run database
upgrades. Update Manager and the enrolled helper before enabling this policy.

See [Hindsight's monitoring reference](https://hindsight.ai/oss/developer/monitoring)
and [self-hosted installation guide](https://hindsight.ai/oss/developer/installation).
