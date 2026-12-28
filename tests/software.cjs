// Real Manager console and node helper; no install or upgrade is executed.
const { chromium } = require("playwright");
const { spawn, spawnSync } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdirSync, mkdtempSync, writeFileSync, rmSync, readdirSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

// Intercept only inventory and the SSH install API. The actual Manager serves
// the console and authenticates; no SSH connection or package install occurs.
async function workboardRefresh(browser, url, key) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 850 } });
  page.setDefaultTimeout(6000);
  const directory = "/fixture/reviewed/soulsteads-agent-workboard-v0.5.0";
  const release = "v0.5.0";
  const archive_sha256 = "a".repeat(64);
  const ticket = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";
  const confirms = [];
  let offline = false;
  let dispatch, complete;
  const started = new Promise(resolve => { dispatch = resolve; });
  const waiting = new Promise(resolve => { complete = resolve; });
  const button = name => page.getByRole("button", { name, exact: true });
  const base = url + "/api/native-install/fixture-ssh/workboard";
  try {
    await page.route(url + "/api/fleet", route => route.fulfill({ json: [{
      id: "fixture-ssh", transport: "ssh", vault_ssh: true, online: !offline,
      vault_ssh_status: offline ? "locked" : "connected", resources: [],
    }] }));
    await page.route(base, route => route.fulfill({ json: {
      outcome: "archive_verified", release, archive_sha256, install_granted: true,
    } }));
    await page.route(base + "/preview", route => route.fulfill({ json: {
      release, archive_sha256, ticket, install_directory: directory,
    } }));
    await page.route(base + "/confirm", async route => {
      confirms.push(route.request().postDataJSON());
      dispatch();
      await waiting;
      await route.fulfill({ json: { outcome: "unconfirmed" } });
    });
    await page.goto(url + "/?view=software");
    await page.getByLabel("Access key").fill(key);
    await button("Sign in").click();
    await page.locator('#machine option[value="fixture-ssh"]').waitFor({ state: "attached" });
    await page.getByLabel("Machine", { exact: true }).selectOption("fixture-ssh");
    const inspect = button("Check SSH Workboard install");
    await inspect.click();
    await button("Review Workboard installation").click();
    await page.getByText(directory, { exact: true }).waitFor();
    await button("Confirm Workboard installation").click();
    await started;
    await button("Refresh").click();
    await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    const inspectDisabledWhilePending = await inspect.isDisabled();
    offline = true;
    await button("Refresh").click();
    await page.getByText("fixture-ssh · Unlock Vault", { exact: true }).waitFor();
    complete();
    const recovery = page.getByText(/Installation outcome unknown\./);
    await recovery.getByText(directory, { exact: true }).waitFor();
    await button("Refresh").click();
    await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    await recovery.getByText(directory, { exact: true }).waitFor();
    assert.equal(inspectDisabledWhilePending, true);
    assert.deepEqual(confirms, [{ ticket, release }]);
    assert.equal(await button("Confirm Workboard installation").count(), 0);
    await button("Sign out").click();
    await page.getByLabel("Access key").fill(key);
    await button("Sign in").click();
    await button("Refresh").waitFor();
    assert.equal(await page.getByText(directory, { exact: true }).count(), 0);
    console.log("PASS: SSH Workboard recovery survives inventory refresh and clears on sign-out");
  } finally {
    complete();
    await page.close();
  }
}

async function main() {
  const root = mkdtempSync(join(tmpdir(), "manager-software-"));
  const key = randomBytes(32).toString("hex");
  const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
  write("key", key);
  write("harness.marker", "fixture\n");
  write("east.toml", `id='east'
[[resource]]
id='harness-local'
kind='harness'
path='${join(root, "harness.marker")}'
[[resource]]
id='forge-east'
kind='forge'
path='${join(root, "absent")}'
`);
  mkdirSync(join(root, "messaging-install"), { mode: 0o700 });
  write("west.toml", `id='west'
[messaging_install_observation]
inspect=true
archive='${join(root, "missing-archive.tar.gz")}'
root='${join(root, "messaging-install")}'
[[resource]]
id='forge-west'
kind='forge'
path='${join(root, "harness.marker")}'
`);
  write("fleet.toml", `[[machine]]
id='east'
group='one'
local='${join(root, "east.toml")}'
[[machine]]
id='west'
group='two'
local='${join(root, "west.toml")}'
[[machine]]
id='offline'
group='two'
local='${join(root, "offline.toml")}'
`);
  let manager, browser;
  try {
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"), [
      "serve", root, "--port", "0",
    ], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    const endpoint = url + "/api/messaging-install/west";
    assert.equal((await fetch(endpoint)).status, 401);
    assert.equal((await fetch(endpoint, { headers: { Authorization: "Bearer " + key },
      method: "POST", body: "{}", })).status, 403);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined, chromiumSandbox: true });
    for (const width of [1280, 390]) {
      const page = await browser.newPage({ viewport: { width, height: 850 } });
      page.setDefaultTimeout(6000);
      const writes = [], external = [], errors = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on("request", (request) => {
        if (request.method() === "POST" && new URL(request.url()).pathname !== "/api/owner/legacy-login") writes.push(request.url());
        if (!request.url().startsWith(url)) external.push(request.url());
      });
      await page.goto(url + "/?view=software");
      await page.getByLabel("Access key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      await page.getByText("east / harness-local · Path present", { exact: true }).waitFor();
      const cards = page.locator(".software-card");
      assert.equal(await cards.count(), 14);
      assert.equal(await page.getByRole("link", { name: "Latest release", exact: true }).count(), 13);
      const hindsight = cards.filter({ has: page.getByRole("heading", { name: "Hindsight", exact: true }) });
      assert.equal(await hindsight.getByRole("link", { name: "Latest release" }).getAttribute("href"),
        "https://github.com/hindsightai/hindsight/releases/latest");
      const beta = cards.filter({ has: page.getByRole("heading", { name: "Skillstore Rust beta", exact: true }) });
      assert.equal(await beta.getByRole("link", { name: "Preview release" }).getAttribute("href"),
        "https://github.com/soulsteads/soulsteads-agent-skillstore/releases/tag/rust-v0.2.0-beta.1");
      assert.equal(await beta.getByRole("button", { name: "Open managed Skillstore install" }).count(), 0);
      assert.equal(await page.getByRole("heading", { name: "ACP", exact: true }).count(), 1);
      assert.equal(await page.getByRole("heading", { name: "Agent Computer", exact: true }).count(), 1);
      assert.equal(await page.getByRole("heading", { name: "Chat Connector", exact: true }).count(), 1);
      const forge = cards.filter({ has: page.getByRole("heading", { name: "Agent Forge", exact: true }) });
      assert.equal(await forge.getByRole("link", { name: "Latest release" }).getAttribute("href"),
        "https://github.com/soulsteads/soulsteads-agent-forge/releases/latest");
      await page.getByText("Inventory unavailable on 1 selected machine.", { exact: false }).waitFor();
      await page.getByRole("button", { name: "Inspect resource east / harness-local" }).click();
      await page.getByRole("heading", { name: "Machine: east" }).waitFor();
      await page.getByRole("heading", { name: "harness-local", exact: true }).waitFor();
      await page.getByRole("button", { name: "Back to results" }).click();
      await page.getByRole("heading", { name: "Software", exact: true }).waitFor();
      if (width < 600) {
        const filters = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
        await filters.waitFor({ state: "visible" });
        if (await filters.getAttribute("aria-expanded") === "false") await filters.click();
      }
      await page.locator('#machine option[value="west"]').waitFor({ state: "attached" });
      await page.getByLabel("Machine", { exact: true }).selectOption("west");
      await page.getByText("west / forge-west · Path present", { exact: true }).waitFor();
      assert.equal(await page.getByText("east / harness-local", { exact: false }).count(), 0);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
      const inspectMessaging = page.getByRole("button", { name: "Check local Messaging install" });
      await inspectMessaging.click();
      const supportedPlatform = process.platform === "linux" && ["x64", "arm64"].includes(process.arch);
      const libc = supportedPlatform && spawnSync("/usr/bin/getconf", ["GNU_LIBC_VERSION"], { encoding: "utf8" });
      const version = libc && libc.status === 0 && /^glibc (\d+)\.(\d+)\s*$/.exec(libc.stdout);
      const supportedLibc = version && (Number(version[1]) > 2 || Number(version[1]) === 2 && Number(version[2]) >= 39);
      const expected = supportedPlatform && supportedLibc
        ? "The staged archive is missing, unsupported, or differs from the reviewed release."
        : "The selected host's Messaging installation status is unavailable.";
      await page.getByText(expected, { exact: false }).waitFor();
      const messaging = cards.filter({ has: page.getByRole("heading", { name: "Messaging", exact: true }) });
      if (supportedPlatform && supportedLibc) {
        await messaging.getByText("The enrolled archive path is missing.", { exact: false }).waitFor();
        const asset = process.arch === "x64" ? "x86_64" : "aarch64";
        await messaging.getByText(`soulsteads-agent-messaging-v0.7.0-linux-${asset}.tar.gz`, { exact: true }).waitFor();
        assert.equal(await messaging.getByRole("link", { name: "Stage the exact catalog release" }).getAttribute("href"),
          "https://github.com/soulsteads/soulsteads-agent-messaging/releases/tag/v0.7.0");
        assert.equal(await messaging.getByRole("link", { name: "How to enroll a staged archive" }).getAttribute("href"),
          "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#observe-the-selected-local-install-in-manager");
      } else if (supportedPlatform) {
        await messaging.getByText("Requires glibc 2.39 or newer.", { exact: false }).waitFor();
      } else {
        await messaging.getByText("This native installer supports Linux x86-64 and ARM64 only.", { exact: false }).waitFor();
      }
      assert.equal(await messaging.getByRole("link", { name: /^Setup and usage/ }).count(), 0);
      assert.deepEqual(readdirSync(join(root, "messaging-install")), []);
      await page.getByRole("button", { name: "Open managed Skillstore install" }).click();
      await page.getByRole("heading", { name: "Install Skillstore", exact: true }).waitFor();
      assert.equal(await page.getByLabel("Skillstore machine").inputValue(), "west");
      await page.goBack();
      await page.getByRole("heading", { name: "Software", exact: true }).waitFor();
      assert.equal(await page.getByLabel("Machine", { exact: true }).inputValue(), "west");
      // Model a subsequent live inventory that no longer contains the selected host.
      // A different, online machine must not silently become the installation scope.
      await page.route("**/api/fleet", async route => {
        const response = await route.fetch();
        const fleet = await response.json();
        await route.fulfill({ response, json: fleet.filter((machine) => machine.id !== "west") });
      });
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await page.getByText("Reconnect the selected machine before reviewing an install.").waitFor();
      assert.equal(await page.getByLabel("Machine", { exact: true }).inputValue(), "west");
      assert.equal(await page.getByRole("button", { name: "Open managed Skillstore install" }).isEnabled(), false);
      assert.equal(await page.getByRole("button", { name: "Check local Messaging install" }).isEnabled(), false);
      assert.deepEqual(writes, []);
      assert.deepEqual(external, []);
      assert.deepEqual(errors, []);
      await page.close();
    }
    await workboardRefresh(browser, url, key);
  } finally {
    await browser?.close();
    if (manager?.exitCode === null && manager.pid) {
      const exited = once(manager, "exit");
      manager.kill();
      await exited;
    }
    rmSync(root, { recursive: true, force: true });
  }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
