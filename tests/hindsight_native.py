#!/usr/bin/env python3
"""Linux acceptance: real offline wheels, PostgreSQL, auth, and recovery.

Run as a regular user inside a disposable loopback-only namespace. Set
MANAGER_BIN, HINDSIGHT_WHEEL_BUNDLE, HINDSIGHT_UV, HINDSIGHT_PYTHON,
and HINDSIGHT_POSTGRES_BIN (with pgvector available and initdb, postgres,
psql, pg_dump, and pg_restore). Bind the inert tests/hindsight_systemctl.py
fixture over /usr/bin/systemctl inside the namespace and set
HINDSIGHT_TEST_SUPERVISOR=1. systemd-analyze checks unit syntax and the
fixture executes the generated API command directly.
"""
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import secrets
import shlex
import socket
import stat
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request


class Embeddings(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, value):
        data = json.dumps(value).encode()
        self.send_response(status)
        self.send_header('Content-Type', 'application/json')
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.reply(200, {'model_id': 'synthetic-tei'}) if self.path == '/info' else self.reply(404, {})

    def do_POST(self):
        if self.path != '/embed':
            return self.reply(404, {})
        inputs = json.loads(self.rfile.read(int(self.headers['Content-Length'])))['inputs']
        self.reply(200, [[1.0] + [0.0] * 383 for _ in inputs])


def port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def wait_for(check, proc, seconds=40):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline and proc.poll() is None:
        if check():
            return
        time.sleep(0.2)
    raise RuntimeError(f'fixture process did not become ready (exit={proc.poll()})')


@contextlib.contextmanager
def process(args, env, cwd, log, timeout=15):
    with log.open('wb') as out:
        p = subprocess.Popen(args, env=env, cwd=cwd, stdout=out, stderr=subprocess.STDOUT)
        try:
            yield p
        finally:
            if p.poll() is None:
                p.terminate()
                try:
                    p.wait(timeout=timeout)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait(timeout=3)
                    raise RuntimeError('fixture process required forced cleanup')


class Installation:
    def __init__(self, home, db_port, db_name, password, tei_port, tls=False):
        self.home = home
        home.mkdir()
        self.key = secrets.token_hex(24)
        self.password = password
        self.port = port()
        self.env = {'HOME': str(home), 'PATH': '/usr/bin:/bin', 'XDG_RUNTIME_DIR': str(home),
                    'DBUS_SESSION_BUS_ADDRESS': f'unix:path={home}/no-supervisor'}
        self.settings = home / 'input.toml'
        self.settings.write_text(f'''database = "postgres"
 database_url = "postgresql://memory:{password}@127.0.0.1:{db_port}/{db_name}?sslmode={'verify-full' if tls else 'disable'}"
 api_key = "{self.key}"
 llm_provider = "none"
 embeddings_provider = "tei"
 embeddings_url = "http://127.0.0.1:{tei_port}"
''', encoding='utf-8')
        self.install = ('install', '--settings', str(self.settings), '--bundle', os.environ['HINDSIGHT_WHEEL_BUNDLE'],
                        '--uv', os.environ['HINDSIGHT_UV'], '--python', os.environ['HINDSIGHT_PYTHON'], '--port', str(self.port))

    def manager(self, *tail, ok=True):
        p = subprocess.run([os.environ['MANAGER_BIN'], 'hindsight', *tail], env=self.env, cwd=self.home,
                           text=True, capture_output=True, timeout=180)
        for secret in (self.key, self.password):
            assert secret not in p.stdout and secret not in p.stderr, 'credential exposed by Manager'
        assert (p.returncode == 0) == ok, p.stderr
        return json.loads(p.stdout) if ok else p.stderr

    def prepare(self):
        assert self.manager('status')['status'] == 'not_installed'
        preview = self.manager(*self.install)
        assert preview['status'] == 'preview' and preview['listen'] == f'127.0.0.1:{self.port}'
        self.root, self.unit = Path(preview['root']), Path(preview['unit_path'])
        assert not self.root.exists() and not self.unit.exists()
        for sentinel, error in [('wrong-unit-path', 'UnitPath'), ('foreign-unit', 'already exists')]:
            invalid = self.home / sentinel
            invalid.touch()
            assert error in self.manager(*self.install, '--confirm', preview['confirmation'], ok=False)
            invalid.unlink()
            assert not self.root.exists() and not self.unit.exists()
        activation = self.unit.parent / 'default.target.wants' / self.unit.name
        activation.parent.mkdir(parents=True)
        activation.symlink_to(self.unit)
        assert 'activation' in self.manager(*self.install, '--confirm', preview['confirmation'], ok=False)
        assert not self.root.exists() and not self.unit.exists() and activation.is_symlink()
        activation.unlink()
        installed = self.manager(*self.install, '--confirm', preview['confirmation'])
        assert installed['status'] == 'installed' and installed['service_started'] is False
        observed = self.manager('status')
        assert observed['status'] == 'installed' and observed['version'] == '1.4.1'
        assert observed['service']['state'] == 'stopped' and observed['loopback_hindsight_healthy'] is False
        self.env_file = self.root / 'settings.json'
        for p in (self.unit, self.env_file, self.root / 'install.json', self.root / 'requirements.txt'):
            assert stat.S_IMODE(p.stat().st_mode) == 0o600, p
        for secret in (self.key, self.password):
            assert secret not in self.unit.read_text() and secret not in (self.root / 'install.json').read_text()
            assert secret in self.env_file.read_text()
        self.unit_bytes = self.unit.read_bytes()
        verify = subprocess.run(['/usr/bin/systemd-analyze', '--user', 'verify', '--man=no', self.unit],
                                env=self.env, cwd=self.home, text=True, capture_output=True, timeout=15)
        assert verify.returncode == 0, verify.stderr
        assert 'already exists' in self.manager(*self.install, '--confirm', preview['confirmation'], ok=False)
        assert self.unit.read_bytes() == self.unit_bytes
        self.no_listener()

    def request(self, path, authenticated=True, method='GET', data=None, key=None):
        headers = {'Authorization': f'Bearer {key or self.key}'} if authenticated else {}
        if data is not None:
            headers['Content-Type'] = 'application/json'
        request = urllib.request.Request(f'http://127.0.0.1:{self.port}' + path, headers=headers,
                                         method=method, data=None if data is None else json.dumps(data).encode())
        try:
            response = urllib.request.urlopen(request, timeout=4)
        except urllib.error.HTTPError as error:
            response = error
        with response:
            return response.status, json.load(response)

    def ready(self):
        try:
            code, result = self.request('/health', authenticated=False)
            return code == 200 and (result['status'], result['database']) == ('healthy', 'connected')
        except urllib.error.URLError:
            return False

    def no_listener(self):
        with socket.socket() as sock:
            assert sock.connect_ex(('127.0.0.1', self.port)) != 0

    @contextlib.contextmanager
    def running(self):
        directives = [line.split('=', 1) for line in self.unit.read_text().splitlines() if '=' in line]
        unit = dict(directives)
        environment = {'PATH': '/usr/bin:/bin', 'LANG': 'C.UTF-8',
                       'HINDSIGHT_API_MIGRATION_DATABASE_URL': 'postgresql://invalid:invalid@127.0.0.1:1/forbidden'}
        shadow = self.home / 'shadow'
        shadow.mkdir(exist_ok=True)
        (shadow / 'hindsight_api.py').write_text('raise RuntimeError("unreviewed PYTHONPATH was used")')
        environment['PYTHONPATH'] = str(shadow)
        args = shlex.split(unit['ExecStart'])
        assert args[0:2] == ['/usr/bin/env', '-i'] and args[-1] == str(self.port)
        log = self.home / 'api.log'
        try:
            with process(args, environment, unit['WorkingDirectory'], log) as api:
                wait_for(self.ready, api)
                yield
            self.no_listener()
        except RuntimeError as exc:
            raise RuntimeError('generated Hindsight API did not complete; inspect the private fixture') from exc
        finally:
            assert self.key not in log.read_text() and self.password not in log.read_text(), 'credential in upstream API log'

    def require_prepared_database(self):
        try:
            with self.running():
                raise AssertionError('Manager accepted an unprepared PostgreSQL database')
        except RuntimeError:
            assert 'Hindsight database revision does not match' in (self.home / 'api.log').read_text()
        self.no_listener()

    def prepare_database_as_operator(self):
        environment = {'PATH': '/usr/bin:/bin', 'HOME': str(self.root / 'home'), 'LANG': 'C.UTF-8',
                       'PYTHON_DOTENV_DISABLED': '1', **json.loads(self.env_file.read_text())}
        result = subprocess.run([self.root / 'runtime/bin/hindsight-admin', 'run-db-migration', '--schema', 'public',
                                 '--embedding-dimension', '384'], env=environment, cwd=self.root / 'home',
                                capture_output=True, text=True, timeout=35)
        assert self.password not in result.stdout and self.password not in result.stderr
        assert result.returncode == 0, 'upstream database setup failed'

    def rotate_key(self):
        old = self.key
        new = secrets.token_hex(24)
        before = self.env_file.read_bytes()
        settings = self.settings.read_text()
        self.settings.write_text(settings.replace('embeddings_url =', 'embeddings_model = "fixture"\n embeddings_url ='))
        assert 'TEI' in self.manager('configure', '--settings', str(self.settings), ok=False)
        self.settings.write_text(settings.replace(old, new))
        args = ('configure', '--settings', str(self.settings))
        change = self.manager(*args)
        assert change['status'] == 'preview' and change['restart_required'] is True
        assert self.env_file.read_bytes() == before
        self.key = new
        saved = self.manager(*args, '--confirm', change['confirmation'])
        assert saved['status'] == 'configured' and saved['restart_required'] is True
        retained = Path(saved['previous_settings'])
        assert retained.parent == self.root and retained.read_bytes() == before
        assert stat.S_IMODE(retained.stat().st_mode) == 0o600
        assert self.unit.read_bytes() == self.unit_bytes
        self.no_listener()
        return old

    def use_inert_supervisor(self):
        log = self.home / 'supervisor.calls'
        override = self.home / 'drop-in'
        override.touch()
        assert self.manager('start', ok=False)
        assert not log.exists()
        override.unlink()
        assert self.manager('enable')['service']['enabled'] is True
        report = self.manager('start')
        assert report['service']['state'] == 'running' and report['loopback_hindsight_healthy'] is False
        assert self.manager('restart')['service']['state'] == 'running'
        assert 'database_ready' not in self.manager('status')
        api = self.root / 'runtime/bin/hindsight-api'
        broken = api.with_suffix('.retained')
        api.rename(broken)
        assert self.manager('stop')['service']['state'] == 'stopped'
        assert self.manager('disable')['service']['enabled'] is False
        assert 'uninstall --yes' in self.manager('uninstall', ok=False)
        retained = tuple(p.read_bytes() for p in (broken, self.env_file, self.root / 'install.json'))
        assert self.manager('uninstall', '--yes')['status'] == 'retained_state'
        assert tuple(p.read_bytes() for p in (broken, self.env_file, self.root / 'install.json')) == retained
        assert self.manager('status')['status'] == 'retained_state' and not self.unit.exists()
        assert log.read_text().splitlines() == ['enable', 'start', 'restart', 'stop', 'disable', 'daemon-reload']


def main():
    os.umask(0o077)
    assert os.environ.get('HINDSIGHT_TEST_SUPERVISOR') == '1'
    with tempfile.TemporaryDirectory(prefix='hs-native-') as tmp:
        home = Path(tmp).resolve()
        pg_bin = Path(os.environ['HINDSIGHT_POSTGRES_BIN'])
        pg_port = port()
        env = {'PATH': '/usr/bin:/bin', 'HOME': str(home), 'LC_ALL': 'C.UTF-8',
               'PGHOST': str(home), 'PGPORT': str(pg_port), 'PGDATABASE': 'postgres', 'PGUSER': 'fixture_admin'}
        password = secrets.token_hex(24)

        def pg(exe, *args, connection=None):
            run = subprocess.run([pg_bin / exe, *args], env=env | (connection or {}), cwd=home,
                                 capture_output=True, text=True, timeout=50)
            assert password not in run.stdout and password not in run.stderr
            assert run.returncode == 0, run.stderr
            return run.stdout

        pg('initdb', '-D', home / 'db', '--username=fixture_admin', '--encoding=UTF8', '--no-locale',
           '--auth-local=trust', '--auth-host=scram-sha-256')
        for name in ('trusted', 'untrusted'):
            subprocess.run(['/usr/bin/openssl', 'req', '-x509', '-nodes', '-newkey', 'rsa:2048', '-days', '2',
                            '-subj', '/CN=127.0.0.1', '-addext', 'subjectAltName=IP:127.0.0.1',
                            '-keyout', home / f'{name}.key', '-out', home / f'{name}.crt'],
                           check=True, timeout=20, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        with process([pg_bin / 'postgres', '-D', home / 'db', '-h', '127.0.0.1', '-p', str(pg_port),
                      '-k', home, '-c', 'unix_socket_permissions=0700', '-c', 'ssl=on',
                      '-c', f'ssl_cert_file={home / "trusted.crt"}', '-c', f'ssl_key_file={home / "trusted.key"}'],
                     env, home, home / 'postgres.log') as postgres:
            wait_for(lambda: (home / f'.s.PGSQL.{pg_port}').exists() and subprocess.run(
                [pg_bin / 'psql', '-XAtqc', 'SELECT 1'], env=env, cwd=home,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=2).returncode == 0, postgres)
            # Send the password over stdin, not process arguments.
            create = subprocess.run([pg_bin / 'psql', '-Xq', '-v', 'ON_ERROR_STOP=1'], env=env, cwd=home,
                                    input=f"CREATE ROLE memory LOGIN PASSWORD '{password}';\n", text=True,
                                    stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10)
            assert create.returncode == 0
            for database in ('source_memory', 'restored_memory'):
                pg('psql', '-Xq', '-v', 'ON_ERROR_STOP=1', '-c', f'CREATE DATABASE {database} OWNER memory')
            pg('psql', '-Xq', '-v', 'ON_ERROR_STOP=1', '-d', 'source_memory', '-c', 'CREATE EXTENSION vector')
            with http.server.ThreadingHTTPServer(('127.0.0.1', 0), Embeddings) as tei:
                thread = threading.Thread(target=tei.serve_forever, daemon=True)
                thread.start()
                try:
                    source = Installation(home / 'source', pg_port, 'source_memory', password, tei.server_port)
                    source.prepare()
                    (source.home / '.env').write_text(
                        'HINDSIGHT_API_TENANT_EXTENSION=hindsight_api.extensions.builtin.tenant:DefaultTenantExtension\n')
                    pg('psql', '-Xq', '-v', 'ON_ERROR_STOP=1', '-d', 'source_memory', '-c',
                       "CREATE FUNCTION public.banks_needing_consolidation() RETURNS integer LANGUAGE sql AS 'SELECT 17'")
                    source.require_prepared_database()
                    assert pg('psql', '-XAtqc', 'SELECT public.banks_needing_consolidation()', '-d', 'source_memory').strip() == '17'
                    assert pg('psql', '-XAtqc', "SELECT to_regclass('public.alembic_version') IS NULL", '-d', 'source_memory').strip() == 't'
                    pg('psql', '-Xq', '-v', 'ON_ERROR_STOP=1', '-d', 'source_memory', '-c',
                       'DROP FUNCTION public.banks_needing_consolidation()')
                    source.require_prepared_database()
                    source.prepare_database_as_operator()
                    bank = '/v1/default/banks/manager-acceptance'
                    banks = '/v1/default/banks?q=manager-acceptance'
                    with source.running():
                        assert source.request(banks, False)[0] == 401
                        code, value = source.request(bank, method='PUT', data={'name': 'Synthetic recovery bank'})
                        assert 200 <= code < 300 and value['bank_id'] == 'manager-acceptance'
                        original = source.request(banks)
                        assert original[0] == 200 and original[1]['total'] == 1
                    retired = source.rotate_key()
                    with source.running():
                        assert source.request(banks, key=retired)[0] == 401
                        assert source.request(banks) == original
                    archive = home / 'recovery.pgdump'
                    pg('pg_dump', '--format=custom', '--file', archive, 'source_memory')
                    assert stat.S_IMODE(archive.stat().st_mode) == 0o600
                    checksum = hashlib.sha256(archive.read_bytes()).digest()
                    assert 'EXTENSION - vector' in pg('pg_restore', '--list', archive)
                    pg('pg_restore', '--exit-on-error', '--dbname=restored_memory', archive)
                    restored = Installation(home / 'restored', pg_port, 'restored_memory', password, tei.server_port, tls=True)
                    restored.prepare()
                    ca = restored.root / 'home/.postgresql/root.crt'
                    ca.parent.mkdir()
                    ca.write_bytes((home / 'untrusted.crt').read_bytes())
                    tls_probe = subprocess.run([restored.root / 'runtime/bin/python', '-I', '-c',
                        'import asyncio, asyncpg, json, os, sys; d=json.load(open(sys.argv[1])); asyncio.run(asyncpg.connect(d["HINDSIGHT_API_DATABASE_URL"],timeout=4))',
                        restored.env_file], env={'HOME': str(ca.parent.parent), 'PATH': '/usr/bin:/bin'},
                        text=True, capture_output=True, timeout=10)
                    assert tls_probe.returncode != 0 and 'CERTIFICATE_VERIFY_FAILED' in tls_probe.stderr
                    assert password not in tls_probe.stderr and password not in tls_probe.stdout
                    ca.write_bytes((home / 'trusted.crt').read_bytes())
                    with restored.running():
                        assert restored.request(banks, False)[0] == 401
                        assert restored.request(banks) == original
                        if os.environ.get('HINDSIGHT_TEST_SUPERVISOR') == '1':
                            # The shim observes no process. Report both observations independently.
                            report = restored.manager('status')
                            assert report['service']['state'] == 'stopped'
                            assert report['loopback_hindsight_healthy'] is True
                            try:
                                restored.unit.write_bytes(restored.unit_bytes + b'\n# externally edited\n')
                                edited = restored.manager('status')
                                assert edited['service'] is None and edited['loopback_hindsight_healthy'] is True
                                assert edited['unit_status'] == 'conflict'
                                restored.unit.unlink()
                                missing = restored.manager('status')
                                assert missing['service'] is None and missing['loopback_hindsight_healthy'] is True
                                assert missing['unit_status'] == 'absent' and missing['status'] == 'retained_state'
                            finally:
                                restored.unit.write_bytes(restored.unit_bytes)
                    pg('psql', '-Xq', '-v', 'ON_ERROR_STOP=1', '-d', 'restored_memory', '-c',
                       "ALTER TABLE public.kb_passages DROP COLUMN view_of; "
                       "ALTER TABLE public.kb_staged_passages DROP COLUMN view_of; "
                       "UPDATE public.alembic_version SET version_num='d8f3b1a6c2e9'")
                    restored.require_prepared_database()
                    assert pg('psql', '-XAtqc', 'SELECT version_num FROM public.alembic_version', '-d', 'restored_memory').strip() == 'd8f3b1a6c2e9'
                    assert pg('psql', '-XAtqc', "SELECT count(*) FROM information_schema.columns WHERE table_schema='public' AND table_name IN ('kb_passages','kb_staged_passages') AND column_name='view_of'", '-d', 'restored_memory').strip() == '0'
                    if os.environ.get('HINDSIGHT_TEST_SUPERVISOR') == '1':
                        restored.use_inert_supervisor()
                    assert hashlib.sha256(archive.read_bytes()).digest() == checksum
                    with source.running():
                        assert source.request(banks) == original
                finally:
                    tei.shutdown()
                    thread.join(timeout=5)
    print('Verified offline install, unit syntax, real Hindsight and PostgreSQL readiness, key rotation, restart, and independent PostgreSQL dump/restore. Embeddings were synthetic; no native supervisor or live routing was used.')
    if os.environ.get('HINDSIGHT_TEST_SUPERVISOR') == '1':
        print('Verified lifecycle CLI and retained-state removal against an inert user-supervisor fixture.')


if __name__ == '__main__':
    main()
