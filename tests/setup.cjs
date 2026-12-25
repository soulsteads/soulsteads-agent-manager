// Run from a private scratch cwd with MANAGER_BIN, CHROMIUM and SOULSTEADS_BIN.
const { after, before, test } = require("node:test");
const assert = require("node:assert/strict");
const { spawn, spawnSync } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { createInterface } = require("node:readline");
const { chromium } = require("playwright");

const manager = process.env.MANAGER_BIN;
let root, browser, installed, origin;
const children = [];
const key = randomBytes(32).toString("hex");
const write = (file, data) => fs.writeFileSync(file, data, { mode: 0o600 });
const env = (home) => ({
  HOME: home,
  PATH: "/usr/bin:/bin",
  TMPDIR: home,
  XDG_RUNTIME_DIR: home,
  DBUS_SESSION_BUS_ADDRESS: `unix:path=${home}/no-session-bus`,
});
const nodePolicy = (dir) => path.join(dir, "node.toml");
const fleetPolicy = (dir) => path.join(dir, "fleet.toml");
const node = (dir, id) => {
  const result = spawnSync(manager, ["node", nodePolicy(dir)], {
    env: env(root),
    input: JSON.stringify({ op: "inventory", node: id }),
    encoding: "utf8",
    timeout: 5000,
  });
  assert.equal(result.status, 0, result.error || result.stderr);
  return JSON.parse(result.stdout).resources;
};
function privateDir(parent, name) {
  const dir = path.join(parent, name);
  fs.mkdirSync(dir, { mode: 0o700 });
  return dir;
}
async function serve(dir) {
  write(path.join(dir, "key"), key);
  const child = spawn(manager, ["serve", dir, "--port", "0"], {
    env: env(root),
    stdio: ["ignore", "pipe", "inherit"],
  });
  children.push(child);
  const lines = createInterface({ input: child.stdout });
  try {
    const [url] = await once(lines, "line", { signal: AbortSignal.timeout(5000) });
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    return url;
  } finally {
    lines.close();
  }
}

before(async () => {
  root = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "setup-")));
  installed = privateDir(root, "installed");
  write(fleetPolicy(installed), `[[machine]]\nid = "local"\nlocal = "${nodePolicy(installed)}"\n`);
  origin = await serve(installed);
  write(nodePolicy(installed), `id = "local"\n\n[[resource]]\nid = "console"\nkind = "manager"\nport = ${new URL(origin).port}\n`);
  browser = await chromium.launch({
    executablePath: process.env.CHROMIUM,
    chromiumSandbox: true,
    env: { ...env(root), TMPDIR: "/proc/self/cwd" },
  });
});
after(async () => {
  try {
    await browser?.close();
  } finally {
    try {
      for (const child of children.reverse()) {
        if (child.exitCode !== null || child.signalCode) continue;
        child.kill();
        try {
          await once(child, "exit", { signal: AbortSignal.timeout(3000) });
        } catch {
          child.kill("SIGKILL");
          await once(child, "exit", { signal: AbortSignal.timeout(3000) });
        }
      }
    } finally {
      if (root) fs.rmSync(root, { recursive: true, force: true });
    }
  }
});

async function setup(t) {
  const page = await browser.newPage();
  t.after(() => page.close());
  page.setDefaultTimeout(2000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route("**/*", (route) =>
    new URL(route.request().url()).origin === origin ? route.continue() : route.abort(),
  );
  const button = (name) => page.getByRole("button", { name, exact: true });
  assert.equal((await page.goto(origin)).status(), 200);
  await page.getByLabel("Access key").fill(key);
  await button("Sign in").click();
  await button("Setup").click();
  const plan = page.locator("#plan");
  return {
    page, plan,
    field: (label) => page.getByRole("combobox", { name: label, exact: true }).or(
      page.getByRole("textbox", { name: new RegExp(`^${label}(?: \\(optional\\))?$`) }),
    ),
    blocks: () => plan.locator("pre").allTextContents(),
    build: async () => {
      await button("Build instructions").click();
      assert.deepEqual(errors, []);
    },
  };
}

async function api(url, resource) {
  const response = await fetch(`${url}/api/${resource}`, {
    headers: { Authorization: `Bearer ${key}` },
    signal: AbortSignal.timeout(5000),
  });
  assert.equal(response.status, 200);
  return response.json();
}

test("Manager registration produces a TCP-only policy the real node accepts", async (t) => {
  const { field, plan, blocks, build } = await setup(t);
  const componentOptions = await field("Component").locator("option").evaluateAll((options) => options.map((option) => option.value));
  for (const unsupported of ["acp", "computer", "chat-connector", "skillstore-rust"])
    assert.equal(componentOptions.includes(unsupported), false, unsupported);
  const draft = privateDir(root, "new-manager");
  await field("Node policy file").fill(nodePolicy(draft));
  // Values entered for another kind must not leak when switching to Manager.
  await field("Component").selectOption("hermes");
  await field("User service").fill("fixture.service");
  await field("Profile, Home or file").fill("/srv/fixture");
  await field("Native web URL").fill("https://fixture.invalid/");
  await field("Component").selectOption("manager");
  await build();
  assert.match(await plan.innerText(), /port.*1.*65535/i, "Manager must require a valid port instead of asking for a path or unit");
  assert.deepEqual(await blocks(), []);
  for (const forbidden of ["Logical agent ID", "User service", "Profile, Home or file", "Native web URL"]) {
    assert.equal(await field(forbidden).isVisible(), false, forbidden);
  }
  const port = new URL(origin).port;
  await field("Loopback TCP port").fill(port);
  await build();
  const [policy, fleet] = await blocks();
  assert.match(policy, new RegExp(`^id = "east"[\\s\\S]*kind = "manager"\\nport = ${port}$`));
  assert.doesNotMatch(policy, /\b(?:agents|unit|path|cli|control)\s*=/);
  assert.doesNotMatch(fleet, /\[\[app\]\]/);
  write(nodePolicy(draft), policy);
  const [resource] = node(draft, "east");
  assert.equal(resource.kind, "manager");
  assert.equal(resource.listening, true);
  assert.deepEqual(resource.agents, []);
  assert.deepEqual(resource.actions, []);
});

test("other components accept just a port or a port plus observations", async (t) => {
  const { field, plan, blocks, build } = await setup(t);
  const draft = privateDir(root, "new-openclaw");
  await field("Node policy file").fill(nodePolicy(draft));
  await field("Component").selectOption("openclaw");
  await field("Native web URL").fill("https://fixture.invalid/");
  await build();
  assert.match(await plan.innerText(), /provide.*path.*service.*port/i);
  assert.deepEqual(await blocks(), []);
  await field("Native web URL").fill("");
  const portField = field("Loopback TCP port");
  for (const invalid of ["0", "65536", "01", "1e3", "1.5", " 42"]) {
    await portField.fill(invalid);
    await build();
    assert.match(await plan.innerText(), /port.*1.*65535/i, invalid);
    assert.deepEqual(await blocks(), []);
  }
  for (const port of ["1", "65535", new URL(origin).port]) {
    await portField.fill(port);
    await build();
    const [policy] = await blocks();
    assert.match(policy, new RegExp(`\\nport = ${port}$`));
    assert.doesNotMatch(policy, /\b(?:agents|unit|path|cli|control)\s*=/);
    if (port !== new URL(origin).port) continue;
    write(nodePolicy(draft), policy);
    const [resource] = node(draft, "east");
    assert.equal(resource.kind, "openclaw");
    assert.equal(resource.listening, true);
    assert.deepEqual(resource.agents, []);
    assert.deepEqual(resource.actions, []);
  }
  const state = privateDir(draft, "openclaw-state");
  write(path.join(state, "openclaw.json"), "{}\n");
  await field("Profile, Home or file").fill(state);
  await field("Logical agent ID").fill("Agent.v2");
  await field("User service").fill("setup-synthetic-openclaw.service");
  await field("Native web URL").fill("https://fixture.invalid/");
  await build();
  assert.match(await plan.innerText(), /state directory containing openclaw\.json, not the workspace/i);
  const [policy, fleet] = await blocks();
  write(nodePolicy(draft), policy);
  const [resource] = node(draft, "east");
  assert.equal(resource.presence, "present");
  assert.equal(resource.listening, true);
  assert.equal(resource.unit, "setup-synthetic-openclaw.service");
  assert.deepEqual(resource.agents, ["Agent.v2"]);
  assert.deepEqual(resource.actions, []);
  assert.match(fleet, /\[\[app\]\]\nnode = "east"\nresource = "atlas"/);
  write(fleetPolicy(draft), fleet);
  const url = await serve(draft);
  assert.equal((await api(url, "fleet"))[0].online, true);
  assert.equal((await api(url, "apps"))[0].url, "https://fixture.invalid/");
});

test("add to an installed machine without repeating its node or machine identity", async (t) => {
  const { field, plan, blocks, build } = await setup(t);
  const scope = field("Machine registration");
  assert.equal(await scope.count(), 1, "Setup needs a way to add to an existing machine");
  await scope.selectOption({ label: "Existing machine" });
  assert.equal(await field("Connection").isVisible(), false);
  await field("Machine ID").fill("local");
  await field("Node policy file").fill(nodePolicy(installed));
  await field("Component").selectOption("openclaw");
  await field("Resource ID").fill("gateway-probe");
  await field("Loopback TCP port").fill(new URL(origin).port);
  await build();
  const text = await plan.innerText();
  assert.match(text, /wait for pending (?:work|actions).*finish/i);
  assert.match(text, /keep.*existing.*id/i);
  assert.match(text, /leave.*fleet\.toml.*unchanged/i);
  assert.match(text, /refresh.*no restart/i);
  const [addition, ...other] = await blocks();
  assert.deepEqual(other, []);
  assert.match(addition, /^\[\[resource\]\]\nid = "gateway-probe"/);
  const before = fs.readFileSync(fleetPolicy(installed), "utf8");
  fs.appendFileSync(nodePolicy(installed), `\n${addition}\n`);
  const inventory = await api(origin, "fleet");
  assert.deepEqual(inventory.map((m) => m.id), ["local"]);
  assert.equal(inventory[0].online, true);
  assert.deepEqual(inventory[0].resources.map((r) => r.id), ["console", "gateway-probe"]);
  assert(inventory[0].resources.every((r) => r.listening && !r.actions.length));
  assert.equal(fs.readFileSync(fleetPolicy(installed), "utf8"), before);

  await field("Native web URL").fill("http://127.0.0.1:7878");
  await build();
  const [sameResource, app] = await blocks();
  assert.match(app, /url = "http:\/\/127\.0\.0\.1:7878\//);
  assert.equal(sameResource, addition);
  assert.match(app, /^\[\[app\]\]\nnode = "local"\nresource = "gateway-probe"/);
  assert.doesNotMatch(app, /\[\[machine\]\]/);
  assert.match(await plan.innerText(), /restart only manager/i);
  const restarted = privateDir(root, "installed-with-app");
  write(fleetPolicy(restarted), `${before}\n${app}\n`);
  const url = await serve(restarted);
  assert.deepEqual((await api(url, "fleet")).map((m) => m.id), ["local"]);
  assert.equal((await api(url, "apps"))[0].resource, "gateway-probe");
});

test("OpenClaw migration renders local inspect, apply and offline verification commands", async (t) => {
  const { page, field, plan, blocks, build } = await setup(t);
  const task = field("Task");
  assert.equal(await task.locator("option").filter({ hasText: /^Migrate from OpenClaw$/ }).count(), 1,
    "Setup has no OpenClaw migration task");
  await task.selectOption({ label: "Migrate from OpenClaw" });
  assert.equal(await field("Connection").isVisible(), false);

  const fixture = privateDir(root, "migration");
  const workspace = privateDir(fixture, "workspace");
  const state = privateDir(fixture, "state");
  const skills = privateDir(workspace, "skills");
  const skill = privateDir(skills, "example");
  const dest = path.join(fixture, "new-home");
  const cli = process.env.SOULSTEADS_BIN;
  const sources = new Map([
    [path.join(workspace, "AGENTS.md"), "# Synthetic instructions\n"],
    [path.join(workspace, "SOUL.md"), "# Synthetic Soul\n"],
    [path.join(workspace, "MEMORY.md"), "SYNTHETIC_UNSELECTED_MEMORY\n"],
    [path.join(skill, "SKILL.md"), "---\nname: example\ndescription: Fixture\n---\n"],
    [path.join(state, "openclaw.json"), '{"fixture":"SYNTHETIC_STATE_MARKER"}\n'],
    [path.join(state, ".env"), "FIXTURE_KEY=SYNTHETIC_CREDENTIAL_MARKER\n"],
  ]);
  for (const [file, bytes] of sources) write(file, bytes);
  const unexpected = [];
  await page.waitForLoadState("networkidle");
  page.on("request", (request) => unexpected.push(request.url()));
  const workspaceField = field("OpenClaw workspace directory");
  await field("Home name").fill("fixture-atlas");
  await field("Target runtime").selectOption("codex");
  await field("New Home directory").fill(dest);
  await field("Agent Home executable").fill(cli);
  await workspaceField.fill("relative/workspace");
  await build();
  assert.match(await plan.innerText(), /Check OpenClaw workspace directory/);
  assert.deepEqual(await blocks(), []);
  await workspaceField.fill(workspace);
  for (const overlapping of [workspace, path.join(workspace, "new-home"), fixture]) {
    await field("New Home directory").fill(overlapping);
    await build();
    assert.match(await plan.innerText(), /outside.*workspace|separate.*workspace/i);
    assert.deepEqual(await blocks(), []);
  }
  await field("New Home directory").fill(dest);
  await build();
  const text = await plan.innerText();
  assert.match(text, /workspace.*not.*state.*openclaw\.json/i);
  assert.match(text, /review.*(?:secrets|credentials)/i);
  assert.match(text, /does not launch|no runtime is launched/i);
  assert.deepEqual(unexpected, [], "building the checklist must not send browser requests");
  assert.equal(fs.existsSync(dest), false, "building a plan must not create a Home");

  const commands = await blocks();
  const inspectCommand = `umask 077\n${cli} import-openclaw fixture-atlas --runtime codex --workspace ${workspace} --path ${dest}`;
  assert.deepEqual(commands, [
    inspectCommand,
    `${inspectCommand} --apply`,
    `${cli} verify --no-credential-check --format text ${dest}`,
  ]);
  const run = (command) => {
    const result = spawnSync("/bin/sh", ["-ec", command], {
      cwd: fixture,
      env: env(root),
      encoding: "utf8",
      timeout: 10000,
    });
    assert.equal(result.status, 0, result.error || result.stderr);
    return result.stdout;
  };
  const check = (output, status) => {
    const report = JSON.parse(output);
    assert.equal(report.status, status);
    assert.deepEqual(report.files, ["AGENTS.md", "SOUL.md"]);
    assert.deepEqual(report.skills, []);
    assert.equal(report.curated_memory, "not-selected");
    assert(report.not_transferred.includes("credentials"));
    assert(report.not_transferred.includes("gateway-config"));
    assert.equal(report.activation_ready, false);
  };
  check(run(commands[0]), "inspected");
  assert.equal(fs.existsSync(dest), false);
  check(run(commands[1]), "imported");
  assert.match(fs.readFileSync(path.join(dest, "AGENTS.md"), "utf8"), /Synthetic instructions/);
  assert.doesNotMatch(fs.readFileSync(path.join(dest, "MEMORY.md"), "utf8"), /SYNTHETIC_UNSELECTED_MEMORY/);
  for (const rel of ["skills/example", ".env", "openclaw.json"])
    assert.equal(fs.existsSync(path.join(dest, rel)), false, rel);
  for (const [file, bytes] of sources) assert.equal(fs.readFileSync(file, "utf8"), bytes);
  fs.renameSync(workspace, `${workspace}-moved`);
  const verified = run(commands[2]);
  assert.match(verified, /Home checks \(offline\): passed/);
  assert.match(verified, /Selected runtime: codex \(execution not tested\)/);
});
