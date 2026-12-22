const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, '../web/manager.js'), 'utf8');
const start = source.indexOf('} else if (tab === "Machines") {');
assert.ok(start >= 0);
const body = source.slice(source.indexOf('\n', start) + 1);
const end = body.search(/^    } else/m);
assert.ok(end > 0);
const machines = [
  { id: 'local', hostname: 'control.example', transport: 'local', resources: [], online: true },
  { id: 'forge', hostname: null, transport: 'ssh', resources: [], online: false },
];
function render(query) {
  const headings = [], inspected = [];
  vm.runInNewContext(body.slice(0, end), {
    machineLabel: (machine) => machine.hostname || machine.id,
    machines, match: (...fields) => fields.some((field) => String(field).includes(query)),
    paginate: (rows, fn) => fn(rows), grid: () => {}, box: () => {}, badge: () => {},
    number: Intl.NumberFormat('en-US'),
    el: (tag, value) => { if (tag === 'h3') headings.push(value); },
    inspectMachineButton: (id) => inspected.push(id),
  });
  return { headings, inspected };
}
assert.deepEqual(render(''), { headings: ['control.example', 'forge'], inspected: ['local', 'forge'] });
for (const query of ['control.example', 'local']) {
  assert.deepEqual(render(query), { headings: ['control.example'], inspected: ['local'] });
}
console.log('Machine hostname rendering, search, fallback, and stable IDs passed');
