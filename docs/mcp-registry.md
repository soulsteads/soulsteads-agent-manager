# Track MCP servers across machines

Open **MCP Registry** in Agent Manager to see which enrolled machines report
each Model Context Protocol (MCP) server, how clients connect, and which agents
use it. The same server ID can appear on different machines. Search by server,
machine, transport, unit or agent, or narrow the view with the machine and group
filters. Refresh to get a new observation.

## Register a server

The owner of each enrolled machine adds one entry per server to its private
[node policy](operations.md#node-helper):

```toml
[[resource]]
id = "search"
kind = "mcp"
mcp_transport = "streamable-http"
port = 8765
agents = ["atlas"]
# unit = "search-mcp.service"

[[resource]]
id = "notes"
kind = "mcp"
mcp_transport = "stdio"
agents = ["atlas"]
```

### Choose the transport

| Transport | Registration |
| --- | --- |
| `stdio` | May be registered without a port or a service. Manager does not launch client-run servers. |
| `streamable-http` | May include an optional TCP check of the exact IPv4 loopback port. |
| `sse` (legacy) | Same optional TCP port check. |

A local systemd user `unit` is optional for any transport. The helper can query it with read-only `systemctl --user show`; registration cannot grant service controls.

## Read the inventory

**Configured only** means the host reports the registration without a service or
port observation. An open port or running unit is evidence about that listener
or unit, not a successful MCP handshake. **Inventory unavailable** means the
machine did not report current data, not that its MCP servers stopped. This
registry does not scan hosts, parse agent config files, connect to public MCP
addresses, read secrets, launch MCP servers, or list or invoke MCP tools. IDs
and agent names are fleet metadata, so don't use them to store secrets.

Update Manager and each enrolled helper before enabling MCP registrations.
Machines without registrations continue to report their normal inventory.

For the transport definitions, see the [MCP transport specification](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports).
