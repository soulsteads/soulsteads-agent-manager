"""Opt-in disposable hosted Linux package service qualification; no session creation."""
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import time
import urllib.error
import urllib.request

NAME = 'soulsteads-agent-manager'
UNIT = NAME + '.service'
SYSTEMCTL = '/usr/bin/systemctl'
UID = os.getuid()
HOME = Path.home()
SUITE = HOME / '.soulsteads'
STATE = SUITE / 'manager'
EXE = SUITE / 'bin' / NAME
FILE = HOME / '.config/systemd/user' / UNIT
ROOT = Path(__file__).resolve().parents[1]
BUNDLE = Path(sys.argv[1]).resolve(strict=True)
SOURCE = BUNDLE / 'bin' / NAME


def systemctl(*args):
    return subprocess.run([SYSTEMCTL, '--user', *args], capture_output=True,
                          text=True, timeout=15)


def require(condition, stage):
    if not condition:
        raise RuntimeError(stage)


def value(prop):
    result = systemctl('show', '-p', prop, '--value', UNIT)
    require(result.returncode == 0, 'unit property lookup')
    return result.stdout.strip()


def missing(path):
    return not os.path.lexists(path)


def owned(path, mode):
    info = path.lstat()
    return info.st_uid == UID and stat.S_IMODE(info.st_mode) == mode


def preflight():
    require(os.environ.get('GITHUB_ACTIONS') == 'true'
            and os.environ.get('RUNNER_ENVIRONMENT') == 'github-hosted'
            and sys.platform == 'linux' and UID != 0, 'not ordinary hosted Linux runner')
    require(HOME.is_absolute() and HOME.resolve() == HOME and HOME.stat().st_uid == UID
            and re.fullmatch(r'/[a-zA-Z0-9_./-]+', str(HOME)), 'home not eligible')
    require(os.environ.get('XDG_CONFIG_HOME', str(HOME / '.config')) == str(HOME / '.config'),
            'non-default config path')
    for parent in [HOME / '.config', HOME / '.config/systemd', HOME / '.config/systemd/user']:
        require(missing(parent) or (parent.is_dir() and parent.resolve() == parent
                and parent.stat().st_uid == UID and not parent.stat().st_mode & 0o022),
                'unsafe user unit parent')
    runtime = os.environ.get('XDG_RUNTIME_DIR')
    require(runtime and Path(runtime) == Path('/run/user') / str(UID)
            and Path(runtime).is_dir() and Path(runtime).resolve() == Path(runtime)
            and owned(Path(runtime), 0o700), 'no owned runtime directory')
    require(Path(SYSTEMCTL).is_file(), 'systemctl unavailable')
    paths = systemctl('show', '-p', 'UnitPath', '--value')
    require(paths.returncode == 0 and str(FILE.parent) in paths.stdout.split(),
            'no eligible existing user manager or unit path')
    require(value('LoadState') == 'not-found', 'existing Manager unit')
    require(missing(SUITE) and missing(FILE), 'non-fresh Manager paths')
    require(missing(FILE.parent / 'default.target.wants' / UNIT), 'existing enablement')
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def status(url):
    client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with client.open(url, timeout=2) as response:
            return response.status
    except urllib.error.HTTPError as err:
        return err.code


def check_service(url):
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline:
        try:
            pid = int(value('MainPID'))
            if pid > 0 and status(url) == 200 and status(url + '/api/fleet') == 401:
                require(Path(f'/proc/{pid}/exe').resolve() == EXE, 'running executable mismatch')
                require(value('FragmentPath') == str(FILE) and value('DropInPaths') == '',
                        'unit fragment or drop-in mismatch')
                require(systemctl('is-enabled', '--quiet', UNIT).returncode == 0,
                        'unit not enabled')
                return pid
        except (OSError, ValueError):
            pass
        time.sleep(.25)
    raise RuntimeError('service readiness timeout')


def main():
    try:
        port = preflight()
    except (OSError, RuntimeError, subprocess.SubprocessError) as exc:
        # Do not create a service, runtime directory, session or alternative bus.
        reason = str(exc) if isinstance(exc, RuntimeError) else 'read-only preflight unavailable'
        print('BLOCKED: actual rootless user service: ' + reason, file=sys.stderr)
        return 2
    if sys.argv[2:] == ['--preflight']:
        print('PASS: real ordinary-user systemd preflight; no installation attempted')
        return 0
    require(sys.argv[2:] in ([], ['--compose']), 'unexpected test arguments')
    compose = sys.argv[2:] == ['--compose']
    url = f'http://127.0.0.1:{port}'
    expected = (f'[Unit]\nDescription=Soulsteads Agent Manager\n\n[Service]\nType=exec\n'
                f'ExecStart={EXE} serve {STATE} --port {port}\nUMask=0077\n'
                'Restart=on-failure\nRestartSec=3\n\n[Install]\nWantedBy=default.target\n')
    stage = 'documented bundled installer'
    ok = False
    cleanup_ok = True
    try:
        result = subprocess.run(['/bin/bash', str(BUNDLE / 'install.sh'), '--binary',
                                 str(SOURCE), '--port', str(port)], cwd=BUNDLE,
                                capture_output=True, text=True, timeout=45)
        require(result.returncode == 0 and 'account-enrollment' in result.stdout,
                'installer did not confirm enrollment-capable service')
        stage = 'exact installed binary and private state'
        require(EXE.is_file() and not EXE.is_symlink() and owned(EXE, 0o700)
                and EXE.read_bytes() == SOURCE.read_bytes(), stage)
        require(owned(STATE, 0o700) and owned(STATE / 'key', 0o600), stage)
        require(FILE.is_file() and not FILE.is_symlink() and FILE.read_text() == expected,
                'unexpected installed unit')
        stage = 'actual systemd user service'
        pid = check_service(url)
        if compose:
            stage = 'installed-service three-receipt task composition'
            # Only the ordinary, freshly installed and checked service can
            # supply this transport. The browser cannot control its unit.
            require(os.environ.get('PERSONAL_VERTICAL_FIXTURE'), 'missing exact task fixture')
            env = dict(os.environ, MANAGER_BIN=str(EXE), MANAGER_COMPOSITION_STATE=str(STATE),
                       MANAGER_COMPOSITION_ORIGIN=url, MANAGER_COMPOSITION_PID=str(pid))
            result = subprocess.run(['node', str(ROOT / 'tests/manager-first-use.cjs')], env=env,
                                    timeout=290)
            require(result.returncode == 0 and check_service(url) == pid, stage)
        else:
            stage = 'sandboxed browser enrollment and restart'
            result = subprocess.run(['node', str(ROOT / 'tests/package-user-service.cjs'),
                                    str(EXE), str(STATE), url], timeout=90)
            require(result.returncode == 0, stage)
            check_service(url)
        ok = True
    except (OSError, RuntimeError, subprocess.SubprocessError, ValueError):
        print('FAIL: actual rootless user service: ' + stage, file=sys.stderr)
    finally:
        # The preflight required all paths absent. Never act on an unrelated
        # service: stop only the exact newly written, owned unit with our argv.
        if not missing(FILE):
            if (FILE.is_file() and not FILE.is_symlink() and FILE.stat().st_uid == UID
                    and FILE.read_text() == expected and value('FragmentPath') == str(FILE)):
                cleanup_ok = systemctl('disable', '--now', UNIT).returncode == 0
                cleanup_ok &= (value('MainPID') == '0')
                if cleanup_ok:
                    FILE.unlink()
                    cleanup_ok &= systemctl('daemon-reload').returncode == 0
                    cleanup_ok &= value('LoadState') == 'not-found'
            else:
                cleanup_ok = False
        if cleanup_ok and not missing(SUITE):
            # A newly created private suite may contain only this fixture.
            if SUITE.is_dir() and not SUITE.is_symlink() and owned(SUITE, 0o700) and (
                set(p.name for p in SUITE.iterdir()) <= {'bin', 'manager'}
            ) and (missing(EXE.parent) or (EXE.parent.is_dir() and not EXE.parent.is_symlink()
                 and set(p.name for p in EXE.parent.iterdir()) <= {NAME})):
                shutil.rmtree(SUITE)
            else:
                cleanup_ok = False
        if not cleanup_ok:
            print('FAIL: fixture cleanup not confirmed; leaving unexpected paths untouched', file=sys.stderr)
    if ok and cleanup_ok:
        if compose:
            print('PASS: actual packaged Manager user service served complete three-receipt reviewed task; same PID and exact unit, guarded cleanup')
        else:
            print('PASS: actual packaged Manager rootless user service enrollment, restart and cleanup')
        return 0
    return 1


if __name__ == '__main__':
    sys.exit(main())
