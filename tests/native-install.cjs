// Optional actual-release native adapter QA. Ordinary Linux user only.
// Supply WORKBOARD_ARCHIVE, ROUTER_ARCHIVE, HARNESS_ARCHIVE (and optionally
// GATEWAY_ARCHIVE, FORGE_ARCHIVE, COMPUTER_ARCHIVE, ACP_ARCHIVE), plus MANAGER_BIN.
// No credentials, services or runtime configuration are provisioned.
const { spawn, spawnSync } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, writeFileSync, mkdirSync, copyFileSync, rmSync, readdirSync, readFileSync, statSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve, basename } = require("node:path");
const assert = require("node:assert/strict");

const candidates = [
  ["workboard", "Workboard", "v0.5.0", "soulsteads-agent-workboard-v0.5.0", "soulsteads-workboard"],
  ["router", "Model Router", "v0.4.0", "soulsteads-model-router-v0.4.0", "soulsteads-router"],
  ["harness", "Harness", "v0.2.0", "soulsteads-agent-harness-v0.2.0", "soulsteads-harness"],
  ["gateway", "Gateway", "v0.2.0", "soulsteads-agent-gateway-v0.2.0", "soulsteads-agent-gateway"],
  ["forge", "Forge", "v0.4.0", "soulsteads-agent-forge-v0.4.0", "soulsteads-forge"],
  ["computer", "Agent Computer", "v0.2.0", "soulsteads-agent-computer-v0.2.0", "agent-computer"],
  ["acp", "ACP", "v0.2.0", "soulsteads-acp-v0.2.0", "soulsteads-acp"],
];

// Qualify the installed Workboard package separately from Manager's receipt.
// This is the released product's *local* setup contract, not managed setup or
// service activation. No systemd, external account, or real model is needed.
async function verifyWorkboardSetup(binary, fixtureRoot) {
  const home = join(fixtureRoot, "workboard-owner");
  mkdirSync(home, { mode: 0o700 });
  const database = join(home, "workboard.sqlite3");
  const env = { HOME: home, PATH: "/usr/bin:/bin" };
  const setup = () => {
    const command = spawnSync(binary, ["--db", database, "setup"], {
      env, cwd: home, encoding: "utf8", timeout: 10000,
    });
    // Avoid including stdout or stderr (the first response includes a key).
    assert.equal(command.status, 0, "released Workboard setup failed");
    try { return JSON.parse(command.stdout); }
    catch { assert.fail("released Workboard setup did not return JSON"); }
  };
  const initial = setup();
  assert.equal(initial.created, true);
  assert.equal(initial.project, "LOCAL");
  assert.ok(typeof initial.api_key === "string" && initial.api_key.length > 0, "setup returned no key");
  assert.equal(statSync(database).mode & 0o777, 0o600);
  const key = initial.api_key;

  async function withBoard(check) {
    // Port zero lets the actual process reserve a free loopback port. Only
    // send the disposable key to the address emitted by this exact process.
    const process = spawn(binary, ["--db", database, "web", "--listen", "127.0.0.1:0"], {
      env, cwd: home, stdio: ["ignore", "ignore", "pipe"],
    });
    const lines = createInterface({ input: process.stderr });
    let timer;
    const exit = once(process, "exit");
    try {
      const [line] = await Promise.race([
        once(lines, "line"),
        exit.then(() => { throw Error("released Workboard exited before reporting readiness"); }),
        new Promise((_, reject) => { timer = setTimeout(() => reject(Error("Workboard startup timed out")), 10000); }),
      ]);
      const match = /^Agent Workboard · (http:\/\/127\.0\.0\.1:[1-9][0-9]*) · API key required$/.exec(line);
      assert.ok(match, "released Workboard did not report a loopback address");
      clearTimeout(timer);
      const url = match[1];
      const send = (command, credential = key) => fetch(url + "/api/commands", {
        method: "POST", redirect: "error", signal: AbortSignal.timeout(5000),
        headers: { Authorization: "Bearer " + credential, "Content-Type": "application/json" },
        body: JSON.stringify(command),
      });
      const dashboard = await fetch(url, { redirect: "error", signal: AbortSignal.timeout(5000) });
      assert.equal(dashboard.status, 200);
      await dashboard.arrayBuffer();
      return await check(send);
    } finally {
      clearTimeout(timer);
      lines.close();
      if (process.exitCode === null && process.signalCode === null) {
        process.kill("SIGINT");
        const force = setTimeout(() => process.kill("SIGKILL"), 5000);
        try { await exit; } finally { clearTimeout(force); }
      }
    }
  }
  const title = "First issue after Manager installation";
  const issue = await withBoard(async send => {
    const rejected = await send({ op: "project_list" }, "disposable-invalid-key");
    assert.equal(rejected.status, 401);
    await rejected.arrayBuffer();
    const created = await send({ op: "issue_create", project: "LOCAL", kind: "task", title });
    assert.equal(created.status, 200);
    const result = await created.json();
    assert.equal(result.title, title);
    assert.equal(result.key, "LOCAL-1");
    return result.key;
  });
  const repeat = setup();
  assert.equal(repeat.created, false);
  assert.ok(!Object.hasOwn(repeat, "api_key"), "reopening existing board unexpectedly issued a key");
  await withBoard(async send => {
    const reply = await send({ op: "issue_get", key: issue });
    assert.equal(reply.status, 200);
    const body = await reply.json();
    assert.equal(body.issue.title, title);
    assert.equal(body.issue.key, issue);
  });
  console.log("workboard: released setup, authenticated first issue, repeated setup and restart verified on the installed binary");
}

async function main() {
  const products = candidates.filter(([kind]) => process.env[kind.toUpperCase() + "_ARCHIVE"]);
  assert(products.length >= 3 && candidates.slice(0, 3).every(product => products.includes(product)),
    "supply actual reviewed Workboard, Router and Harness release archives");
  const root = mkdtempSync(join(tmpdir(), "manager-native-install-"));
  const dest = join(root, "installed");
  const downloads = join(root, "downloads");
  const key = randomBytes(32).toString("hex");
  const write = (name, value) => writeFileSync(join(root, name), value, { mode: 0o600 });
  let manager, browser;
  try {
    mkdirSync(dest, { mode: 0o700 });
    mkdirSync(downloads, { mode: 0o700 });
    const policy = ["id='local'"];
    for (const [kind] of products) {
      const source = process.env[kind.toUpperCase() + "_ARCHIVE"];
      const archive = join(downloads, basename(source));
      copyFileSync(source, archive);
      policy.push(`[native_install.${kind}]\ninspect=true\ninstall=true\narchive='${archive}'\nroot='${dest}'`);
    }
    policy.push(`[[resource]]\nid='marker'\nkind='harness'\npath='${join(root, "marker")}'`);
    write("marker", "fixture");
    write("key", key);
    write("local.toml", policy.join("\n"));
    write("fleet.toml", `[[machine]]\nid='local'\nlocal='${join(root, "local.toml")}'`);
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"),
      ["serve", root, "--port", "0"], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    const request = (path, token, body) => fetch(url + "/api/" + path, {
      method: body === undefined ? "GET" : "POST",
      headers: { Origin: url, "Content-Type": "application/json", ...(token ? { Authorization: "Bearer " + token } : {}) },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const login = await request("owner/legacy-login", key, {});
    assert.equal(login.status, 200);
    const token = (await login.json()).session;
    const base = kind => "native-install/local/" + kind;
    const review = async kind => {
      const reply = await request(base(kind) + "/preview", token, {});
      assert.equal(reply.status, 200, kind);
      return reply.json();
    };
    const confirmation = (kind, ticket, release) =>
      request(base(kind) + "/confirm", token, { ticket, release });
    assert.equal((await request(base("workboard") + "/preview", key, {})).status, 401);
    assert.equal((await request(base("workboard") + "/preview", token, { command: "invalid" })).status, 422);
    assert.equal((await request(base("not-a-product"), token)).ok, false);
    const wrong = await review("workboard");
    // A Workboard ticket cannot confirm Router, even on the same owner/host.
    assert.equal((await confirmation("router", wrong.ticket, "v0.4.0")).status, 409);
    assert.equal((await request(base("workboard") + "/cancel", token, { ticket: wrong.ticket })).status, 200);
    assert.deepEqual(readdirSync(dest), []);

    for (const [kind, label, version, directory, binary] of products) {
      const status = await request(base(kind), token);
      assert.equal(status.status, 200);
      const observed = await status.json();
      assert.equal(observed.outcome, "archive_verified", kind);
      assert.equal(observed.install_granted, true);
      assert.equal(observed.release, version);
      assert.equal(observed.expected_asset, basename(process.env[kind.toUpperCase() + "_ARCHIVE"]));
      assert.equal(Object.hasOwn(observed, "detail"), false);
      if (["workboard", "router"].includes(kind) && process.env.NATIVE_BROWSER === "1") {
        const { chromium } = require("playwright");
        browser ||= await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined, chromiumSandbox: true });
        const page = await browser.newPage({ viewport: { width: 390, height: 850 } });
        await page.goto(url + "/?view=software");
        await page.getByLabel("Access key").fill(key);
        await page.getByRole("button", { name: "Sign in", exact: true }).click();
        const filters = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
        await filters.waitFor({ state: "visible" });
        if (await filters.getAttribute("aria-expanded") === "false") await filters.click();
        assert.equal(await filters.getAttribute("aria-expanded"), "true");
        await page.locator('#machine option[value="local"]').waitFor({ state: "attached" });
        await page.getByLabel("Machine", { exact: true }).selectOption("local");
        await page.getByRole("button", { name: `Check local ${label} install` }).click();
        await page.getByRole("button", { name: `Review ${label} installation` }).click();
        const confirm = page.getByRole("button", { name: `Confirm ${label} installation` });
        await confirm.waitFor();
        assert(!readdirSync(dest).includes(directory));
        await confirm.click();
        await page.getByText(`${label} binary and receipt verified.`, { exact: false }).waitFor({ timeout: 60000 });
        const card = page.locator(".software-card").filter({ has: page.getByRole("heading", { name: label, exact: true }) });
        const setup = card.getByRole("link", { name: kind === "router" ? "Set up the installed Model Router v0.4.0" : "Setup and usage for v0.5.0", exact: true });
        const href = kind === "router"
          ? "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#use-the-installed-model-router-v040"
          : "https://github.com/soulsteads/soulsteads-agent-workboard/blob/v0.5.0/docs/operations.md#quickstart-options";
        async function checkGuidance() {
          await setup.waitFor();
          await card.getByText(`Package: ${label} ${version}, binary and receipt checked.`).waitFor();
          await card.getByText("Service and app readiness: not checked by the installer.").waitFor();
          await card.getByText("No enrolled service reported on this machine.", { exact: false }).waitFor();
          assert.equal(await setup.getAttribute("href"), href);
          if (kind === "router") {
            await card.getByText("already running same-host OpenAI-compatible model server", { exact: false }).waitFor();
            await card.getByText("absolute path with --binary", { exact: false }).waitFor();
            assert.equal(await card.getByRole("link", { name: "Review the tagged Router setup script" }).getAttribute("href"),
              "https://github.com/soulsteads/soulsteads-model-router/blob/v0.4.0/install.sh");
            assert.equal(await card.getByRole("link", { name: /^Setup and usage/ }).count(), 0);
          }
          assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
        }
        await checkGuidance();
        await page.getByRole("button", { name: `Check local ${label} install` }).click();
        await card.getByText("Installed binary matches its recorded receipt.", { exact: false }).waitFor();
        await checkGuidance();
        await page.close();
      } else {
        const approved = await review(kind);
        assert.equal(approved.release, version);
        assert.equal(approved.archive_sha256, observed.archive_sha256);
        const reply = await confirmation(kind, approved.ticket, version);
        assert.equal(reply.status, 200, kind);
        assert.equal((await reply.json()).outcome, "installed", kind);
        assert.equal((await confirmation(kind, approved.ticket, version)).status, 409);
      }
      const installed = join(dest, directory);
      const receipt = JSON.parse(readFileSync(join(installed, "install-receipt.json"), "utf8"));
      assert.equal(receipt.release, version);
      assert.equal(receipt.archive_sha256, observed.archive_sha256);
      assert.equal(receipt.installed, true);
      assert.equal(receipt.service_started, false);
      assert.deepEqual(readdirSync(installed).sort(), ["install-receipt.json", binary].sort());
      const verify = await request(base(kind), token);
      assert.equal((await verify.json()).outcome, "receipt_matches", kind);
      assert.equal((await request(base(kind) + "/preview", token, {})).status, 409);
      // A disposable owner-run version check is separate from the installer.
      const command = spawnSync(join(installed, binary), ["--version"], { encoding: "utf8", timeout: 10000 });
      assert.equal(command.status, 0, kind + ": " + command.stderr);
      assert(command.stdout.includes(version.slice(1)), kind + ": " + command.stdout);
      if (kind === "router" && process.env.ROUTER_SETUP_SCRIPT) {
        assert.equal(receipt.install_directory, installed);
        const check = spawnSync("python3", [join(__dirname, "router-installed-setup.py"), process.env.ROUTER_SETUP_SCRIPT,
          join(receipt.install_directory, binary)], { encoding: "utf8", timeout: 180000 });
        assert.equal(check.status, 0, "Router installed-binary setup: " + check.stderr);
        assert(check.stdout.includes("PASS: installed Router v0.4.0 setup"), check.stdout);
        console.log(check.stdout.trim());
      }
      console.log(kind + ": pinned archive, owner confirmation, receipt and binary version verified");
      if (kind === "workboard") await verifyWorkboardSetup(join(installed, binary), root);
    }
  } finally {
    await browser?.close();
    if (manager?.exitCode === null && manager.pid) {
      const done = once(manager, "exit");
      manager.kill();
      await done;
    }
    rmSync(root, { recursive: true, force: true });
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
