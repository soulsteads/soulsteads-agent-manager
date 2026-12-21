#!/usr/bin/env python3
"""Run inside a disposable mount/PID sandbox with /mnt/fixture (0700).

Use a non-root account with a fixture-owned home at /mnt/fixture/home and
OpenSSH available. MANAGER_BIN, SKILLSTORE_ARTIFACT, NODE and CHROMIUM_BIN
must be absolute. The SSH server binds IPv4 loopback on an ephemeral port.
No existing authorized_keys, user service manager or installed registry is used.
"""
import hashlib
import os
from pathlib import Path
import secrets
import shlex
import shutil
import socket
import subprocess
import sys

import ssh_fleet as fixture


ROOT = fixture.SANDBOX
HOME = ROOT / "home"
manager = fixture.binary("MANAGER_BIN")
artifact = fixture.binary("SKILLSTORE_ARTIFACT")
node = fixture.binary("NODE")
assert os.getuid() and os.environ["HOME"] == str(HOME)
os.umask(0o077)
assert ROOT.stat().st_mode & 0o777 == 0o700
assert not (ROOT / "remote.toml").exists()
mode = sys.argv[1] if len(sys.argv) > 1 else "vault"
assert mode in ("vault", "ordinary", "unix-unavailable")
for name in ("stage", "bin", "registries", "state"):
    (ROOT / name).mkdir(mode=0o700)
for name in ("host", "client"):
    fixture.run("fixture key generation", [
        fixture.tool("ssh-keygen"), "-q", "-N", "", "-t", "ed25519", "-f", ROOT / name,
    ])
host_pub = " ".join((ROOT / "host.pub").read_text().split()[:2])
client_pub = " ".join((ROOT / "client.pub").read_text().split()[:2])
with socket.socket() as server:
    server.bind((fixture.LOOPBACK, 0))
    port = server.getsockname()[1]
q = fixture.quoted
cmd = shlex.join([str(manager), "node", str(ROOT / "remote.toml")])
authorized = HOME / "authorized"
authorized.write_text(f'from="127.0.0.1",restrict,command={q(cmd)} {client_pub}\n')
(ROOT / "sshd_config").write_text(f"""AddressFamily inet
Port {port}
ListenAddress 127.0.0.1
HostKey {q(ROOT / 'host')}
AuthorizedKeysFile {q(authorized)}
PidFile {q(ROOT / 'ssh.pid')}
AllowUsers {fixture.USER}
AuthenticationMethods publickey
PasswordAuthentication no
KbdInteractiveAuthentication no
PermitEmptyPasswords no
UsePAM no
StrictModes yes
DisableForwarding yes
PermitTTY no
UseDNS no
""")
# An ordinary alias has a valid synthetic credential. A vault target must not fall back to it.
(ROOT / "known_hosts").write_text(f"[127.0.0.1]:{port} {host_pub}\n")
(ROOT / "ssh_config").write_text(f"""Host {fixture.ALIAS}
 HostName 127.0.0.1
 User {fixture.USER}
 Port {port}
 IdentityFile {ROOT / 'client'}
 GlobalKnownHostsFile none
 UserKnownHostsFile {ROOT / 'known_hosts'}
""")
(ROOT / "key").write_text(secrets.token_hex(32))
fleet = f"""[[machine]]
id='fixture-remote'
ssh='{fixture.ALIAS}'
"""
if mode != "ordinary":
    fleet += f"""
[machine.vault_ssh]
host='127.0.0.1'
port={port}
user='{fixture.USER}'
host_key={q(host_pub)}
"""
(ROOT / "fleet.toml").write_text(fleet)
profile = ROOT / "sample-home"
profile.mkdir()
(profile / "soulsteads.json").write_text("{}")
marker = ROOT / "marker"
marker.touch()
checker = ROOT / "check-home"
checker.write_text(f'''#!/bin/sh
set -eu
[ "$#" = 3 ] && [ "$1" = verify ] && [ "$2" = --no-credential-check ] && [ "$3" = {profile} ]
printf 'verified fixture arguments\n' > {ROOT / "check-output"}
''')
checker.chmod(0o700)
stage = ROOT / "stage/skillstore"
shutil.copyfile(artifact, stage)
stage.chmod(0o500)
digest = hashlib.sha256(stage.read_bytes()).hexdigest()
executable = ROOT / "bin/skillstore"
registry = ROOT / "registries/demo"
resources = "\n".join(
    f"[[resource]]\nid='sample-{kind}'\nkind='{kind}'\n" +
    ("port=7810\n" if kind == "manager" else
     f"path={q(profile)}\ncli={q(checker)}\n" if kind == "home" else
     f"path={q(registry if kind == 'skillstore' else marker)}\n")
    for kind in ("manager", "home", "messaging", "router", "gateway", "workboard", "harness", "forge", "skillstore")
)
(ROOT / "remote.toml").write_text(f"""id='fixture-remote'
{resources}
[skillstore_install]
artifact={q(stage)}
artifact_sha256='{digest}'
executable={q(executable)}
registry={q(registry)}
reviewer='fixture-reviewer'
state={q(ROOT / 'state')}
""")
with fixture.ssh_server(fixture.tool("sshd"), ROOT, port):
    fixture.run("ordinary-key positive control", [
        fixture.tool("ssh"), "-F", ROOT / "ssh_config", "-T", fixture.ALIAS, "soulsteads-manager-node",
    ], stdin='{"op":"inventory","node":"fixture-remote"}')
    with fixture.manager_server(manager, ROOT) as url:
        subprocess.run([node, Path(__file__).with_name("software-vault.cjs"), url, ROOT / "key", ROOT / "client", mode],
                       check=True, timeout=110)
        if mode == "unix-unavailable":
            assert not executable.exists() and not registry.exists() and not (ROOT / "check-output").exists()
        else:
            assert (ROOT / "check-output").read_text() == "verified fixture arguments\n"
            assert hashlib.sha256(executable.read_bytes()).hexdigest() == digest
            assert registry.is_dir()
            assert (HOME / ".config/systemd/user/soulsteads-agent-skillstore.service").is_file()
        assert not list(ROOT.glob(".vault-ssh-*"))
print("PASS forced-command SSH fixture:", mode)
