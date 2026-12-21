// Real Manager console and node helper; no install or upgrade is executed.
const { chromium } = require("playwright");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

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
  write("west.toml", `id='west'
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
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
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
      assert.equal(await cards.count(), 13);
      assert.equal(await page.getByRole("link", { name: "Latest release", exact: true }).count(), 12);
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
      if (await page.getByRole("button", { name: "Filters", exact: true }).isVisible())
        await page.getByRole("button", { name: "Filters", exact: true }).click();
      await page.getByLabel("Machine", { exact: true }).selectOption("west");
      await page.getByText("west / forge-west · Path present", { exact: true }).waitFor();
      assert.equal(await page.getByText("east / harness-local", { exact: false }).count(), 0);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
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
      assert.deepEqual(writes, []);
      assert.deepEqual(external, []);
      assert.deepEqual(errors, []);
      await page.close();
    }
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
