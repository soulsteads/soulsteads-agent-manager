"""Run with MANAGER_BIN and SOULSTEADS_BIN pointing to built executables."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class Recovery(unittest.TestCase):
    def test_hermes_to_recovered_home(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            src, home, copy = (root / n for n in ('profile', 'atlas', 'recovered'))
            src.mkdir(mode=0o700)
            (src / 'SOUL.md').write_text('Synthetic recovery identity\n')
            (src / '.env').write_text('PRIVATE_MARKER=not_for_transfer\n')
            manager = os.environ['MANAGER_BIN']
            cli = os.environ['SOULSTEADS_BIN']
            env = dict(HOME=directory, PATH='/usr/bin:/bin', TMPDIR=directory)

            def call(*args, ok=True, input=None, umask=0o077):
                result = subprocess.run(args, cwd=root, env=env, capture_output=True,
                                        text=True, timeout=30, umask=umask, input=input)
                self.assertEqual(result.returncode == 0, ok, result.stderr)
                return (result.stdout if ok else result.stderr).strip()

            args = [cli, 'import-hermes', 'atlas', '--runtime', 'codex',
                    '--source', src, '--path', home]
            self.assertFalse(json.loads(call(*args))['activation_ready'])
            self.assertFalse(home.exists())
            call(*args, '--apply', '--allow-partial')
            self.assertTrue((src / '.env').exists())
            self.assertFalse((home / '.env').exists())
            original = call('git', '-C', home, 'rev-parse', 'HEAD')
            (home / 'SOUL.md').write_text('Synthetic recovery identity\nSecond revision\n')
            call('git', '-C', home, '-c', 'user.name=Recovery Test',
                 '-c', 'user.email=recovery@example.invalid', 'commit', '-am', 'Second revision')
            head = call('git', '-C', home, 'rev-parse', 'HEAD')
            self.assertEqual(call('git', '-C', home, 'rev-parse', 'HEAD^'), original)
            archive = root / 'snapshot.bundle'
            backup = [manager, 'backup', home, archive, '--cli', cli]
            receipt = json.loads(call(*backup))
            self.assertEqual(receipt['commit'], head)
            self.assertEqual(archive.stat().st_mode & 0o777, 0o600)
            call(*backup, ok=False)

            corrupt = root / 'corrupt'
            call('git', 'clone', '--no-local', home, corrupt)
            tree = call('git', '-C', corrupt, 'rev-parse', 'HEAD^{tree}')
            malformed = call('git', '-C', corrupt, 'hash-object', '-w', '-t', 'commit',
                             '--literally', '--stdin',
                             input=f'tree {tree}\nparent {head}\nauthor Test 0 +0000\n'
                                   'committer Test <test@example.invalid> 0 +0000\n\n'
                                   'Commit with invalid author line\n')
            call('git', '-C', corrupt, 'update-ref', 'HEAD', malformed)
            call(cli, 'verify', '--no-credential-check', corrupt)
            corrupt_archive = root / 'corrupt.bundle'
            error = call(manager, 'backup', corrupt, corrupt_archive, '--cli', cli, ok=False)
            self.assertIn('staged bundle verification failed', error)
            self.assertFalse(corrupt_archive.exists())

            shallow = root / 'shallow'
            call('git', 'clone', '--depth=1', home.as_uri(), shallow)
            self.assertEqual(call('git', '-C', shallow, 'rev-parse', 'HEAD'), head)
            self.assertEqual(call('git', '-C', shallow, 'rev-parse', '--is-shallow-repository'), 'true')
            call(cli, 'verify', '--no-credential-check', shallow)
            shallow_archive = root / 'shallow.bundle'
            error = call(manager, 'backup', shallow, shallow_archive, '--cli', cli, ok=False)
            self.assertIn('shallow Git history', error)
            self.assertFalse(shallow_archive.exists())

            received = root / 'received.bundle'
            shutil.copy2(archive, received)
            restore = [manager, 'restore', received, copy, '--cli', cli, '--sha256']
            self.assertIn('digest mismatch', call(*restore, '0' * 64, ok=False))
            self.assertIn('invalid CLI or digest', call(*restore, 'G' * 64, ok=False))
            self.assertFalse(copy.exists())
            changed = root / 'changed.bundle'
            shutil.copy2(received, changed)
            changed.write_bytes(changed.read_bytes() + b'changed')
            self.assertIn('digest mismatch', call(
                manager, 'restore', changed, copy, '--cli', cli, '--sha256',
                receipt['sha256'].upper(), ok=False))
            self.assertFalse(copy.exists())
            lower_copy = root / 'restored-lowercase'
            lower = json.loads(call(manager, 'restore', received, lower_copy, '--cli', cli,
                                    '--sha256', receipt['sha256']))
            self.assertEqual(lower, receipt)
            # SHA-256 digests are hexadecimal; letter case does not change the bytes.
            upper = receipt['sha256'].upper()
            self.assertNotEqual(upper, receipt['sha256'])
            restored = json.loads(call(*restore, upper, umask=0))
            self.assertEqual(restored['commit'], head)
            self.assertEqual(restored['sha256'], receipt['sha256'])
            self.assertEqual(call('git', '-C', copy, 'rev-parse', 'HEAD'), head)
            self.assertEqual(call('git', '-C', copy, 'rev-parse', 'HEAD^'), original)
            git_dir = copy / '.git'
            self.assertTrue(git_dir.is_dir())
            for path, _, _ in os.walk(git_dir):
                self.assertEqual(Path(path).stat().st_mode & 0o077, 0, path)
            self.assertEqual(call('git', '-C', copy, 'remote'), '')
            self.assertIn('Synthetic recovery identity', (copy / 'SOUL.md').read_text())
            self.assertFalse((copy / '.env').exists())
            call(cli, 'verify', '--no-credential-check', copy)
            call(*restore, receipt['sha256'], ok=False)
            (home / 'SOUL.md').write_text('uncommitted')
            call(manager, 'backup', home, root / 'dirty.bundle', '--cli', cli, ok=False)
            self.assertFalse((root / 'dirty.bundle').exists())


if __name__ == '__main__':
    unittest.main()
