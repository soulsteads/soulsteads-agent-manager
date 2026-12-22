const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '../web/manager.js'), 'utf8');
function section(first, next) {
  const start = source.indexOf(first);
  const end = source.indexOf(next, start + first.length);
  assert.ok(start >= 0 && end > start);
  return source.slice(start, end);
}

const machines = [
  { id: 'local', hostname: 'control.example', transport: 'local', resources: [], online: true },
  { id: 'forge', hostname: null, transport: 'ssh', resources: [], online: false },
  { id: 'ssh-a', hostname: 'Lab.Example', transport: 'ssh', vault_ssh: true, resources: [], online: true },
  { id: 'ssh-b', hostname: 'lab.example', transport: 'ssh', vault_ssh: true, resources: [], online: false },
  { id: 'ipv6-a', hostname: '2001:0DB8:0:0::1', transport: 'ssh', resources: [], online: true },
  { id: 'ipv6-b', hostname: '2001:db8::1', transport: 'ssh', resources: [], online: true },
];
const dom = new Map();
function $(id) {
  if (!dom.has(id)) dom.set(id, {
    dataset: {},
    focus() {},
    replaceChildren() {},
    append() {},
    showModal() {},
    setAttribute() {},
    removeAttribute() {},
  });
  return dom.get(id);
}
const context = vm.createContext({
  URL,
  $,
  fleet: machines,
  Date,
  readAt: Date.now(),
  busy: false,
  intent: null,
  crypto: { randomUUID: () => 'fixture-ticket' },
  cap: (text) => text[0].toUpperCase() + text.slice(1),
  registeredServiceImpact() {},
  nativeLinks() {},
  resetHermesInstall() {},
  text() {},
});
vm.runInContext(section('  function machineNameKey(', '  function openMachineEnrollment('), context);
vm.runInContext(section('  function showHermesInstallTarget(', '  function syncDiscovery('), context);
vm.runInContext(section('  function confirm(m, r, action)', '  $("go").onclick'), context);

const start = source.indexOf('} else if (tab === "Machines") {');
assert.ok(start >= 0);
const body = source.slice(source.indexOf('\n', start) + 1);
const end = body.search(/^    } else/m);
assert.ok(end > 0);
function render(query) {
  const headings = [], inspected = [];
  vm.runInNewContext(body.slice(0, end), {
    machineLabel: context.machineLabel,
    machines, match: (...fields) => fields.some((field) => String(field).includes(query)),
    paginate: (rows, fn) => fn(rows), grid: () => {}, box: () => {}, badge: () => {},
    number: Intl.NumberFormat('en-US'),
    el: (tag, value) => { if (tag === 'h3') headings.push(value); },
    inspectMachineButton: (id) => inspected.push(id),
  });
  return { headings, inspected };
}
assert.deepEqual(render(''), {
  headings: ['control.example', 'forge', 'Lab.Example · ssh-a', 'lab.example · ssh-b',
    '2001:0DB8:0:0::1 · ipv6-a', '2001:db8::1 · ipv6-b'],
  inspected: ['local', 'forge', 'ssh-a', 'ssh-b', 'ipv6-a', 'ipv6-b'],
});
for (const query of ['control.example', 'local']) {
  assert.deepEqual(render(query), { headings: ['control.example'], inspected: ['local'] });
}

let picker;
Object.assign(context, {
  tab: 'Hermes',
  apps: [{ node: 'stale-target' }, { node: 'control.example' }],
  receipts: [],
  select: (id, title, options) => {
    assert.equal(id, 'machine');
    assert.equal(title, 'All machines');
    picker = new Map(options);
  },
});
vm.runInContext(section('    const machineIds = new Set(', '    const groups = new Set('), context);
assert.equal(picker.size, 8);
assert.equal(new Set(picker.values()).size, picker.size);
assert.equal(picker.get('control.example'), 'control.example · control.example');
assert.equal(picker.get('local'), 'control.example · local');
assert.equal(picker.get('forge'), 'forge');
assert.equal(picker.get('stale-target'), 'stale-target');
assert.equal(picker.get('ssh-a'), 'Lab.Example · ssh-a');
assert.equal(picker.get('ssh-b'), 'lab.example · ssh-b');
assert.equal(picker.get('ipv6-a'), '2001:0DB8:0:0::1 · ipv6-a');
assert.equal(picker.get('ipv6-b'), '2001:db8::1 · ipv6-b');

context.showHermesInstallTarget('ssh-b');
assert.match($('hermesInstallTarget').textContent, /^Target: lab\.example · ssh-b · Vault-backed SSH/);
context.showHermesInstallTarget('stale-target');
assert.match($('hermesInstallTarget').textContent, /^Target: stale-target\. Inventory unavailable/);
context.confirm(machines[2], {
  id: 'service', kind: 'messaging', unit: 'service.service', revision: 'fixture',
  service: { state: 'active', invocation: 'old' }, agents: [],
}, 'restart');
assert.equal($('question').textContent, 'Restart Lab.Example · ssh-a / service?');
assert.equal(context.intent.node, 'ssh-a');

console.log('Machine hostname rendering, unique picker labels, exact action targets and stable IDs passed');
