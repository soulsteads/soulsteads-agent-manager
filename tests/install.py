"""Exercise installer entry points with an isolated HOME and a real Manager.

Never load jobs into the caller's session; use shims for the service managers.
"""
from http.server import BaseHTTPRequestHandler, HTTPServer
import hashlib
import io
import json
import os
import platform as host_platform
import plistlib
import shlex
import shutil
import time
from pathlib import Path

import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
NAME = 'soulsteads-agent-manager'
BINARY = Path(os.environ.get('MANAGER_BIN', ROOT / 'target/debug' / NAME)).resolve(strict=True)

# Run the exact rendered command, not a parallel reconstruction of it.
SUPERVISOR = r'''
import os, pathlib, plistlib, shlex, subprocess, sys
home = pathlib.Path.home()
args = sys.argv[1:]
job = home / 'pid'
failure = os.environ.get('INSTALL_TEST_PROBE_FAILURE')

def report_pid(prefix=''):
    pid = job.read_text()
    print(prefix + pid)
    phase = 'final' if (home / 'final-probe').exists() else 'initial'
    if failure == phase + ':pid':
        with (home / 'failed-probes').open('a') as log:
            print(phase + ':pid', pid, file=log)
        sys.exit(18)

if args[0] == '--user':
    with (home / 'systemctl-calls').open('a') as log:
        print(' '.join(args), file=log)
    args = args[1:]
    unit = home / '.config/systemd/user/soulsteads-agent-manager.service'
    if args[0] == 'show':
        if 'LoadState' in args:
            print('not-found')
        elif args == ['show', '-p', 'UnitPath', '--value']:
            print(unit.parent, '/usr/lib/systemd/user')
        elif 'FragmentPath' in args:
            print(unit)
        elif args == ['show', '--all', '-p', 'DropInPaths', unit.name]:
            print('DropInPaths=')
        elif 'MainPID' in args:
            report_pid()
        else:
            sys.exit(1)
        sys.exit()
    if args[0] in ('daemon-reload', 'is-enabled'):
        sys.exit()
    assert args[:2] == ['enable', '--now']
    cmd = shlex.split(next(x[10:] for x in unit.read_text().splitlines() if x.startswith('ExecStart=')))
else:
    if args[0] == 'print':
        if args[1].count('/') == 1:
            sys.exit()
        if not job.exists():
            sys.exit(1)
        report_pid('pid = ')
        sys.exit()
    assert args[0] == 'bootstrap'
    data = plistlib.loads(pathlib.Path(args[2]).read_bytes())
    assert data['RunAtLoad'] and data['Label'] == 'com.soulsteads.agent-manager'
    cmd = data['ProgramArguments']
if failure:
    job.write_text('12345')  # Synthetic PID; no child or supervisor job to clean up.
    sys.exit()
with open(os.devnull, 'wb') as null:
    child = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=null, stderr=null, start_new_session=True)
job.write_text(str(child.pid))
'''


def install_environment(home, platform):
    env = dict(os.environ, HOME=str(home), PATH=f'{home}:/usr/bin:/bin:/usr/sbin:/sbin')
    env.pop('XDG_CONFIG_HOME', None)
    env.pop('INSTALL_TEST_PROBE_FAILURE', None)
    for command in ('uname', 'launchctl', 'systemctl'):
        file = home / command
        file.write_text(f'#!/bin/sh\ncase "$1" in -m) echo {host_platform.machine()} ;; *) echo {platform} ;; esac\n'
                        if command == 'uname'
                        else f'#!{sys.executable}\n' + SUPERVISOR)
        file.chmod(0o700)
    return env


def assert_desktop_hint(binary, platform, stdout, port=None):
    help_text = subprocess.check_output([binary, '--help'], text=True)
    quoted = subprocess.check_output(['/bin/bash', '-c', 'printf "%q" "$1"', '_', str(binary)], text=True)
    command = quoted + ' app' + (f' --port {port}' if port is not None else '')
    modes = [line for line in help_text.splitlines() if line.startswith('Desktop mode:')]
    if len(modes) > 1:
        assert 'Desktop capability is ambiguous in this installed build; use the browser.' in stdout
        assert command not in stdout
    elif 'Desktop mode: integrated' in modes:
        assert f'Native desktop command: {command}' in stdout
    elif 'Desktop mode: headless' in help_text.splitlines():
        assert 'Native desktop is not included in this headless build; use the browser.' in stdout
        assert command not in stdout
    elif 'Desktop mode: unsupported' in help_text.splitlines() or platform != 'Linux':
        assert 'Native desktop is not available on this installed platform; use the browser.' in stdout
        assert command not in stdout
    elif not modes and any(line.lstrip().startswith('app ') and line.lstrip()[4:].lstrip().startswith('Open ') for line in help_text.splitlines()):
        assert f'Desktop command (older separate Linux desktop app required): {command}' in stdout
    else:
        assert 'Desktop command is not available in this installed build; use the browser.' in stdout
        assert command not in stdout


def test_desktop_hint_renderer():
    # Test pure output branches without synthetic installed executables.
    text = (ROOT / 'install.sh').read_text()
    renderer = text.split('# BEGIN MANAGER DESKTOP GUIDANCE\n', 1)[1].split('# END MANAGER DESKTOP GUIDANCE', 1)[0]
    binary = '/tmp/Manager QA/soulsteads-agent-manager'
    fixtures = (
        ('Linux', 'Desktop mode: integrated', 'Native desktop command: /tmp/Manager\\ QA/soulsteads-agent-manager app --port 8411'),
        ('Linux', 'Desktop mode: headless', 'Native desktop is not included in this headless build; use the browser.'),
        ('Darwin', 'Desktop mode: unsupported', 'Native desktop is not available on this installed platform; use the browser.'),
        ('Linux', '  app  Open the optional desktop', 'Desktop command (older separate Linux desktop app required): /tmp/Manager\\ QA/soulsteads-agent-manager app --port 8411'),
        ('Darwin', '  app  Open the optional desktop', 'Native desktop is not available on this installed platform; use the browser.'),
        ('Linux', 'Desktop mode: integrated\nDesktop mode: headless', 'Desktop capability is ambiguous in this installed build; use the browser.'),
        ('Linux', 'Desktop mode: integrated\nDesktop mode: integrated', 'Desktop capability is ambiguous in this installed build; use the browser.'),
        ('Linux', 'Desktop mode: unexpected\n  app  Open the optional desktop', 'Desktop command is not available in this installed build; use the browser.'),
        ('Linux', 'Usage: command', 'Desktop command is not available in this installed build; use the browser.'),
    )
    for platform, help_text, expected in fixtures:
        actual = subprocess.check_output(['/bin/bash', '-c', renderer + '\nmanager_desktop_hint_from_help "$@"', '_', binary, platform, '8411', help_text], text=True)
        assert actual.strip() == expected, actual
    print('PASS: native, headless, unsupported, legacy and absent desktop capability guidance')


def test_install(platform, require_code=False):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        state = home / '.soulsteads/manager'
        env = install_environment(home, platform)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        url = f'http://127.0.0.1:{port}'

        def invoke(*args):
            return subprocess.run(['/bin/bash', ROOT / 'install.sh', *args], env=env, cwd=home,
                                  capture_output=True, text=True, timeout=30, preexec_fn=lambda: os.umask(0o002))

        assert invoke('--help').returncode == 0, 'installer help unavailable'
        assert invoke('--port', '0').returncode != 0 and not state.exists()
        args = ['--binary', BINARY, '--port', str(port)] + (['--require-setup-code'] if require_code else [])
        with socket.socket() as busy:
            busy.bind(('127.0.0.1', port))
            busy.listen()
            assert invoke(*args).returncode != 0 and not state.exists()
        state.parent.mkdir(mode=0o700)
        state.symlink_to(home)
        assert invoke(*args).returncode != 0 and not (home / 'key').exists()
        state.unlink()
        try:
            result = invoke(*args)
            assert result.returncode == 0, result.stderr
            if platform == 'Linux':
                unit = f'{NAME}.service'
                calls = (home / 'systemctl-calls').read_text().splitlines()
                reload = calls.index('--user daemon-reload')
                assert calls[reload:reload + 4] == [
                    '--user daemon-reload', f'--user show -p FragmentPath --value {unit}',
                    f'--user show --all -p DropInPaths {unit}', f'--user enable --now {unit}',
                ], calls
            assert url in result.stdout
            unit_file = (home / '.config/systemd/user' / f'{NAME}.service') if platform == 'Linux' else (home / 'Library/LaunchAgents/com.soulsteads.agent-manager.plist')
            assert unit_file.stat().st_mode & 0o022 == 0 and unit_file.parent.stat().st_mode & 0o022 == 0
            key = (state / 'key').read_text().strip()
            assert len(key) == 64 and key not in result.stdout + result.stderr
            assert state.stat().st_mode & 0o777 == 0o700
            installed = home / '.soulsteads/bin' / NAME
            assert installed.read_bytes() == BINARY.read_bytes()
            assert_desktop_hint(installed, platform, result.stdout, port)
            assert f'Browser URL (verified listening): {url}/' in result.stdout
            assert 'verified listening' in result.stdout
            assert installed.parent.stat().st_mode & 0o777 == 0o700
            assert not (state / 'bin').exists()
            assert (state / 'key').stat().st_mode & 0o777 == 0o600
            request = urllib.request.Request(url + '/api/fleet', headers={'Authorization': 'Bearer ' + key})
            client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with client.open(request, timeout=4) as response:
                fleet = json.load(response)
            marker = state / 'owner-enrollment-required'
            assert marker.stat().st_mode & 0o777 == 0o600
            with client.open(url + '/api/owner', timeout=4) as response:
                status = json.load(response)
            if require_code:
                assert status == {'mode': 'enrollment'}
                assert 'account-enrollment' in result.stdout
                assert not (state / 'owner-enrollment.json').exists()
                assert not (state / 'open-setup.html').exists()
            else:
                assert status == {'mode': 'enrollment', 'local_setup_available': True}
                assert 'create your account' in result.stdout and 'open-setup.html' in result.stdout
                assert (state / 'owner-enrollment.json').exists()
                assert (state / 'open-setup.html').stat().st_mode & 0o777 == 0o600

            assert len(fleet) == 1 and fleet[0]['online']
            probe, = fleet[0]['resources']
            assert probe['kind'] == 'manager' and probe['listening'] and probe['actions'] == []
            before = {p: p.read_bytes() for p in [state / 'key', state / 'fleet.toml', state / 'node.toml', home / 'pid']}
            assert invoke(*args).returncode != 0
            assert all(p.read_bytes() == data for p, data in before.items())
        finally:
            if (home / 'pid').exists():
                os.kill(int((home / 'pid').read_text()), signal.SIGTERM)
        print(f'PASS: {platform} service definition, live console, private state and repeat refusal')


def test_shared_bin_conflict():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, host_platform.system())
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = str(sock.getsockname()[1])
        suite = home / '.soulsteads'
        bin_dir = suite / 'bin'
        state = suite / 'manager'
        outside = home / 'outside'
        outside.mkdir(mode=0o700)

        def invoke():
            return subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', BINARY],
                                  env=env, cwd=home, capture_output=True, text=True, timeout=30)

        suite.symlink_to(outside)
        assert invoke().returncode != 0 and not list(outside.iterdir())
        suite.unlink()
        suite.mkdir(mode=0o700)
        bin_dir.symlink_to(outside)
        assert invoke().returncode != 0 and not list(outside.iterdir()) and not state.exists()
        bin_dir.unlink()
        bin_dir.mkdir(mode=0o700)
        bin_dir.chmod(0o777)
        assert invoke().returncode != 0 and not state.exists()
        bin_dir.chmod(0o700)
        foreign = bin_dir / NAME
        foreign.write_bytes(b'keep this file')
        foreign.chmod(0o700)
        result = invoke()
        assert result.returncode != 0 and 'Refusing to overwrite' in result.stderr
        assert foreign.read_bytes() == b'keep this file' and not state.exists()
        foreign.unlink()
        foreign.symlink_to(BINARY)
        assert invoke().returncode != 0 and foreign.is_symlink() and not state.exists()
        foreign.unlink()
        # Identical bytes do not make a writable or aliased executable safe.
        # Both source and destination metadata/content must survive refusal.
        source_bytes = BINARY.read_bytes()
        source_stat = BINARY.stat()
        unit = (home / f'.config/systemd/user/{NAME}.service'
                if host_platform.system() == 'Linux'
                else home / 'Library/LaunchAgents/com.soulsteads.agent-manager.plist')
        foreign.write_bytes(source_bytes)
        for mode in (0o720, 0o702):
            foreign.chmod(mode)
            result = invoke()
            assert result.returncode != 0 and 'Refusing unsafe executable' in result.stderr, result.stderr
            assert foreign.stat().st_mode & 0o777 == mode
            assert foreign.read_bytes() == source_bytes
            assert not state.exists() and not unit.exists() and not (home / 'pid').exists()
        foreign.chmod(0o700)
        alias = outside / 'manager-alias'
        os.link(foreign, alias)
        result = invoke()
        assert result.returncode != 0 and 'Refusing unsafe executable' in result.stderr, result.stderr
        assert foreign.stat().st_nlink == 2 and alias.stat().st_ino == foreign.stat().st_ino
        assert foreign.read_bytes() == alias.read_bytes() == source_bytes
        assert not state.exists() and not unit.exists() and not (home / 'pid').exists()
        alias.unlink()
        assert BINARY.read_bytes() == source_bytes
        assert (BINARY.stat().st_mode, BINARY.stat().st_ino, BINARY.stat().st_nlink) == (
            source_stat.st_mode, source_stat.st_ino, source_stat.st_nlink)
        # With an identical safe CLI, configure only private user state.
        # 0755 accommodates the published CLI-only installer.
        foreign.chmod(0o755)
        identity = (foreign.stat().st_dev, foreign.stat().st_ino)
        try:
            result = invoke()
            assert result.returncode == 0, result.stderr
            assert identity == (foreign.stat().st_dev, foreign.stat().st_ino)
            assert foreign.stat().st_mode & 0o777 == 0o755 and foreign.stat().st_nlink == 1
            assert state.is_dir() and not (state / 'bin').exists()
        finally:
            if (home / 'pid').exists():
                os.kill(int((home / 'pid').read_text()), signal.SIGTERM)
        print('PASS: shared bin symlink/conflict, identical writable/hard-linked CLI refusal; safe CLI reused')


def test_startup_probe_failure(platform, failure):
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, platform)
        env['INSTALL_TEST_PROBE_FAILURE'] = failure
        for command, script in {
            'sleep': '''case "$1" in
                4) : > "$HOME/final-probe" ;;
                1) rm -f "$HOME/final-probe" ;;
                *) exit 2 ;;
            esac''',
            'curl': '''for url do :; done
            case "$url" in
                http://127.0.0.1:*/api/fleet) probe=/api/fleet; code=401 ;;
                http://127.0.0.1:*/) probe=/; code=200 ;;
                *) exit 2 ;;
            esac
            phase=initial
            [ ! -f "$HOME/final-probe" ] || phase=final
            printf '%s' "$code"
            if [ "$phase:$probe" = "$INSTALL_TEST_PROBE_FAILURE" ]; then
                printf '%s %s\\n' "$phase:$probe" "$code" >> "$HOME/failed-probes"
                exit 18
            fi''',
        }.items():
            shim = home / command
            shim.write_text('#!/bin/sh\n' + script + '\n')
            shim.chmod(0o700)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = str(sock.getsockname()[1])
        result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', BINARY],
                                env=env, cwd=home, capture_output=True, text=True, timeout=30)
        expected = {'/': '200', '/api/fleet': '401', 'pid': '12345'}[failure.split(':', 1)[1]]
        failed_probes = (home / 'failed-probes').read_text().splitlines()
        assert failed_probes and set(failed_probes) == {f'{failure} {expected}'}, failed_probes
        assert result.returncode != 0 and not result.stdout, (platform, failure, result)
        state = home / '.soulsteads/manager'
        service = (home / f'.config/systemd/user/{NAME}.service' if platform == 'Linux'
                   else home / 'Library/LaunchAgents/com.soulsteads.agent-manager.plist')
        assert f'Service not verified. Inspect {service} and {state}' in result.stderr, result.stderr
        assert service.is_file() and (home / 'pid').read_text() == '12345'
        for artifact in ('key', 'fleet.toml', 'node.toml'):
            assert (state / artifact).is_file(), artifact
        assert (home / '.soulsteads/bin' / NAME).is_file()
        print(f'PASS: {platform} rejects failed {failure} with matching stdout and keeps startup evidence')


def linux_preflight(home):
    env = dict(os.environ, HOME=str(home), TMPDIR=str(home),
               PATH=f'{home}:/usr/bin:/bin:/usr/sbin:/sbin', FRAGMENT_PATH_STATUS='0')
    env.pop('CDPATH', None)
    for command, script in {
        'uname': 'case "$1" in -m) echo x86_64;; *) echo Linux;; esac',
        'systemctl': '''case "$*" in
            '--user show -p LoadState --value soulsteads-agent-manager.service')
                printf 'not-found\\n' ;;
            '--user show -p UnitPath --value')
                printf '%s' "${UNIT_PATH_REPLY?}" ;;
            '--user show -p FragmentPath --value soulsteads-agent-manager.service')
                printf '%s/.config/systemd/user/soulsteads-agent-manager.service\\n' "$HOME"
                exit "$FRAGMENT_PATH_STATUS" ;;
            '--user show --all -p DropInPaths soulsteads-agent-manager.service')
                printf '%s' "$DROP_IN_REPLY"
                exit "${DROP_IN_STATUS:-0}" ;;
            *)
                printf '%s\\n' "$*" >> "$HOME/systemctl-write"
                [ "$*" = '--user daemon-reload' ] ;;
        esac''',
        'cargo': 'printf "%s\\n" "$PWD" > "$HOME/cargo-cwd"; exit 42',
    }.items():
        file = home / command
        file.write_text('#!/bin/sh\n' + script + '\n')
        file.chmod(0o700)
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        port = str(sock.getsockname()[1])
    return env, port


def test_setup_code_requires_enrollment_support():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env, port = linux_preflight(home)
        env.pop('XDG_CONFIG_HOME', None)
        env['UNIT_PATH_REPLY'] = f'{home}/.config/systemd/user\n'
        binary = home / 'key-only-manager'
        binary.write_text(f'''#!/bin/sh
case "$1" in
    --version) echo '{NAME} 0.2.0' ;;
    node) exit 0 ;;
    *) exit 2 ;;
esac
''')
        binary.chmod(0o700)
        before = set(home.rglob('*'))
        for options in (['--prepare'], []):
            result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', binary,
                                     '--require-setup-code', *options],
                                    env=env, cwd=home, capture_output=True, text=True, timeout=30)
            assert result.returncode == 1 and not result.stdout, result
            assert '--require-setup-code' in result.stderr and 'account-enrollment' in result.stderr, result.stderr
            assert 'current checkout' in result.stderr and '--binary' in result.stderr, result.stderr
            assert set(home.rglob('*')) == before, result.stderr
    print('PASS: explicit setup code refuses a key-only binary before publishing files or a service')


def test_linux_unit_path():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env, port = linux_preflight(home)
        config = home / 'shell-config'
        unit_dir = f'{config}/systemd/user'
        default_dir = f'{home}/.config/systemd/user'
        env['XDG_CONFIG_HOME'] = str(config)
        curl = home / 'curl'
        curl.write_text('#!/bin/sh\nfor last do :; done\nprintf "%s\\n" "$last" > "$HOME/release-curl"\nexit 22\n')
        curl.chmod(0o700)
        before = set(home.rglob('*'))
        for result_text, binary_args in (
            (f'{default_dir} /usr/lib/systemd/user\n', ['--binary', BINARY]),
            (f'{unit_dir}-extra /shadow{unit_dir}\n', []),
            ('', []),
            (None, []),  # Query failure, not an empty successful reply.
            (f'{unit_dir}\n{default_dir}\n', []),
            (f'{unit_dir}\n\n', []),
            (f'"/another directory" {unit_dir}\n', []),
        ):
            if result_text is None:
                env.pop('UNIT_PATH_REPLY', None)
            else:
                env['UNIT_PATH_REPLY'] = result_text
            result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, *binary_args],
                                    env=env, cwd=home, capture_output=True, text=True, timeout=30)
            changes = set(home.rglob('*')) ^ before
            assert not changes, (result_text, sorted(str(p.relative_to(home)) for p in changes), result.stderr)
            assert result.returncode != 0 and 'UnitPath' in result.stderr, (result_text, result.stderr)

        # The exact configured token is valid alone and when surrounded by other paths.
        for result_text in (f'{unit_dir}\n', f'{unit_dir}-extra {unit_dir} {default_dir}\n'):
            env['UNIT_PATH_REPLY'] = result_text
            result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port],
                                    env=env, cwd=home, capture_output=True, text=True, timeout=30)
            assert result.returncode != 0 and 'official published GitHub release' in result.stderr, result.stderr
            assert (home / 'release-curl').read_text().strip() == 'https://github.com/soulsteads/soulsteads-agent-manager/releases/latest'
            (home / 'release-curl').unlink()
            assert not (home / 'cargo-cwd').exists()
            assert set(home.rglob('*')) == before
        print('PASS: Linux UnitPath admits exact configured directories and refuses before writes')

        # Even after admission, the loaded definition must come from the installed path.
        result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', BINARY],
                                env=env, cwd=home, capture_output=True, text=True, timeout=30)
        assert result.returncode != 0 and 'Unit path mismatch; not starting.' in result.stderr, result.stderr
        assert (Path(unit_dir) / f'{NAME}.service').is_file()
        assert (home / 'systemctl-write').read_text().splitlines() == ['--user daemon-reload']
        print('PASS: Linux FragmentPath mismatch still blocks activation')


def test_linux_failed_fragment_path_blocks_activation():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env, port = linux_preflight(home)
        env.pop('XDG_CONFIG_HOME', None)
        env.update(UNIT_PATH_REPLY=f'{home}/.config/systemd/user\n', FRAGMENT_PATH_STATUS='1',
                   DROP_IN_REPLY='DropInPaths=\n', DROP_IN_STATUS='0')
        result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', BINARY],
                                env=env, cwd=home, capture_output=True, text=True, timeout=30)
        calls = (home / 'systemctl-write').read_text().splitlines()
        assert calls == ['--user daemon-reload'], (calls, result.stderr)
        assert result.returncode != 0 and 'Could not read FragmentPath' in result.stderr, result.stderr
        print('PASS: Linux refuses activation when FragmentPath matches but its query fails')


def test_linux_drop_ins_block_activation():
    for case in ('leftover drop-in', 'unavailable', 'omitted property', 'blank reply', 'failed with empty property'):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            env, port = linux_preflight(home)
            env.pop('XDG_CONFIG_HOME', None)
            unit_dir = home / '.config/systemd/user'
            unit = unit_dir / f'{NAME}.service'
            env['UNIT_PATH_REPLY'] = f'{unit_dir}\n'
            override = unit_dir / f'{unit.name}.d/override.conf'
            contents = b'[Service]\nEnvironment=MANAGER_TEST_OVERRIDE=1\n'
            if case == 'leftover drop-in':
                override.parent.mkdir(parents=True)
                override.write_bytes(contents)
            env['DROP_IN_REPLY'], env['DROP_IN_STATUS'] = {
                'leftover drop-in': (f'DropInPaths={override}\n', '0'),
                'unavailable': ('', '1'),
                'omitted property': (f'FragmentPath={unit}\n', '0'),
                'blank reply': ('', '0'),
                'failed with empty property': ('DropInPaths=\n', '1'),
            }[case]
            assert not unit.exists()
            result = subprocess.run(['/bin/bash', ROOT / 'install.sh', '--port', port, '--binary', BINARY],
                                    env=env, cwd=home, capture_output=True, text=True, timeout=30)
            calls = (home / 'systemctl-write').read_text().splitlines()
            assert calls == ['--user daemon-reload'], (case, calls, result.stderr)
            assert result.returncode != 0 and 'DropInPaths' in result.stderr, (case, result.stderr)
            assert unit.is_file() and (home / '.soulsteads/manager/key').is_file()
            if case == 'leftover drop-in':
                assert override.read_bytes() == contents
            print(f'PASS: Linux refuses activation with {case}')


def test_saved_script_does_not_build_caller_checkout():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env, port = linux_preflight(home)
        env.pop('XDG_CONFIG_HOME', None)
        env['UNIT_PATH_REPLY'] = f'{home}/.config/systemd/user\n'
        checkout = home / 'current' / NAME
        shadow = home / 'shadow' / NAME
        for directory in (checkout, shadow):
            directory.mkdir(parents=True)
            for file in ('install.sh', 'Cargo.toml', 'Cargo.lock'):
                (directory / file).write_bytes((ROOT / file).read_bytes())
        env['CDPATH'] = str(shadow.parent)
        (home / 'uname').write_text('#!/bin/sh\ncase "$1" in -m) echo x86_64;; *) echo Linux;; esac\n')
        curl = home / 'curl'
        curl.write_text('#!/bin/sh\nfor last do :; done\nprintf "%s\\n" "$last" > "$HOME/release-curl"\nexit 22\n')
        curl.chmod(0o700)
        before = set(home.rglob('*'))
        result = subprocess.run(['/bin/bash', f'{NAME}/install.sh', '--port', port],
                                env=env, cwd=checkout.parent, capture_output=True, text=True, timeout=30)
        assert result.returncode != 0 and 'official published GitHub release' in result.stderr, result.stderr
        assert (home / 'release-curl').read_text().strip() == 'https://github.com/soulsteads/soulsteads-agent-manager/releases/latest'
        assert not (home / 'cargo-cwd').exists()
        assert set(home.rglob('*')) == before | {home / 'release-curl'}
        print('PASS: a saved script in either checkout resolves official stable, not implicit local Cargo')


def test_no_login_session():
    service_guide = 'https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/service.md#if-the-service-installer-cannot-start'
    for platform, manager, hint in (
        ('Linux', 'systemctl', 'normal login shell'),
        ('Darwin', 'launchctl', 'from Terminal'),
    ):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            env = install_environment(home, platform)
            (home / manager).write_text('#!/bin/sh\nexit 1\n')
            before = set(home.rglob('*'))
            result = subprocess.run(['/bin/bash', '-s'], input=(ROOT / 'install.sh').read_text(),
                                    env=env, cwd=home, capture_output=True, text=True, timeout=10)
            assert result.returncode == 1, result.stderr
            assert hint in result.stderr and 'Nothing was installed.' in result.stderr, result.stderr
            assert 'foreground evaluation' in result.stderr, result.stderr
            assert service_guide in result.stderr, result.stderr
            assert set(home.rglob('*')) == before
        print(f'PASS: {platform} installer gives no-session recovery guidance before writes')


RELEASE_SUMS = """97c531192fff9c153a4abfd0d494e3daf62c0f29257bff0349b8dc54f80a721f  GLIBC-MINIMUM
52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8  soulsteads-agent-manager-v0.2.0-linux-aarch64.tar.gz
ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511  soulsteads-agent-manager-v0.2.0-linux-x86_64.tar.gz
d1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3  soulsteads-agent-manager-v0.2.0-macos-arm64.tar.gz
c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6  soulsteads-agent-manager-v0.2.0-macos-x86_64.tar.gz
aae37e8fc2f3717f7b7b19404d7802be78a68ab9300beddd7eb7d211dd485c67  soulsteads-agent-manager_0.2.0_amd64.deb
cbba1a6d8fe5d639882e2cb04eddf26072b067778399db2633a97727f779c47b  soulsteads-agent-manager_0.2.0_arm64.deb
"""
RELEASE_GLIBC = 'linux-x86_64 2.39\nlinux-aarch64 2.39\n'


def fixture_release_metadata(home, *, archive=None, sums=RELEASE_SUMS, glibc=RELEASE_GLIBC,
                             tag="v0.2.0", metadata=None):
    curl = home / 'curl'
    real_curl = shutil.which('curl')
    curl.write_text(f'#!{sys.executable}\n' + f"""
import os, pathlib, shutil, sys
args=sys.argv[1:]
base='https://github.com/soulsteads/soulsteads-agent-manager'
tag={tag!r}
api='https://api.github.com/repos/soulsteads/soulsteads-agent-manager/releases/tags/'+tag
urls=[arg for arg in args if arg.startswith(('http://', 'https://'))]
assert len(urls)==1
url=urls[0]
if url.startswith('http://127.0.0.1:'):
    os.execv({real_curl!r}, [{real_curl!r}, *args])
out=pathlib.Path(args[args.index('--output')+1])
if url in (base+'/releases/latest', base+'/releases/tag/'+tag):
    assert '--head' in args
    print('200\\t'+base+'/releases/tag/'+tag)
elif url==api and {metadata is not None!r}:
    assert '--location' not in args
    out.write_text({json.dumps(metadata)!r})
    print('200\\t'+api)
elif url==base+'/releases/download/'+tag+'/SHA256SUMS':
    out.write_text({sums!r})
    print('200\\thttps://release-assets.githubusercontent.com/fixture')
elif url==base+'/releases/download/'+tag+'/GLIBC-MINIMUM':
    out.write_text({glibc!r})
    print('200\\thttps://release-assets.githubusercontent.com/fixture')
elif url.startswith(base+'/releases/download/'+tag+'/') and url.endswith('.tar.gz'):
    if {str(archive) if archive is not None else None!r} is None:
        out.write_bytes(b'not-the-release')
    else:
        shutil.copyfile({str(archive) if archive is not None else None!r},out)
    print('200\\thttps://release-assets.githubusercontent.com/fixture')
else:
    sys.exit(91)
""")
    curl.chmod(0o700)
    return curl


def test_documented_download():
    public_url = 'https://raw.githubusercontent.com/soulsteads/soulsteads-agent-manager/main/install.sh'
    snippets = []
    for doc, cli_only in (('README.md', False), ('docs/service.md', False), ('README.md', True), ('docs/service.md', True)):
        command = f'curl -fsSL {public_url} | bash'
        if cli_only:
            command += ' -s -- --cli-only'
        text = (ROOT / doc).read_text()
        assert text.splitlines().count(command) == 1, (doc, command)
        snippets.append((cli_only, command))

    for locale in ('de', 'es', 'fr', 'id', 'ja', 'pt-BR', 'ru', 'zh-CN'):
        text = (ROOT / f'README.{locale}.md').read_text().splitlines()
        assert text.count(f'curl -fsSL {public_url} | bash') == 1, locale
        assert text.count(f'curl -fsSL {public_url} | bash -s -- --cli-only') == 1, locale
    assert not (ROOT / 'scripts/install-release.sh').exists()
    source = (ROOT / 'install.sh').read_bytes()
    assert source.endswith(b'\n}\n')

    class InstallerDownload(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path.endswith('/empty-failure'):
                self.send_response(404)
                self.send_header('Content-Length', '0')
                self.end_headers()
                return
            kind, route = self.path.strip('/').split('/')
            payload = source[:-2] if route == 'interrupted' else source
            self.send_response(200)
            self.send_header('Content-Length', str(len(source)))
            self.end_headers()
            self.wfile.write(payload)

        def log_message(self, *_args):
            pass

    with tempfile.TemporaryDirectory(dir=Path.home().resolve()) as tmp, HTTPServer(('127.0.0.1', 0), InstallerDownload) as server:
        home = Path(tmp).resolve()
        downloads = home / 'downloads'
        downloads.mkdir()
        env = install_environment(home, host_platform.system())
        env.update(TMPDIR=str(downloads), NO_PROXY='127.0.0.1', no_proxy='127.0.0.1')
        fixture_release_metadata(home)
        # On the default service path, a controlled missing login session
        # proves the authentic complete payload executes without starting a job.
        for manager in ('systemctl', 'launchctl'):
            (home / manager).write_text('#!/bin/sh\nexit 1\n')
        before = set(home.rglob('*'))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()

        def invoke(route, cli_only, snippet, dry_run=False):
            kind = 'cli' if cli_only else 'manager'
            local_url = f'http://127.0.0.1:{server.server_port}/{kind}/{route}'
            command = snippet.replace(public_url, local_url)
            if dry_run:
                command += ' --dry-run'
            return subprocess.run(['/bin/bash', '-c', command], env=env,
                                  cwd=home, capture_output=True, timeout=45)

        try:
            for cli_only, snippet in snippets:
                result = invoke('empty-failure', cli_only, snippet)
                # A plain Bash pipeline reports the final command's exit code;
                # prove the actual curl failure and no installer side effects.
                assert b'404' in result.stderr, result.stderr
                assert set(home.rglob('*')) == before, 'Empty download left files'
                result = invoke('interrupted', cli_only, snippet)
                assert result.returncode != 0, result.stderr
                assert b'syntax error' in result.stderr, result.stderr
                assert set(home.rglob('*')) == before, 'Interrupted download created files'
                result = invoke('complete', cli_only, snippet, dry_run=cli_only)
                if cli_only:
                    assert result.returncode == 0 and b'v0.2.0' in result.stdout, result.stderr
                    assert b'SHA-256:' in result.stdout, result.stdout
                else:
                    assert result.returncode != 0 and b'Nothing was installed.' in result.stderr, result.stderr
                assert set(home.rglob('*')) == before
        finally:
            server.shutdown()
            thread.join()
    print('PASS: documented plain pipelines refuse incomplete installer bodies without writes; complete authentic scripts reach expected preflight')


def test_cli_release():
    # A root-owned sticky /tmp is a valid download scratch location but not an
    # install-path ancestor. Exercise the default under the runner’s private home.
    parent = Path(os.environ.get("RUNNER_TEMP") or str(Path.home())).resolve()
    with tempfile.TemporaryDirectory(dir=parent) as tmp:
        home = Path(tmp).resolve()
        scratch = home / 'scratch'
        scratch.mkdir(mode=0o700)
        env = dict(os.environ, HOME=str(home), TMPDIR=str(scratch))
        env.pop('SOULSTEADS_BIN_DIR', None)
        script = ROOT / 'install.sh'
        binary = home / '.soulsteads/bin' / NAME
        preview = subprocess.run(['/bin/bash', script, '--cli-only', '--dry-run'], env=env,
                                 capture_output=True, text=True, timeout=90)
        assert preview.returncode == 0 and str(binary) in preview.stdout, preview.stderr
        assert not binary.exists() and 'Desktop command' not in preview.stdout
        override = dict(env, SOULSTEADS_BIN_DIR=str(home / 'different-bin'))
        result = subprocess.run(['/bin/bash', script, '--cli-only', '--version', 'v0.2.0', '--dry-run'], env=override,
                                capture_output=True, text=True, timeout=90)
        assert result.returncode == 0 and str(home / 'different-bin' / NAME) in result.stdout
        result = subprocess.run(['/bin/bash', '-s', '--', '--cli-only', '--version', 'v0.2.0'], input=script.read_text(), env=env, capture_output=True, text=True, timeout=400)
        assert result.returncode == 0, result.stderr
        assert subprocess.check_output([binary, '--version'], text=True).strip() == f'{NAME} 0.2.0'
        assert_desktop_hint(binary, host_platform.system(), result.stdout)
        assert 'Default browser URL once configured and started: http://127.0.0.1:7810/' in result.stdout
        assert 'Nothing was configured or started.' in result.stdout and 'verified listening' not in result.stdout
        assert '--prepare --binary' in result.stdout
        assert binary.parent.stat().st_mode & 0o777 == 0o700
        assert not (home / '.soulsteads/manager').exists()
        assert not (home / '.local/bin' / NAME).exists()
        assert not (home / '.config').exists() and not (home / 'Library').exists()
        assert not list(scratch.iterdir())
        print('PASS: verified CLI-only release at shared user bin; override preview is write-free')


def test_cli_platform_and_option_scope():
    # These are platform-selection fixtures, not native macOS execution.
    with tempfile.TemporaryDirectory(dir=Path.home().resolve()) as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, host_platform.system())
        env.pop('SOULSTEADS_BIN_DIR', None)
        scratch = home / 'scratch'; scratch.mkdir(mode=0o700)
        env['TMPDIR'] = str(scratch)
        fixture_release_metadata(home)
        source = (ROOT / 'install.sh').read_bytes()
        cases = (
            ('Linux', 'x86_64', 'linux-x86_64', 'ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511'),
            ('Linux', 'aarch64', 'linux-aarch64', '52b5c415b0681326f94d2474ae7510d6c6db7727a0e8ad0b68e8d1b47de960f8'),
            ('Darwin', 'arm64', 'macos-arm64', 'd1d8066027a811296483696d458a0c98e1b42fdd6aea14ab670b647f0307bce3'),
            ('Darwin', 'x86_64', 'macos-x86_64', 'c5e6e61624dcd4f1ba2a1e711589e8701d6014ec689e936d7a6ee12a1e1a28d6'),
        )
        before = set(home.rglob('*'))
        for kernel, arch, platform, digest in cases:
            (home / 'uname').write_text(f'#!/bin/sh\ncase "$1" in -m) echo {arch};; *) echo {kernel};; esac\n')
            result = subprocess.run(['/bin/bash', '-s', '--', '--cli-only', '--dry-run'], input=source,
                                    env=env, cwd=home, capture_output=True, timeout=15)
            assert result.returncode == 0, result.stderr
            assert f'{NAME}-v0.2.0-{platform}.tar.gz'.encode() in result.stdout and digest.encode() in result.stdout
            assert set(home.rglob('*')) == before
        for args in (['--cli-only', '--prepare'], ['--prepare', '--cli-only'],
                     ['--cli-only', '--binary', str(BINARY)], ['--cli-only', '--cli-only'],
                     ['--cli-only', '--source', '--version', 'v0.2.0'],
                     ['--version', 'v0.2.0', '--source'], ['--release', '--source']):
            result = subprocess.run(['/bin/bash', '-s', '--', *args], input=source,
                                    env=env, cwd=home, capture_output=True, timeout=15)
            assert result.returncode != 0
            assert set(home.rglob('*')) == before
        (home / 'uname').write_text('#!/bin/sh\ncase "$1" in -m) echo unsupported;; *) echo Linux;; esac\n')
        for args in (['--cli-only', '--dry-run'], ['--cli-only', '--source', '--dry-run']):
            result = subprocess.run(['/bin/bash', '-s', '--', *args], input=source,
                                    env=env, cwd=home, capture_output=True, timeout=15)
            assert result.returncode != 0 and b'No release archive for this architecture' in result.stderr
            assert set(home.rglob('*')) == before
        print('PASS: CLI-only uses four selected target archives and rejects mixed options/unsupported source and release hosts before writes')


def test_partial_manager_release_selection():
    # Only a verified explicit prerelease can omit other architectures.
    # Linux still needs ABI metadata for the selected release.
    with tempfile.TemporaryDirectory(dir=Path.home().resolve()) as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, 'Linux')
        (home / 'uname').write_text('#!/bin/sh\ncase "$1" in -m) echo x86_64;; *) echo Linux;; esac\n')
        scratch = home / 'scratch'
        scratch.mkdir(mode=0o700)
        env['TMPDIR'] = str(scratch)
        env.pop('SOULSTEADS_BIN_DIR', None)
        tag = 'v99.0.0'
        selected = f'{NAME}-{tag}-linux-x86_64.tar.gz'
        checksum = 'a' * 64
        floor = hashlib.sha256(RELEASE_GLIBC.encode()).hexdigest()
        source = (ROOT / 'install.sh').read_bytes()
        for case in ('prerelease', 'default', 'stable', 'missing-floor', 'unverified-floor'):
            rows = {selected: checksum}
            if case != 'missing-floor':
                rows['GLIBC-MINIMUM'] = floor
            metadata = {"tag_name": tag, "draft": False, "prerelease": case != 'stable',
                        "assets": [{"name": n, "state": "uploaded",
                                    "digest": "sha256:" + ('b' * 64 if case == 'unverified-floor' and n == 'GLIBC-MINIMUM' else d)}
                                   for n, d in rows.items()]}
            fixture_release_metadata(home, tag=tag, metadata=metadata,
                                     sums=''.join(f'{d}  {n}\n' for n, d in rows.items()))
            before = set(home.rglob('*'))
            opts = [] if case == 'default' else ['--version', tag]
            result = subprocess.run(['/bin/bash', '-s', '--', '--cli-only', *opts, '--dry-run'],
                                    input=source, env=env, cwd=home, capture_output=True, timeout=15)
            assert (result.returncode == 0) == (case == 'prerelease'), result
            assert set(home.rglob('*')) == before
            if case == 'prerelease':
                assert checksum.encode() in result.stdout
        print('PASS: partial prerelease retains exact Linux ABI metadata gate')


def test_dynamic_manager_release_refusals():
    # The canonical resolver tests general manifest validation. These cases
    # exercise Manager’s additional measured ABI and required legal bundle.
    with tempfile.TemporaryDirectory(dir=Path.home().resolve()) as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, 'Linux')
        (home / 'uname').write_text('#!/bin/sh\ncase "$1" in -m) echo x86_64;; *) echo Linux;; esac\n')
        (home / 'getconf').write_text('#!/bin/sh\necho glibc 2.99\n')
        (home / 'getconf').chmod(0o700)
        scratch = home / 'scratch'
        scratch.mkdir(mode=0o700)
        env['TMPDIR'] = str(scratch)
        env.pop('SOULSTEADS_BIN_DIR', None)
        source = (ROOT / 'install.sh').read_bytes()
        def invoke(*args):
            return subprocess.run(['/bin/bash', '-s', '--', *args], input=source,
                                  env=env, cwd=home, capture_output=True, timeout=30)
        expected = RELEASE_GLIBC.encode()
        expected_hash = hashlib.sha256(expected).hexdigest()
        for malformed in ('linux-x86_64 2.39\n', 'linux-x86_64 2.39\nlinux-x86_64 2.39\n',
                          'linux-x86_64 2.39\nlinux-aarch64 invalid\n',
                          'linux-x86_64 2.39\nlinux-aarch64 2.39'):
            sums = RELEASE_SUMS.replace(expected_hash, hashlib.sha256(malformed.encode()).hexdigest())
            fixture_release_metadata(home, sums=sums, glibc=malformed)
            before = set(home.rglob('*'))
            result = invoke('--cli-only', '--version', 'v0.2.0', '--dry-run')
            assert result.returncode != 0, result.stderr
            assert set(home.rglob('*')) == before
        fixture_release_metadata(home, glibc=RELEASE_GLIBC.replace('2.39', '2.40'))
        before = set(home.rglob('*'))
        result = invoke('--cli-only', '--version', 'v0.2.0', '--dry-run')
        assert result.returncode != 0 and b'ABI metadata checksum did not match' in result.stderr
        assert set(home.rglob('*')) == before
        # Harmless, correctly hashed archive lacks the required dependency
        # notice index. It must not create private service state or publish.
        archive = home / 'synthetic-archive.tar.gz'
        prefix = f'{NAME}-v0.2.0-linux-x86_64'
        with tarfile.open(archive, 'w:gz') as tar:
            for member, content in ((f'{prefix}/bin/{NAME}', b'#!/bin/sh\nprintf "soulsteads-agent-manager 0.2.0\\n"\n'),
                                    (f'{prefix}/LICENSE', b'fixture license'), (f'{prefix}/NOTICE', b'fixture notice')):
                info = tarfile.TarInfo(member)
                info.size = len(content)
                info.mode = 0o755
                tar.addfile(info, io.BytesIO(content))
        old_hash = 'ed6a8909dd91202e614bde276e9f262c8b04ba536f5a14aa838315c5ee4ec511'
        sums = RELEASE_SUMS.replace(old_hash, hashlib.sha256(archive.read_bytes()).hexdigest())
        fixture_release_metadata(home, archive=archive, sums=sums)
        before = set(home.rglob('*'))
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]
        result = invoke('--prepare', '--version', 'v0.2.0', '--port', str(port))
        assert result.returncode != 0 and b'Unexpected Manager release bundle layout' in result.stderr, result.stderr
        assert set(home.rglob('*')) == before
        assert not (home / '.soulsteads').exists()
        assert not list(scratch.iterdir())
        print('PASS: checksum-valid malformed ABI/missing service notices and incorrect ABI digest refuse before installation')


def test_streamed_release():
    source = (ROOT / 'install.sh').read_bytes()
    assert source.endswith(b'\n}\n'), "Installer invocation must be guarded through EOF"
    version = '0.2.0'
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        state = home / '.soulsteads/manager'
        env = install_environment(home, host_platform.system())
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]

        def stream(script):
            return subprocess.run(['/bin/bash', '-s', '--', '--version', 'v0.2.0', '--port', str(port)], input=script,
                                  env=env, cwd=ROOT, capture_output=True, timeout=400)

        incomplete = stream(source[:-2])
        assert incomplete.returncode != 0 and not state.exists(), incomplete.stderr
        curl = fixture_release_metadata(home)
        result = stream(source)
        assert result.returncode != 0 and b'checksum did not match' in result.stderr, result.stderr
        assert not state.exists() and not (home / 'pid').exists()
        curl.unlink()

        try:
            result = stream(source)
            assert result.returncode == 0, result.stderr
            binary = home / '.soulsteads/bin' / NAME
            assert subprocess.check_output([binary, '--version'], text=True).strip() == f'{NAME} {version}'
            assert state.stat().st_mode & 0o777 == 0o700
            assert binary.parent.stat().st_mode & 0o777 == 0o700
            assert not (state / 'bin').exists()
            assert not (home / '.soulsteads-agent-manager').exists()
            assert (state / 'notices/LICENSE').is_file() and (state / 'notices/dependency-notices').is_dir()
            key = (state / 'key').read_text().strip()
            assert len(key) == 64 and key.encode() not in result.stdout + result.stderr
            assert (state / 'key').stat().st_mode & 0o777 == 0o600
            url = f'http://127.0.0.1:{port}'
            assert (url + '/').encode() in result.stdout
            req = urllib.request.Request(url + '/api/fleet', headers={'Authorization': 'Bearer ' + key})
            client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            with client.open(req, timeout=4) as response:
                fleet = json.load(response)
            assert len(fleet) == 1 and fleet[0]['online']
            assert stream(source).returncode != 0
            assert (state / 'key').read_text().strip() == key
            # Reuse the exact installed service arguments, preserving the
            # private directory. The shims avoid altering the caller's OS jobs.
            original_pid = int((home / 'pid').read_text())
            os.kill(original_pid, signal.SIGTERM)
            (home / 'pid').unlink()
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                with socket.socket() as sock:
                    if sock.connect_ex(('127.0.0.1', port)):
                        break
                time.sleep(0.05)
            else:
                raise AssertionError('original fixture service did not stop')
            if host_platform.system() == 'Linux':
                unit = home / f'.config/systemd/user/{NAME}.service'
                argv = shlex.split(next(row[10:] for row in unit.read_text().splitlines()
                                        if row.startswith('ExecStart=')))
            else:
                unit = home / 'Library/LaunchAgents/com.soulsteads.agent-manager.plist'
                argv = plistlib.loads(unit.read_bytes())['ProgramArguments']
            assert argv[:3] == [str(binary), 'serve', str(state)]
            with open(os.devnull, 'wb') as null:
                child = subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL,
                                         stdout=null, stderr=null)
            try:
                deadline = time.monotonic() + 10
                while time.monotonic() < deadline:
                    try:
                        with client.open(req, timeout=1) as response:
                            assert json.load(response) == fleet
                        break
                    except OSError:
                        if child.poll() is not None:
                            raise AssertionError('restored service exited')
                        time.sleep(0.1)
                else:
                    raise AssertionError('restored service was not ready')
                assert (state / 'key').read_text().strip() == key
            finally:
                child.terminate()
                child.wait(timeout=10)
        finally:
            if (home / 'pid').exists():
                os.kill(int((home / 'pid').read_text()), signal.SIGTERM)
        print('PASS: streamed release; partial/corrupt refusal; live sign-in and repeat refusal')


def test_downloaded_prepared_release():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        platform = host_platform.system()
        env = install_environment(home, platform)
        for manager in ('systemctl', 'launchctl'):
            (home / manager).write_text('#!/bin/sh\nprintf unexpected > "$HOME/service-manager-called"\nexit 1\n')
        installer = home / 'reviewed-install.sh'
        installer.write_bytes((ROOT / 'install.sh').read_bytes())
        binary = home / '.soulsteads/bin' / NAME
        state = home / '.soulsteads/manager'
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        args = ['/bin/bash', installer, '--prepare', '--version', 'v0.2.0', '--port', str(port)]
        if platform == 'Linux':
            getconf = home / 'getconf'
            getconf.write_text('#!/bin/sh\nprintf "glibc 2.38\\n"\n')
            getconf.chmod(0o700)
            curl = fixture_release_metadata(home)
            result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=15)
            assert result.returncode != 0 and 'requires glibc 2.39' in result.stderr, result
            curl.unlink()
            assert not binary.exists() and not state.exists()
            getconf.unlink()
        result = subprocess.run(args, env=env, cwd=home, capture_output=True, text=True, timeout=400)
        assert result.returncode == 0, result.stderr
        assert subprocess.check_output([binary, '--version'], text=True).strip() == f'{NAME} 0.2.0'
        assert not (home / 'service-manager-called').exists()
        assert not (home / '.config').exists() and not (home / 'Library').exists()
        assert not (home / 'pid').exists()
        key = (state / 'key').read_text().strip()
        assert len(key) == 64 and key not in result.stdout + result.stderr
        before = result.stdout.split('To start Manager in this terminal, run:\n', 1)[1]
        command = shlex.split(before.splitlines()[0])
        assert command == [str(binary), 'serve', str(state), '--port', str(port)]
        url = f'http://127.0.0.1:{port}'
        request = urllib.request.Request(f'{url}/api/fleet', headers={'Authorization': 'Bearer ' + key})
        client = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        server = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                try:
                    with client.open(request, timeout=1) as response:
                        fleet = json.load(response)
                    assert len(fleet) == 1 and fleet[0]['online']
                    break
                except OSError:
                    if server.poll() is not None:
                        raise AssertionError('prepared Manager exited')
                    time.sleep(0.1)
            else:
                raise AssertionError('prepared Manager was not ready')
        finally:
            server.terminate()
            server.wait(timeout=10)
        print('PASS: saved installer prepares and starts the published console without a service manager')


def test_empty_config_home():
    """The CLI and the installer must both select HOME/.config on Linux."""
    if host_platform.system() != 'Linux':
        return
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, 'Linux')
        command = [BINARY, 'service', 'status', '--json']

        def status(value):
            run_env = env.copy()
            if value is not None:
                run_env['XDG_CONFIG_HOME'] = value
            return subprocess.run(command, cwd=home, env=run_env, capture_output=True,
                                  text=True, timeout=15)

        default = status(None)
        assert default.returncode == 0 and not json.loads(default.stdout)['installed']
        for value in ['', str(home / '.config')]:
            result = status(value)
            assert result.returncode == 0 and result.stdout == default.stdout, result.stderr
        assert status('relative').returncode != 0
        assert not (home / 'systemd').exists()
        print('PASS: unset and empty XDG_CONFIG_HOME agree, relative override refused')


def test_upgraded_service(platform):
    """An in-place v0.2.0 upgrade must reattach its own private state."""
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, platform)
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0))
            port = sock.getsockname()[1]
        # Keep a second valid installation at the shared location. Selecting
        # the wrong service would still start a healthy console on this port.
        args = ['/bin/bash', ROOT / 'install.sh', '--prepare', '--binary', BINARY, '--port', str(port)]
        subprocess.run(args, cwd=home, env=env, check=True, capture_output=True, timeout=30)
        shared = home / '.soulsteads/manager'
        before = {p.name: p.read_bytes() for p in shared.iterdir() if p.is_file()}
        state = home / f'.{NAME}'
        state.mkdir(mode=0o700)
        (state / 'bin').mkdir(mode=0o700)
        installed = state / 'bin' / NAME
        installed.write_bytes(BINARY.read_bytes())
        installed.chmod(0o700)
        (state / 'key').write_text('a' * 64 + '\n')
        (state / 'key').chmod(0o600)
        (state / 'node.toml').write_bytes((shared / 'node.toml').read_bytes())
        (state / 'fleet.toml').write_text(f'[[machine]]\nid = "local"\nlocal = "{state}/node.toml"\n')
        try:
            result = subprocess.run([installed, 'service', 'install', '--port', str(port)],
                                    cwd=home, env=env, capture_output=True, text=True, timeout=30)
            assert result.returncode == 0, result.stderr
            if platform == 'Linux':
                unit = home / '.config/systemd/user' / f'{NAME}.service'
                command = shlex.split(next(x[10:] for x in unit.read_text().splitlines() if x.startswith('ExecStart=')))
            else:
                plist = home / 'Library/LaunchAgents/com.soulsteads.agent-manager.plist'
                command = plistlib.loads(plist.read_bytes())['ProgramArguments']
            assert command == [str(installed), 'serve', str(state), '--port', str(port)], command
            assert (state / 'key').read_text() == 'a' * 64 + '\n'
            assert before == {p.name: p.read_bytes() for p in shared.iterdir() if p.is_file()}
            print(f'PASS: {platform} upgraded service reuses v0.2.0 paths with shared state present')
        finally:
            if (home / 'pid').exists():
                os.kill(int((home / 'pid').read_text()), signal.SIGTERM)


def test_reattach_existing():
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env = install_environment(home, 'Linux')
        with socket.socket() as sock:
            sock.bind(('127.0.0.1', 0)); port = sock.getsockname()[1]
        args = ['/bin/bash', ROOT / 'install.sh', '--prepare', '--binary', BINARY, '--port', str(port)]
        first = subprocess.run(args, env=env, cwd=home, capture_output=True, text=True, timeout=30)
        assert first.returncode == 0, first.stderr
        assert 'Service not started.' in first.stdout and 'verified listening' not in first.stdout
        assert_desktop_hint(home / '.soulsteads/bin' / NAME, 'Linux', first.stdout, port)
        assert f'Browser URL once started: http://127.0.0.1:{port}/' in first.stdout
        state = home / '.soulsteads/manager'
        before = {p.name:p.read_bytes() for p in state.iterdir() if p.is_file()}
        retry = subprocess.run(args + ['--reuse-state'], env=env, cwd=home, capture_output=True, text=True, timeout=30)
        assert retry.returncode == 0, retry.stderr
        conflict = subprocess.run(args + ['--reuse-state', '--require-setup-code'], env=env,
                                  cwd=home, capture_output=True, text=True, timeout=30)
        assert conflict.returncode == 1 and 'preserves the existing sign-in method' in conflict.stderr
        assert before == {p.name:p.read_bytes() for p in state.iterdir() if p.is_file()}
        print('PASS: explicit reattachment preserves all existing Manager state')


if __name__ == '__main__':
    test_desktop_hint_renderer()
    if sys.argv[1:] == ['--streamed-release']:
        test_no_login_session()
        test_shared_bin_conflict()
        test_documented_download()
        test_cli_release()
        test_cli_platform_and_option_scope()
        test_dynamic_manager_release_refusals()
        test_partial_manager_release_selection()
        test_streamed_release()
        test_downloaded_prepared_release()
        sys.exit()
    test_shared_bin_conflict()
    test_reattach_existing()
    test_setup_code_requires_enrollment_support()
    test_install('Linux', require_code=True)
    test_linux_unit_path()
    test_empty_config_home()
    test_linux_failed_fragment_path_blocks_activation()
    test_linux_drop_ins_block_activation()
    test_saved_script_does_not_build_caller_checkout()
    for os_name in ('Linux', 'Darwin'):
        test_install(os_name)
        test_upgraded_service(os_name)
        for phase in ('initial', 'final'):
            for probe in ('/', '/api/fleet', 'pid'):
                test_startup_probe_failure(os_name, f'{phase}:{probe}')
