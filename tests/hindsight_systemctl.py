#!/usr/bin/python3
"""Inert systemctl fixture; bind over /usr/bin/systemctl only inside a test namespace."""
import json
import os
from pathlib import Path
import sys


home = Path(os.environ['HOME'])
assert home.parent.parent == Path('/mnt') and home.name in ('source', 'restored')
assert sys.argv[1:4] == ['--user', '--no-pager', '--no-ask-password']
name = 'soulsteads-hindsight.service'
fragment = home / '.config/systemd/user' / name
record = home / 'supervisor.json'
state = json.loads(record.read_text()) if record.exists() else dict(generation=0, running=False, enabled=False)
verb = sys.argv[4]
if verb == 'list-unit-files':
    assert sys.argv[5:] == ['--no-legend', '--', name] and fragment.exists()
    print(f'{name} disabled enabled')
elif verb == 'show':
    if sys.argv[5:] == ['--property=UnitPath', '--value']:
        print('/fixture/other' if (home / 'wrong-unit-path').exists() else str(fragment.parent))
        sys.exit(0)
    if sys.argv[5:] == ['--all', '--property=LoadState,FragmentPath,DropInPaths', name]:
        if (home / 'foreign-unit').exists():
            print('LoadState=loaded\nFragmentPath=/fixture/other/soulsteads-hindsight.service\nDropInPaths=')
        else:
            print('LoadState=not-found\nFragmentPath=\nDropInPaths=')
        sys.exit(0)
    assert len(sys.argv) == 8 and sys.argv[-1] == name
    exists = fragment.exists()
    live = state['running'] and exists
    values = dict(Id=name, LoadState='loaded' if exists else 'not-found',
                  ActiveState='active' if live else 'inactive', SubState='running' if live else 'dead',
                  MainPID=10000 + state['generation'] if live else 0,
                  InvocationID=f"{state['generation']:032x}" if live else '',
                  UnitFileState=('enabled' if state['enabled'] else 'disabled') if exists else '',
                  FragmentPath=str(fragment) if exists else '',
                  DropInPaths='/fixture/override.conf' if (home / 'drop-in').exists() else '',
                  NeedDaemonReload='no')
    print(''.join(f'{key}={value}\n' for key, value in values.items()), end='')
else:
    assert sys.argv[5:] == ([] if verb == 'daemon-reload' else [name])
    with (home / 'supervisor.calls').open('a') as calls:
        calls.write(verb + '\n')
    match verb:
        case 'enable' | 'disable':
            state['enabled'] = verb == 'enable'
        case 'start' | 'restart':
            state['generation'] += 1
            state['running'] = True
        case 'stop':
            state['running'] = False
        case 'daemon-reload':
            pass
        case _:
            raise AssertionError('unexpected supervisor call')
    record.write_text(json.dumps(state))
