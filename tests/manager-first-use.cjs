"use strict";
// Proposed hosted Linux integration: current-source Manager and its exact stable
// catalog pins. No user-service activation, external accounts, or live model.
// Supply reviewed MESSAGING_ARCHIVE/HARNESS_ARCHIVE, MANAGER_BIN, CHROMIUM and
// NODE_PATH. Run from a trusted checkout as an ordinary user. No fixture API stub.
const assert = require("node:assert/strict");
const { spawn, execFileSync } = require("node:child_process");
const { createHash, randomBytes, randomUUID } = require("node:crypto");
const { once } = require("node:events");
const { createServer } = require("node:http");
const { createInterface } = require("node:readline");
const { mkdtempSync, realpathSync, mkdirSync, writeFileSync, readFileSync, copyFileSync, existsSync, rmSync, lstatSync, renameSync } = require("node:fs");
const { basename, join, resolve } = require("node:path");
const { tmpdir, homedir } = require("node:os");
const { chromium } = require("playwright");

let stage = "preflight";
const verticalFixture = process.env.PERSONAL_VERTICAL_FIXTURE;
const composition = process.env.MANAGER_COMPOSITION_STATE;
const compositionOrigin = process.env.MANAGER_COMPOSITION_ORIGIN;
const compositionPid = process.env.MANAGER_COMPOSITION_PID;
const products = [
  { label: "Messaging", release: "v0.7.0", variable: "MESSAGING_ARCHIVE", filename: "soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz", digest: "700fc449de731091f72675c21985e68a0847ce11c74e040301b8b49a72d42275", directory: "soulsteads-agent-messaging-v0.7.0", binary: "soulsteads-messaging" },
  { label: "Harness", title: "Agent Harness", release: "v0.2.0", variable: "HARNESS_ARCHIVE", filename: "soulsteads-harness-0.2.0-linux-amd64.tar.gz", digest: "7e5fc14a871b8119b8a6269049757813a1dd38e39c17e2439dea3700b6bb7e91", directory: "soulsteads-agent-harness-v0.2.0", binary: "soulsteads-harness" },
  ...(verticalFixture ? [{ label: "Workboard", release: "v0.5.0", variable: "WORKBOARD_ARCHIVE",
    filename: "soulsteads-agent-workboard-linux-x86_64.tar.gz",
    digest: "24df7ab7f52292b6a3bcff2b7483242bde33898a4f176368b05e63d3fe688a01",
    directory: "soulsteads-agent-workboard-v0.5.0", binary: "soulsteads-workboard" }] : []),
];
const prompt = "Read notes.txt and report the project marker.";
const marker = "manager-fixture-amber-27";
const reply = "The project marker is manager-fixture-amber-27.";
const model = "manager-fixture-model";
const digest = path => createHash("sha256").update(readFileSync(path)).digest("hex");
const pause = ms => new Promise(ok => setTimeout(ok, ms));
function run(binary, args, env, cwd) {
  return execFileSync(binary, args, { env, cwd, encoding: "utf8", timeout: 15000, stdio: ["ignore", "pipe", "pipe"] }).trim();
}
async function listen(server) {
  server.listen(0, "127.0.0.1"); await once(server, "listening");
  return server.address().port;
}
async function close(server) {
  if (server.listening) await new Promise((ok, bad) => server.close(error => error ? bad(error) : ok()));
}
function start(binary, args, env, cwd, output = "pipe") {
  const child = spawn(binary, args, { env, cwd, stdio: ["ignore", output, "ignore"] });
  return child;
}
async function stop(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const done = once(child, "exit"); child.kill("SIGTERM");
  const force = setTimeout(() => child.kill("SIGKILL"), 4000);
  try { await done; } finally { clearTimeout(force); }
}
async function urlOf(child) {
  const lines = createInterface({ input: child.stdout });
  try {
    const [url] = await once(lines, "line", { signal: AbortSignal.timeout(10000) });
    assert.match(url, /^http:\/\/127\.0\.0\.1:[1-9][0-9]*$/);
    return url;
  } finally { lines.close(); }
}
async function main() {
  assert.equal(process.platform, "linux"); assert.equal(process.arch, "x64"); assert.notEqual(process.getuid(), 0);
  assert(process.env.MANAGER_BIN && process.env.CHROMIUM, "supply exact built Manager and sandbox-capable Chromium");
  const manager = realpathSync(process.env.MANAGER_BIN);
  assert.equal(Boolean(composition), Boolean(compositionOrigin));
  assert.equal(Boolean(composition), Boolean(compositionPid));
  if (composition) {
    assert.ok(verticalFixture && process.env.GITHUB_ACTIONS === "true"
      && process.env.RUNNER_ENVIRONMENT === "github-hosted");
    const selectedHome = homedir();
    assert.equal(composition, join(selectedHome, ".soulsteads/manager"));
    assert.equal(realpathSync(composition), composition);
    assert.equal(manager, join(selectedHome, ".soulsteads/bin/soulsteads-agent-manager"));
    assert.match(compositionOrigin, /^http:\/\/127\.0\.0\.1:[1-9][0-9]*$/);
    assert.match(compositionPid, /^[1-9][0-9]*$/);
    assert.equal(realpathSync(`/proc/${compositionPid}/exe`), manager);
    const privateFile = file => {
      const identity = lstatSync(file);
      assert(identity.isFile() && identity.uid === process.getuid() && (identity.mode & 0o777) === 0o600);
    };
    for (const file of ["node.toml", "fleet.toml", "key", "owner-enrollment-required"])
      privateFile(join(composition, file));
    assert(!existsSync(join(composition, "owner-account.json")) && !existsSync(join(composition, "owner-enrollment.json")));
  }
  const root = realpathSync(mkdtempSync(join(tmpdir(), "manager-first-use-")));
  const home = join(root, "home"), downloads = join(root, "downloads"), installed = join(root, "installed"),
    workspace = join(root, "workspace"), agentState = join(root, "messaging-state"), harnessState = join(root, "harness-state"), project = join(root, "project");
  let managerProcess, messagingProcess, browser, count = 0, providerError = null;
  let policyRestore;
  const managerRoot = composition || root;
  const managerEnv = composition ? { HOME: homedir(), PATH: "/usr/bin:/bin", LANG: "C.UTF-8", NO_PROXY: "127.0.0.1" } : null;
  const write = (path, contents) => writeFileSync(path, contents, { mode: 0o600 });
  const env = { HOME: home, PATH: "/usr/bin:/bin", LANG: "C.UTF-8", NO_PROXY: "127.0.0.1", TOKIO_WORKER_THREADS: "2" };
  const reserve = createServer((_req, res) => res.end());
  const provider = createServer(async (req, res) => {
    try {
      assert.equal(req.method, "POST"); assert.equal(req.url, "/v1/chat/completions"); req.setTimeout(5000, () => req.destroy());
      const chunks = []; let bytes = 0;
      for await (const chunk of req) { bytes += chunk.length; assert(bytes < 65536); chunks.push(chunk); }
      const request = JSON.parse(Buffer.concat(chunks)); assert.equal(request.model, model);
      assert(request.messages.some(message => message.role === "user" && message.content.includes(prompt)));
      count++;
      let message, finish_reason;
      if (count === 1) {
        assert.deepEqual(request.tools.map(tool => tool.function.name), ["read_file"]);
        message = { role: "assistant", tool_calls: [{ id: "read-fixture", type: "function", function: { name: "read_file", arguments: '{"path":"notes.txt"}' } }] };
        finish_reason = "tool_calls";
      } else {
        assert.equal(count, 2);
        const evidence = request.messages.filter(message => message.tool_call_id === "read-fixture");
        assert.equal(evidence.length, 1); assert(evidence[0].content.includes(marker));
        message = { role: "assistant", content: reply }; finish_reason = "stop";
      }
      res.writeHead(200, { "Content-Type": "application/json" }); res.end(JSON.stringify({ model, choices: [{ message, finish_reason }] }));
    } catch { providerError = "unexpected controlled provider request"; res.writeHead(500); res.end(); }
  });
  try {
    for (const path of [home, downloads, installed, workspace, agentState, join(agentState, "reader"), harnessState, project]) mkdirSync(path, { mode: 0o700 });
    const port = await listen(reserve); const workspaceOrigin = `http://127.0.0.1:${port}`;
    const modelPort = await listen(provider);
    const policy = composition ? [] : ["id='local'", `[[resource]]\nid='chat'\nkind='messaging'\nport=${port}`];
    for (const item of products) {
      assert(process.env[item.variable]); const source = realpathSync(process.env[item.variable]);
      assert.equal(basename(source), item.filename); assert.equal(digest(source), item.digest);
      const archive = join(downloads, item.filename); copyFileSync(source, archive); assert.equal(digest(archive), item.digest);
      const section = item.label === "Messaging" ? "messaging_install_observation" : item.label === "Harness" ? "native_install.harness" : "native_install.workboard";
      policy.push(`[${section}]\ninspect=true\ninstall=true\narchive=${JSON.stringify(archive)}\nroot=${JSON.stringify(installed)}`);
    }
    if (composition) {
      stage = "owner-reviewed installed node policy";
      const active = join(composition, "node.toml");
      const fleet = join(composition, "fleet.toml"), key = join(composition, "key");
      const original = readFileSync(active, "utf8");
      const originalIdentity = lstatSync(active);
      const servicePort = new URL(compositionOrigin).port;
      // Do not copy credentials or add any resource, CLI or service grant.
      // Only the fixture owner's three native-install observations are added.
      assert.equal(original, `id = "local"\n[[resource]]\nid = "console"\nkind = "manager"\nport = ${servicePort}\n`);
      assert.equal(readFileSync(fleet, "utf8"), `[[machine]]\nid = "local"\nlocal = "${active}"\n`);
      const fleetDigest = digest(fleet), keyDigest = digest(key);
      const proposal = original + "\n" + policy.join("\n") + "\n";
      const staged = join(composition, ".catalog-policy-preview");
      writeFileSync(staged, proposal, { mode: 0o600, flag: "wx" });
      run(manager, ["check-policy", "local", staged], managerEnv, root);
      assert.equal(readFileSync(active, "utf8"), original);
      const currentIdentity = lstatSync(active);
      assert(currentIdentity.isFile() && currentIdentity.dev === originalIdentity.dev
        && currentIdentity.ino === originalIdentity.ino && currentIdentity.uid === process.getuid()
        && (currentIdentity.mode & 0o777) === 0o600);
      assert.equal(digest(fleet), fleetDigest); assert.equal(digest(key), keyDigest);
      // The disposable host owner explicitly applies the checked node-only
      // policy. Manager rereads local node policy; fleet remains unchanged.
      renameSync(staged, active);
      const proposalIdentity = lstatSync(active);
      policyRestore = () => {
        const priorStage = stage;
        stage = "restore installed node policy";
        const current = lstatSync(active);
        assert(current.isFile() && current.dev === proposalIdentity.dev && current.ino === proposalIdentity.ino
          && current.uid === process.getuid() && (current.mode & 0o777) === 0o600);
        assert.equal(readFileSync(active, "utf8"), proposal);
        assert.equal(digest(fleet), fleetDigest); assert.equal(digest(key), keyDigest);
        const restore = join(composition, ".catalog-policy-restore");
        writeFileSync(restore, original, { mode: 0o600, flag: "wx" });
        renameSync(restore, active);
        assert.equal(readFileSync(active, "utf8"), original);
        run(manager, ["check-inventory", composition, "--port", servicePort], managerEnv, root);
        stage = priorStage;
      };
      run(manager, ["check-inventory", composition, "--port", servicePort], managerEnv, root);
    } else {
      const key = randomBytes(32).toString("hex"); write(join(root, "key"), key); write(join(root, "owner-enrollment-required"), "");
      write(join(root, "local.toml"), policy.join("\n"));
      write(join(root, "fleet.toml"), `[[machine]]\nid='local'\nlocal=${JSON.stringify(join(root, "local.toml"))}\n[[app]]\nnode='local'\nresource='chat'\nname='Fixture Workspace'\nurl='${workspaceOrigin}/'\nembed=false\n`);
    }
    stage = "owner enrollment";
    const code = run("/usr/bin/python3", [join(__dirname, "owner_enrollment_fixture.py"), manager, managerRoot], managerEnv || env, root);
    assert.match(code, /^[0-9a-f]{32}$/);
    let managerOrigin = compositionOrigin;
    if (!composition) {
      managerProcess = start(manager, ["serve", root, "--port", "0"], env, root);
      managerOrigin = await urlOf(managerProcess);
    }
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
    const unexpected = [], errors = [];
    await context.route("**/*", route => {
      const origin = new URL(route.request().url()).origin;
      if (origin === managerOrigin || origin === workspaceOrigin) return route.continue();
      unexpected.push(origin); return route.abort();
    });
    const page = await context.newPage(); page.on("pageerror", () => errors.push("Manager page error"));
    await page.goto(managerOrigin);
    await page.getByLabel("One-time enrollment code").fill(code);
    await page.getByLabel("Username", { exact: true }).fill("fixture-owner");
    const password = "disposable " + randomBytes(12).toString("hex");
    await page.getByLabel("Password", { exact: true }).fill(password);
    await page.getByRole("button", { name: "Create account", exact: true }).click();
    const signIn = page.getByRole("button", { name: "Sign in", exact: true }); await signIn.waitFor();
    await page.getByLabel("Username", { exact: true }).fill("fixture-owner");
    await page.getByLabel("Password", { exact: true }).fill(password); await pause(550); await signIn.click();
    await page.getByRole("heading", { name: "Overview", exact: true }).waitFor();
    assert.equal(existsSync(join(managerRoot, "owner-enrollment.json")), false);
    stage = "Software machine selection";
    await page.getByRole("button", { name: "Software", exact: true }).click();
    const filter = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
    if (await filter.isVisible() && await filter.getAttribute("aria-expanded") === "false") await filter.click();
    await page.locator('#machine option[value="local"]').waitFor({ state: "attached" });
    await page.getByLabel("Machine", { exact: true }).selectOption("local");
    const receiptDigests = new Map();
    for (const item of products) {
      stage = `install ${item.label} ${item.release}`;
      const folder = join(installed, item.directory); const binary = join(folder, item.binary);
      await page.getByRole("button", { name: `Check local ${item.label} install` }).click();
      await page.getByRole("button", { name: `Review ${item.label} installation` }).click();
      const confirm = page.getByRole("button", { name: `Confirm ${item.label} installation` }); await confirm.waitFor();
      assert.equal(existsSync(folder), false); await confirm.click();
      await page.getByText(`${item.label} binary and receipt verified.`, { exact: false }).waitFor({ timeout: 60000 });
      const receiptFile = join(folder, "install-receipt.json");
      const receipt = JSON.parse(readFileSync(receiptFile, "utf8"));
      receiptDigests.set(receiptFile, digest(receiptFile));
      assert.equal(receipt.install_directory, folder);
      assert.equal(receipt.release, item.release); assert.equal(receipt.archive_sha256, item.digest);
      assert.equal(receipt.binary_sha256, digest(binary)); assert.equal(receipt.service_started, false); assert.equal(receipt.installed, true);
      assert(run(binary, ["--version"], env, root).includes(item.release.slice(1)));
      await page.getByRole("button", { name: `Check local ${item.label} install` }).click();
      const card = page.locator(".software-card").filter({ has: page.getByRole("heading", { name: item.title || item.label, exact: true }) });
      await card.getByText("Installed binary matches its recorded receipt.", { exact: false }).waitFor();
      await card.getByText(item.label === "Harness" ? "Runtime: no process or service is started by this installation." : "Service and app readiness: not checked by the installer.", { exact: true }).waitFor();
      assert.equal(receipt.runtime_checked, false);
      if (item.label === "Workboard") {
        const guide = card.getByRole("link", { name: "Setup and usage for v0.5.0", exact: true });
        assert.equal(await guide.getAttribute("href"),
          "https://github.com/soulsteads/soulsteads-agent-workboard/blob/v0.5.0/docs/operations.md#quickstart-options");
      } else {
        const guide = card.getByRole("link", { name: `Set up the installed ${item.label} ${item.release}`, exact: true });
        const anchor = item.label === "Messaging" ? "use-the-installed-messaging-v070" : "use-the-installed-harness-v020";
        assert.equal(await guide.getAttribute("href"), `https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#${anchor}`);
        assert.equal(await card.getByRole("link", { name: /^Setup and usage for/ }).count(), 0);
      }
    }
    if (verticalFixture) {
      // This distinct opt-in lane consumes only exact receipt binaries. The
      // unchanged two-product first-use test remains a separate CI step.
      stage = "verify catalog reviewed-task source";
      const script = realpathSync(verticalFixture);
      const helper = join(resolve(script, ".."), "personal_vertical_browser.py");
      // Independent Git-object readback of the qualified public test-plan
      // commit 1045000750ffeab5f895fba776fcb55cc5e40689 (no dynamic branch).
      assert.equal(basename(script), "qualify_personal_vertical.py");
      assert.equal(digest(script), "6536c2cee9347b84ac035df6aa83607841a51c948b82d4ce78ecf23e59339693");
      assert.equal(digest(helper), "1209cc799b845376877df42b971f8814abe1cadf21e09e9bd1cd6cda1afbb3b4");
      const [messaging, harness, workboard] = products.map(item => realpathSync(join(installed, item.directory, item.binary)));
      stage = "owner-manual reviewed task using Manager receipt binaries";
      const results = JSON.parse(execFileSync("/usr/bin/timeout", ["--kill-after=10s", "180s",
        "/usr/bin/python3", "-B", script, "--messaging-version", "0.7.0", "--harness-version", "0.2.0",
        "--client", "http", "--messaging", messaging, "--harness", harness, "--workboard", workboard],
        { env, cwd: root, encoding: "utf8", timeout: 195000, stdio: ["ignore", "pipe", "pipe"] }));
      assert.equal(results.qualification_lane, "manager_catalog_control");
      assert.equal(results.browser_versions, null);
      assert.equal(results.workboard_state, "done");
      assert.equal(results.workboard_artifact_manifest_verified, true);
      assert.equal(results.harness_goal_verification, "verified");
      assert.deepEqual(results.provider_steps, ["write_file", "discover_board", "submit_board", "assistant_final"]);
      assert.equal(results.actual_file_writes, 1); assert.equal(results.result_count, 1);
      assert.equal(results.idle_messaging_restart_readback, true);
      // Receipt and installed executable must remain byte-identical after use.
      for (const item of products) {
        const folder = join(installed, item.directory);
        const receiptFile = join(folder, "install-receipt.json");
        assert.equal(digest(receiptFile), receiptDigests.get(receiptFile));
        const receipt = JSON.parse(readFileSync(receiptFile, "utf8"));
        assert.equal(digest(join(folder, item.binary)), receipt.binary_sha256);
      }
      assert.equal(count, 0); assert.deepEqual(unexpected, []); assert.deepEqual(errors, []);
      if (composition) {
        stage = "installed Manager service sign-out and policy restoration";
        const logout = page.waitForResponse(r => r.url() === managerOrigin + "/api/owner/logout");
        await page.getByRole("button", { name: "Sign out" }).click();
        assert.equal((await logout).status(), 204);
        const restore = policyRestore; policyRestore = null; restore();
        assert.equal(realpathSync(`/proc/${compositionPid}/exe`), manager);
        console.log("PASS: installed Manager service used throughout owner enrollment, three catalog receipts and reviewed task; node-only grants restored, no managed child service.");
      }
      console.log("PASS: Manager browser installed and verified three catalog receipts; exact receipt executables completed separately reviewed Workboard task via authenticated HTTP after connection closure; one result survived idle restart. Owner-manual foreground setup; no managed child service, no task browser-closure claim.");
      return;
    }
    stage = "receipt-specific Workspace plan availability";
    await page.getByRole("button", { name: "Check local Messaging install" }).click();
    await page.getByRole("button", { name: "Plan Workspace registration", exact: true }).waitFor();
    const policyBeforePlan = digest(join(root, "local.toml"));
    const fleetBeforePlan = digest(join(root, "fleet.toml"));
    const writes = [];
    const recordWrite = request => { if (request.method() === "POST") writes.push(new URL(request.url()).pathname); };
    page.on("request", recordWrite);
    stage = "Workspace plan navigation";
    await page.getByRole("button", { name: "Plan Workspace registration", exact: true }).click();
    await page.getByRole("heading", { name: "Setup", exact: true }).waitFor();
    const setup = page.locator("#content");
    const field = label => setup.getByRole("combobox", { name: label, exact: true }).or(
      setup.getByRole("textbox", { name: new RegExp(`^${label}(?: \\(optional\\))?$`) }),
    );
    stage = "Workspace plan prefilled machine and product";
    assert.equal(await field("Task").inputValue(), "register");
    assert.equal(await field("Machine registration").inputValue(), "existing");
    assert.equal(await field("Machine ID").inputValue(), "local");
    assert.equal(await field("Component").inputValue(), "messaging");
    assert.equal(await field("Node policy file").inputValue(), "");
    assert.equal(await field("Resource ID").inputValue(), "");
    assert.equal(await field("Native web URL").inputValue(), "");
    stage = "Workspace plan owner fields";
    await field("Resource ID").fill("planned-workspace");
    await field("Node policy file").fill(join(root, "local.toml"));
    await field("Loopback TCP port").fill(String(port));
    stage = "Workspace plan rejects legacy URL";
    await field("Native web URL").fill(workspaceOrigin + "/chat");
    await page.getByRole("button", { name: "Build instructions", exact: true }).click();
    await setup.getByText("Provide the configured Private Workspace origin (not the old /chat page or a health endpoint).", { exact: true }).waitFor();
    stage = "Workspace plan generates new-tab binding without policy mutation";
    await field("Native web URL").fill(workspaceOrigin + "/");
    await page.getByRole("button", { name: "Build instructions", exact: true }).click();
    const blocks = await setup.locator("#plan pre").allTextContents();
    assert.equal(blocks.length, 2);
    assert.match(blocks[0], /id = "planned-workspace"\nkind = "messaging"/);
    assert.doesNotMatch(blocks[0], /\b(cli|control|unit)\s*=/);
    assert.match(blocks[1], /embed = false/);
    assert.doesNotMatch(blocks[1], /\[\[machine\]\]/);
    assert.equal(digest(join(root, "local.toml")), policyBeforePlan);
    assert.equal(digest(join(root, "fleet.toml")), fleetBeforePlan);
    assert.deepEqual(writes, []);
    page.off("request", recordWrite);
    // The owner still has to configure and start the installed product manually.
    // This boundary is intentional until a reviewed managed-setup adapter exists.
    stage = "owner-manual native configuration";
    const [messaging, harness] = products.map(item => join(installed, item.directory, item.binary));
    write(join(project, "notes.txt"), marker + "\n");
    const hc = join(root, "harness.toml");
    write(hc, `[agent]\nid="reader"\ninstructions="Read only the granted fixture file."\n[provider]\nbase_url="http://127.0.0.1:${modelPort}/v1"\nmodel="${model}"\n[grants]\nworkspace=${JSON.stringify(project)}\ntools=["read_file"]\n`);
    const manifest = join(root, "gateway.json");
    write(manifest, JSON.stringify({ stateDir: agentState, agents: [{ id: "reader", config: { acp: { defaultBackend: "soulsteads", backends: { soulsteads: { command: harness, args: ["--config", hc, "--home", harnessState, "acp"], agentHome: project } } } } }], privateWorkspace: { directory: workspace, owner: "fixture", origin: workspaceOrigin, browserLogin: true, agents: ["reader"] } }));
    const accessKey = run(messaging, ["workspace", "issue-key", "--directory", workspace], env, root);
    run(messaging, ["--check-config", "--config", manifest], env, root);
    // The fixture owner explicitly stages the existing resource's native-check grant.
    // A similar resource sees the same file but has no executable grant.
    stage = "owner-reviewed native configuration check";
    const activePolicy = join(root, "local.toml");
    const stagedPolicy = join(root, "local.toml.staged");
    const originalPolicy = readFileSync(activePolicy, "utf8");
    const oldResource = `id='chat'\nkind='messaging'\nport=${port}`;
    assert(originalPolicy.includes(oldResource));
    const proposal = originalPolicy.replace(oldResource, oldResource + `\npath=${JSON.stringify(manifest)}\ncli=${JSON.stringify(messaging)}`)
      + `\n[[resource]]\nid='chat-shadow'\nkind='messaging'\npath=${JSON.stringify(manifest)}\n`;
    write(stagedPolicy, proposal);
    run(manager, ["check-policy", "local", stagedPolicy], env, root);
    assert.equal(readFileSync(activePolicy, "utf8"), originalPolicy);
    write(activePolicy, proposal); // Disposable host owner applies its reviewed policy, not the browser.
    run(manager, ["check-inventory", root, "--port", new URL(managerOrigin).port], env, root);
    await page.getByRole("button", { name: "Services", exact: true }).click();
    const inventoryReady = page.waitForResponse(response => response.url() === managerOrigin + "/api/fleet");
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    const inventory = await inventoryReady;
    assert.equal(inventory.status(), 200);
    const actualOwner = inventory.request().headers().authorization;
    const local = (await inventory.json()).find(machine => machine.id === "local");
    const shadow = local.resources.find(resource => resource.id === "chat-shadow");
    assert.deepEqual(shadow.actions, []);
    const refused = await page.request.post(managerOrigin + "/api/act", { headers: { Authorization: actualOwner, Origin: managerOrigin },
      data: { ticket: randomUUID(), node: "local", id: shadow.id, revision: shadow.revision, action: "check" } });
    assert.equal(refused.status(), 200); assert.equal((await refused.json()).outcome, "refused");
    const rowFor = id => page.locator(".inventory-row").filter({ has: page.getByRole("heading", { name: id, exact: true }) });
    await rowFor("chat-shadow").waitFor();
    assert.equal(await rowFor("chat-shadow").getByRole("button", { name: "Check", exact: true }).count(), 0);
    assert.equal(await rowFor("chat").getByRole("button", { name: /^(Start|Stop|Restart)$/ }).count(), 0);
    async function checkConfiguration(outcome) {
      await rowFor("chat").getByRole("button", { name: "Check", exact: true }).click();
      await page.getByRole("dialog", { name: "Check local / chat?" }).waitFor();
      await page.getByRole("button", { name: "Confirm check", exact: true }).click();
      await page.getByText(new RegExp(`^local / chat · check: ${outcome}\\.`)).waitFor();
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      assert.equal(count, 0); // Configuration checks do not send a task or model request.
    }
    await checkConfiguration("passed");
    const validManifest = readFileSync(manifest, "utf8");
    write(manifest, "{malformed synthetic manifest");
    await checkConfiguration("failed");
    write(manifest, validManifest);
    await checkConfiguration("passed");
    assert.equal(readFileSync(manifest, "utf8"), validManifest);
    assert.equal(await rowFor("chat").getByRole("button", { name: /^(Start|Stop|Restart)$/ }).count(), 0);
    await close(reserve); messagingProcess = start(messaging, ["--serve", "--config", manifest], env, root, "ignore");
    const deadline = Date.now() + 15000;
    for (;;) {
      assert.equal(messagingProcess.exitCode, null); assert(Date.now() < deadline, "Workspace did not become ready");
      try { if ((await fetch(workspaceOrigin + "/login", { signal: AbortSignal.timeout(1000) })).ok) break; } catch {}
      await pause(100);
    }
    stage = "registered separate Workspace tab";
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await page.getByRole("button", { name: "Applications", exact: true }).click();
    const link = page.getByRole("link", { name: /^Open Fixture Workspace/ });
    await link.waitFor(); assert.equal(await link.getAttribute("href"), workspaceOrigin + "/");
    assert.equal(await link.getAttribute("target"), "_blank");
    const opened = context.waitForEvent("page"); await link.click(); const popup = await opened;
    popup.on("pageerror", () => errors.push("Workspace page error"));
    await popup.getByLabel("Workspace access key", { exact: true }).waitFor();
    assert.equal(new URL(popup.url()).origin, workspaceOrigin);
    assert.notEqual(new URL(page.url()).origin, workspaceOrigin);
    assert.equal(count, 0); // Neither installation nor navigation starts the agent.
    assert.equal((await popup.request.get(workspaceOrigin + "/api/agents/reader/chat")).status(), 401);
    stage = "separate Workspace sign-in";
    await popup.getByLabel("Workspace access key", { exact: true }).fill(accessKey);
    await popup.getByRole("button", { name: "Sign in", exact: true }).click();
    const input = popup.getByRole("textbox", { name: "Message", exact: true }); await input.waitFor();
    stage = "controlled first reply";
    await input.fill(prompt); await popup.getByRole("button", { name: "Send message", exact: true }).click();
    await popup.getByText(reply, { exact: true }).waitFor({ timeout: 30000 });
    const chat = await popup.request.get(workspaceOrigin + "/api/agents/reader/chat"); assert.equal(chat.status(), 200);
    const row = await chat.json(); assert.equal(row.turns.length, 1); assert.equal(row.turns[0].state, "completed"); assert.equal(row.turns[0].reply, reply);
    assert.equal(count, 2); assert.equal(providerError, null); assert.equal(readFileSync(join(project, "notes.txt"), "utf8"), marker + "\n");
    stage = "independent application after Manager exit";
    await stop(managerProcess); managerProcess = null;
    const saved = await popup.request.get(workspaceOrigin + "/api/agents/reader/chat"); assert.equal(saved.status(), 200); assert.deepEqual((await saved.json()).turns, row.turns);
    assert.equal(count, 2); assert.deepEqual(unexpected, []); assert.deepEqual(errors, []);
    console.log("PASS: current-source Manager owner enrollment and Software installs; receipt-specific registration plan, explicit positive/negative configuration check, owner-manual foreground setup; separate Messaging sign-in and actual read-only Harness reply. No service enabled.");
  } finally {
    try { if (policyRestore) { const restore = policyRestore; policyRestore = null; restore(); } }
    finally {
      await browser?.close(); await stop(messagingProcess); await stop(managerProcess);
      await close(reserve); provider.closeAllConnections(); await close(provider); rmSync(root, { recursive: true, force: true });
    }
  }
}
main().catch(() => { console.error(`Manager first-use fixture failed at ${stage}; inspect scoped stage locally without printing credentials.`); process.exitCode = 1; });
