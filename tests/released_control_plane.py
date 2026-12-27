#!/usr/bin/env python3
"""Pinned released binaries, owned temporary home, no live service or systemd."""
import argparse
from datetime import datetime, timezone
import hashlib
import io
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import selectors
import secrets
import shutil
import socket
import stat
import subprocess
import tarfile
import tempfile
import time

RELEASES = (
    (4581511, "ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511", "soulsteads-agent-manager-v0.2.0-linux-x86_64/bin/soulsteads-agent-manager"),
    (4361986, "24df7ab7f52292b6a3bcff2b7483242bde33898a4f176368b05e63d3fe688a01", "soulsteads-agent-workboard-linux-x86_64/soulsteads-workboard"),
)

def extract(archive, expected_bytes, expected, member, destination):
    fd = os.open(archive, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as source:
        meta = os.fstat(source.fileno())
        assert stat.S_ISREG(meta.st_mode) and meta.st_size == expected_bytes
        data = source.read(expected_bytes + 1)
    assert len(data) == expected_bytes and hashlib.sha256(data).hexdigest() == expected
    # Extract the exact verified bytes, not a reopened archive path.
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        matches = [m for m in tar.getmembers() if m.name == member]
        assert len(matches) == 1 and matches[0].isfile()
        with tar.extractfile(matches[0]) as src:
            fd = os.open(destination, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o700)
            with os.fdopen(fd, "wb") as dst:
                shutil.copyfileobj(src, dst)

def reserve_port():
    # Only allocate an owned ephemeral loopback port, never enumerate services.
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("127.0.0.1", 0))
    return s

def http(port, path, token=None):
    conn = HTTPConnection("127.0.0.1", port, timeout=5)
    try:
        headers = {} if token is None else {"Authorization": "Bearer " + token}
        conn.request("GET", path, headers=headers)
        response = conn.getresponse()
        body = response.read(2_000_000)
        return response.status, body
    finally:
        conn.close()

def command(argv, env):
    result = subprocess.run([str(x) for x in argv], env=env, cwd=env["HOME"], capture_output=True, text=True, timeout=30)
    assert result.returncode == 0, "fixture command failed: " + str(Path(argv[0]).name) + " exit=" + str(result.returncode)
    return result.stdout

def start(argv, env, stream, ready):
    p = subprocess.Popen([str(x) for x in argv], env=env, cwd=env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    try:
        with selectors.DefaultSelector() as sel:
            sel.register(getattr(p, stream), selectors.EVENT_READ)
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline and p.poll() is None:
                for key, _ in sel.select(timeout=min(0.5, max(0, deadline-time.monotonic()))):
                    line = key.fileobj.readline()
                    if ready in line:
                        assert p.poll() is None
                        return p
        raise AssertionError("expected fixture listener did not report startup; no requests sent")
    except BaseException:
        stop(p)
        raise

def stop(p):
    if p is None:
        return
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(5)
    for stream in (p.stdout, p.stderr):
        if stream:
            stream.close()

def result_snapshot(fleet):
    assert len(fleet) == 1 and fleet[0]["id"] == "local" and fleet[0]["online"] is True
    rows = {r["id"]: r for r in fleet[0]["resources"]}
    assert set(rows) == {"console", "workboard-executable", "workboard-board"}
    assert rows["console"]["listening"] is True
    for name in ("workboard-executable", "workboard-board"):
        assert rows[name]["kind"] == "workboard"
        assert rows[name]["actions"] == [] and rows[name]["service"] is None and rows[name]["unit"] is None
        assert rows[name]["agents"] == ["fixture-agent"]
        assert "readiness" not in rows[name] and "version" not in rows[name]
    return rows

def summarize(stage, rows):
    return {"stage":stage, "fixture_observed_at_utc": datetime.now(timezone.utc).isoformat(), "binary_presence":rows["workboard-executable"]["presence"],
            "database_presence":rows["workboard-board"]["presence"],
            "tcp_listening":rows["workboard-board"]["listening"],
            "systemd_service":rows["workboard-board"]["service"],
            "advertised_actions":rows["workboard-board"]["actions"]}

def main():
    os.umask(0o077)
    if not __debug__:
        raise RuntimeError("Run without Python optimization; fixture assertions are required")
    parser = argparse.ArgumentParser(description="Observe actual pinned Manager v0.2.0 and Workboard v0.5.0 release binaries in a fresh private home")
    parser.add_argument("--manager-archive", required=True, type=Path)
    parser.add_argument("--workboard-archive", required=True, type=Path)
    parser.add_argument("--scratch", required=True, type=Path, help="Existing owned physical mode-0700 directory for disposable fixtures")
    args = parser.parse_args()
    scratch = args.scratch.absolute()
    physical = scratch.resolve(strict=True)
    metadata = scratch.lstat()
    if physical != scratch or not stat.S_ISDIR(metadata.st_mode) or metadata.st_uid != os.geteuid() or metadata.st_mode & 0o077:
        raise RuntimeError("Use an existing owned physical private scratch directory")
    for parent in scratch.parents:
        info=parent.lstat()
        trusted_owner=info.st_uid in (0, os.geteuid())
        trusted_mode=not info.st_mode & 0o022 or (info.st_uid==0 and bool(info.st_mode & stat.S_ISVTX))
        if not stat.S_ISDIR(info.st_mode) or not trusted_owner or not trusted_mode:
            raise RuntimeError("Scratch has an untrusted ancestor")
    with tempfile.TemporaryDirectory(prefix="private-home-", dir=scratch) as temp:
        root = Path(temp).resolve()
        home, manager_state, product, staged = [root/x for x in ("home", "manager", "workboard", "staged")]
        for path in (home, manager_state, product, staged): path.mkdir(mode=0o700)
        for sub in (".config", ".local/share", ".local/state", ".cache", "tmp"): (home/sub).mkdir(mode=0o700, parents=True)
        env = {"HOME":str(home), "PATH":"/usr/bin:/bin", "LANG":"C.UTF-8", "LC_ALL":"C.UTF-8", "XDG_CONFIG_HOME":str(home/".config"), "XDG_DATA_HOME":str(home/".local/share"), "XDG_STATE_HOME":str(home/".local/state"), "XDG_CACHE_HOME":str(home/".cache"), "TMPDIR":str(home/"tmp")}
        manager = staged/"soulsteads-agent-manager"
        workboard_stage = staged/"soulsteads-workboard"
        workboard = product/"soulsteads-workboard"
        database = product/"workboard.sqlite3"
        for release, archive, dest in zip(RELEASES, (args.manager_archive, args.workboard_archive), (manager, workboard_stage)):
            expected_bytes, expected, member = release
            extract(archive, expected_bytes, expected, member, dest)
        version_m=command([manager,"--version"],env).strip()
        version_w=command([workboard_stage,"--version"],env).strip()
        assert "0.2.0" in version_m and "0.5.0" in version_w
        reserve_m=reserve_port(); reserve_w=reserve_port()
        mport, wport = reserve_m.getsockname()[1], reserve_w.getsockname()[1]
        assert mport != wport
        mkey=secrets.token_hex(32)
        (manager_state/"key").write_text(mkey+"\n")
        (manager_state/"node.toml").write_text(f"""id = "local"
[[resource]]
id = "console"
kind = "manager"
port = {mport}
[[resource]]
id = "workboard-executable"
kind = "workboard"
path = "{workboard}"
agents = ["fixture-agent"]
[[resource]]
id = "workboard-board"
kind = "workboard"
path = "{database}"
port = {wport}
agents = ["fixture-agent"]
""")
        (manager_state/"fleet.toml").write_text(f"""[[machine]]
id = "local"
group = "fixture"
local = "{manager_state/"node.toml"}"
[[app]]
node = "local"
resource = "workboard-board"
name = "Fixture Workboard"
url = "http://127.0.0.1:{wport}/"
embed = false
""")
        offline = command([manager,"check-inventory",manager_state,"--port",mport],env).strip()
        mproc=wproc=None
        snapshots=[]
        try:
            reserve_m.close()
            reserve_w.close()
            mproc=start([manager,"serve",manager_state,"--port",mport],env,"stdout",f"http://127.0.0.1:{mport}")
            assert http(mport,"/api/fleet")[0] == 401
            assert http(mport,"/api/fleet",secrets.token_hex(32))[0] == 401
            def inspect(stage, expected):
                status,body=http(mport,"/api/fleet",mkey)
                assert status == 200
                rows=result_snapshot(json.loads(body))
                small=summarize(stage,rows)
                assert (small["binary_presence"],small["database_presence"],small["tcp_listening"])==expected,small
                snapshots.append(small)
                return rows
            absent=inspect("no_product_executable_or_database",("missing","missing",False))
            status,body=http(mport,"/api/apps",mkey)
            assert status==200
            apps=json.loads(body)
            assert len(apps)==1 and apps[0]["resource"]=="workboard-board" and apps[0]["embed"] is False
            # The app binding is declared before installation or readiness.
            shutil.copy2(workboard_stage,workboard)
            assert command([workboard,"--version"],env).strip()==version_w
            binary=inspect("verified_release_executable_present",("present","missing",False))
            setup=json.loads(command([workboard,"--db",database,"setup"],env))
            assert setup["ok"] is True and setup["created"] is True and setup["project"]=="LOCAL"
            wkey=setup.pop("api_key")
            assert isinstance(wkey,str) and wkey
            assert database.is_file() and database.stat().st_mode & 0o077 == 0
            configured=inspect("native_setup_completed_foreground_not_running",("present","present",False))
            wproc=start([workboard,"--db",database,"web","--listen",f"127.0.0.1:{wport}"],env,"stderr",f"http://127.0.0.1:{wport}")
            running=inspect("actual_foreground_listener_observed",("present","present",True))
            assert wproc.poll() is None
            assert running["workboard-board"]["revision"] != configured["workboard-board"]["revision"]
            assert http(wport,"/api/session")[0]==401
            wrong_workboard_key=wkey[:-1] + ("b" if wkey[-1]=="a" else "a")
            assert len(wrong_workboard_key)==len(wkey) and wrong_workboard_key!=wkey
            assert http(wport,"/api/session",wrong_workboard_key)[0]==401
            denied=inspect("workboard_authentication_denied_with_wrong_key",("present","present",True))
            assert denied["workboard-board"]["revision"]==running["workboard-board"]["revision"]
            status,body=http(wport,"/api/session",wkey)
            assert status==200
            identity=json.loads(body)["agent"]
            assert identity=="local-owner" or isinstance(identity,dict) and identity.get("id")=="local-owner"
            status,body=http(wport,"/api/overview?project=LOCAL",wkey)
            assert status==200
            overview=json.loads(body)
            assert any(p.get("key")=="LOCAL" for p in overview["projects"])
            native_check_at = datetime.now(timezone.utc).isoformat()
            admitted=inspect("authenticated_product_session_and_LOCAL_read_verified",("present","present",True))
            assert admitted["workboard-board"]["revision"]==denied["workboard-board"]["revision"]
            # Observe actual stop independently; no Manager action or user service.
            stop(wproc);wproc=None
            stopped=inspect("foreground_stopped_database_preserved",("present","present",False))
            assert stopped["workboard-board"]["revision"]==configured["workboard-board"]["revision"]
            wproc=start([workboard,"--db",database,"web","--listen",f"127.0.0.1:{wport}"],env,"stderr",f"http://127.0.0.1:{wport}")
            assert http(wport,"/api/session",wkey)[0]==200
            stop(mproc);mproc=None
            assert wproc.poll() is None and http(wport,"/api/session",wkey)[0]==200
            last_status,last_body=http(wport,"/api/overview?project=LOCAL",wkey)
            assert last_status==200 and any(p.get("key")=="LOCAL" for p in json.loads(last_body)["projects"])
            print(json.dumps({"release_versions":[version_m,version_w],"official_archive_sha256_verified":True,"offline_policy":offline,"manager_auth":{"missing":401,"wrong":401,"correct":200},"declared_app_binding_before_existence":True,"snapshots":snapshots,"workboard_product_auth":{"no_key":401,"wrong_key":401,"approved_fixture_key":200,"local_project_read":200,"fixture_checked_at_utc":native_check_at},"manager_revision_same_for_wrong_and_correct_product_auth":True,"independent_workboard_after_manager_stopped":True,"system_service_or_root_operations":False,"browser_qualification":False},indent=2))
        finally:
            reserve_m.close();reserve_w.close()
            stop(wproc);stop(mproc)

if __name__ == "__main__": main()
