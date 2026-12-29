# Manage a self-hosted Hindsight server

If several agents share a Hindsight server, enroll it once on the machine that
runs it. Manager can show whether its database is ready, who uses the service,
and where to open the Hindsight dashboard. Hindsight runs independently of Manager.

## Install a managed Linux user service

Choose **Software → Hindsight → Set up Hindsight**, then work in your own
login on the target Linux host. The browser does not collect secrets, install
software, write node policy, or grant itself service access. Do not use `sudo`.

Prepare a **separate PostgreSQL database with pgvector** for this instance. Use
a dedicated login that owns the Hindsight database and schema, and have the
database administrator make the required extension available. Manager never
initializes or migrates a PostgreSQL schema, including on first start. Prepare
the schema separately for the exact Hindsight release before starting the
unit. This installer cannot adopt or upgrade another version's database. Use a loopback PostgreSQL
listener or a remote database with `sslmode=verify-full` and a trusted CA.
For `verify-full`, place the trusted CA certificate at
`~/.soulsteads/hindsight/home/.postgresql/root.crt` **after installation and
before the first start**. Use an owner-private directory and file; the managed
service does not read the login user's `.postgresql` directory. The hostname
or IP in the PostgreSQL URL must match the server certificate.
Embedded `pg0` is not installed or supported by this workflow.

Stage `hindsight-api-slim==1.4.1` and all its Python dependencies as wheels in
an owner-private (`0700`) physical directory. Use an approved Python 3.11 or
newer and `uv`. Resolve for the target Python, OS and architecture, verify the
wheel sources, and put one exact `name==version --hash=sha256:…` pin per line in
`requirements.txt` in the wheel directory. Do not add index flags, includes,
source distributions, or wheel URLs. The required upstream universal wheel is
`hindsight_api_slim-1.4.1-py3-none-any.whl`, SHA-256
`adcb80f7d28a234daa027c2b308b9200ad6b665b67d83d2b8600a95692160ebb`.
Also pin `python-dotenv==1.2.5` to the universal wheel SHA-256
`073c49d7fb901a4825ab4a42bb8c4b18e1a13b7b920344888a6f40dc1f9ae300`.
The managed launcher disables discovery of nearby `.env` files and does not
inherit service-manager model, database, or Python settings.
For example, use `uv pip compile --generate-hashes --no-annotate --no-header`
on a trusted staging machine, with those two exact pins as the input.
Join each pin's continuation lines, review the resulting lock, and stage only
the compatible wheels. Manager pins the Hindsight wheel itself and uses your
reviewed hashes for the complete dependency set. Installation is offline.

Save the following as a private (`0600`) TOML file, replacing the examples
locally. Use a high-entropy API key and protect the database password and all
provider credentials. Do not paste values into the Manager browser or chat.

```toml
database = "postgres"
database_url = "postgresql://hindsight:REPLACE_ON_HOST@127.0.0.1:5432/hindsight"
api_key = "REPLACE_WITH_A_RANDOM_SECRET"
llm_provider = "none"
embeddings_provider = "tei"
embeddings_url = "http://127.0.0.1:8080"
```

This example uses an existing TEI endpoint and no LLM. To perform operations
that need a model, select a supported LLM and configure `llm_model`, `llm_url`
and `llm_api_key` as appropriate. The installer accepts `ollama`, `lmstudio`,
`openai`, `openai-responses`, `anthropic`, `groq` and `none` for the LLM. For
OpenAI-compatible embeddings, set `embeddings_provider = "openai"`,
`embeddings_model`, `embeddings_api_key`, and optionally `embeddings_url`.
Non-loopback model endpoints must use HTTPS. Only use providers authorized to
receive the data that you intend to store. The managed service runs the API,
not the Hindsight Control Plane or a separate MCP listener.

```sh
soulsteads-agent-manager hindsight install \
  --bundle /path/to/verified-wheels --settings /path/to/private-settings.toml \
  --uv /path/to/uv --python /path/to/python3.12 --port 8888
```

Review the returned version, port, requirements digest and paths. Repeat the
same command with `--confirm` and the returned confirmation token. A changed
review is refused. Keep the token private. The install requires a fresh
`~/.soulsteads/hindsight` and the absence of the fixed
`soulsteads-hindsight.service` definition. It does not start or enable the
service. A partial install retains its files and prevents automatic retry.
Confirmation requires a running systemd user manager that includes the exact
definition directory in its `UnitPath` and has no existing Hindsight unit or
drop-in or activation link at that name. Manager confirms that the published
definition is disabled. A shell-only `XDG_CONFIG_HOME` is not sufficient.

Before starting, have the database operator initialize the dedicated, empty
`public` schema using Hindsight 1.4.1's installed native command:
`hindsight-admin run-db-migration --schema public --embedding-dimension DIMENSION`.
Use the executable in `~/.soulsteads/hindsight/runtime/bin`, replace `DIMENSION`
with the actual dimension of the configured embedding model, and supply the
same database URL and provider settings through an owner-private environment.
Set `PYTHON_DOTENV_DISABLED=1` for this upstream command; use
`~/.soulsteads/hindsight/home` as its `HOME` if using the managed PostgreSQL CA.
Do not pass a database password or API key as a command argument. Do not run
this recipe on an existing database as an upgrade. A same-version restore
already contains the required schema; no initialization is needed for it.

```sh
soulsteads-agent-manager hindsight start
soulsteads-agent-manager hindsight status
soulsteads-agent-manager hindsight enable    # optional: start on user login
```

The service listens on `127.0.0.1`; enable does not create a system service or
enable user lingering. A started process and the loopback health result are
separate. `loopback_hindsight_healthy` means the selected port returned
Hindsight's healthy/connected response; it does **not** identify the process
that owns the listener. Before enrolling clients, independently confirm the
listener belongs to the unit (for example, compare `ss -ltnp` with
`systemctl --user show -p MainPID soulsteads-hindsight.service`). Only then
verify an authenticated request using your agent's configuration.
An absent, edited, or unavailable unit is reported separately from the
endpoint as long as the install receipt remains available and valid.

### Change settings or remove service control

To change the API key or model settings, update the private TOML and use
`hindsight configure --settings /absolute/path.toml` to preview. Repeat it
with `--confirm` and the returned token. Review which client keys will need
rotation. The command keeps a private copy of the old settings and never
restarts the unit; use `hindsight restart` separately. The database URL and
embedding provider, endpoint and model cannot be changed in-place. This avoids
starting on the wrong database or writing mismatched vectors. Keep any custom
overrides out of the managed unit. Use `hindsight stop`, `hindsight disable`,
or `hindsight uninstall --yes` as appropriate. Uninstall stops and disables
the owned unit, removes its definition, and preserves its runtime, settings,
and external PostgreSQL database. It does not delete credentials, release
files, or memory data. An uninstalled or partial install is not automatically
adopted or overwritten.

### Back up, restore, and upgrade separately

This installer does not provision PostgreSQL, restore over live data, run a
version upgrade, or roll back a migrated database. Back up the dedicated
database with supported PostgreSQL backup tools and separately protect the
private configuration, reviewed wheel lock, and install receipt. A copy of
the Manager runtime by itself is not a backup of memory.

For a logical recovery drill, stop the API to quiesce writes, take a custom
format `pg_dump` using an owner-private PostgreSQL service/credential file,
and check `pg_restore --list`. Restore with `pg_restore --exit-on-error`
into a **new empty database** with compatible PostgreSQL and pgvector. Use
separate Hindsight settings and a separate user or disposable host; verify
readiness, authentication, and the expected bank contents before changing
any clients. Never include an actual DSN or password in shell arguments.
For an upgrade, follow the upstream release and database migration guidance
on a restored copy first. Keep the source DB and old runtime until recovery
is verified. Do not point an older runtime at a database migrated by a newer
version.

## Register the API listener

In that machine's private `node.toml`, add the API listener:

```toml
[[resource]]
id = "memory"
kind = "hindsight"
port = 8888
hindsight_health = true
# agents = ["research", "support"]
# unit = "soulsteads-hindsight.service"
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
memory-bank permissions, or recovery of an individual job. Fleet monitoring does
not read memory contents, store Hindsight secrets, or assume installation or
database administration rights. Update Manager and the enrolled helper before
enabling this policy.

See [Hindsight's monitoring reference](https://hindsight.ai/oss/developer/monitoring)
and [self-hosted installation guide](https://hindsight.ai/oss/developer/installation).
