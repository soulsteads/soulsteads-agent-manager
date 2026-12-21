// Real Manager browser and node helper. Neither Hermes nor any remote installer is executed.
const { chromium } = require("playwright");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, mkdirSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

async function main() {
  const root = mkdtempSync(join(tmpdir(), "manager-hermes-install-guide-"));
  const key = randomBytes(32).toString("hex");
  const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
  let manager, browser;
  try {
    write("key", key);
    mkdirSync(join(root, "hermes"), { mode: 0o700 });
    write("hermes/config.yaml", "fixture: true\n");
    write("east.toml", `id='east'
[[resource]]
id='home'
kind='hermes'
path='${join(root, "hermes")}'
[[hermes_root]]
id='approved'
path='${join(root, "hermes")}'
`);
    write("fleet.toml", `[[machine]]
id='east'
local='${join(root, "east.toml")}'
[[machine]]
id='offline'
local='${join(root, "offline.toml")}'
[[app]]
node='east'
resource='home'
name='East fixture application'
url='http://127.0.0.1:3420/chat'
`);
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
      page.on("pageerror", error => errors.push(error.message));
      page.on("request", request => {
        if (request.method() === "POST" && new URL(request.url()).pathname !== "/api/owner/legacy-login") writes.push(new URL(request.url()).pathname);
        if (new URL(request.url()).origin !== url) external.push(request.url());
      });
      await page.goto(url + "/?view=hermes");
      await page.getByLabel("Access key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      const machine = page.getByLabel("Machine", { exact: true });
      const guide = page.locator("#hermesInstall");
      const summary = guide.locator("summary");
      await summary.click();
      await guide.getByText("Select a machine first.", { exact: true }).waitFor();
      assert.equal(await guide.getByRole("link").count(), 0);

      await machine.selectOption("east");
      assert.equal(await guide.getAttribute("open"), null, "retargeting should close the guide");
      await summary.click();
      await guide.getByText("Target: east · Local. Inventory available.", { exact: true }).waitFor();
      assert.equal(await guide.getByRole("link", { name: "Official Hermes installer and docs" }).getAttribute("href"),
        "https://hermes-agent.nousresearch.com/");
      await page.getByLabel("Approved root", { exact: true }).waitFor();
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);

      await page.route("**/api/fleet", (request) => request.fulfill({ status: 503 }));
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await page.waitForFunction(() => document.getElementById("time").textContent === "Inventory unavailable");
      assert.equal(await machine.inputValue(), "east", "the existing app binding keeps the target selectable");
      const problem = await guide.locator("#hermesInstallTarget").textContent();
      assert.equal(problem, "Target: east. Inventory unavailable. Check the host before making changes.");
      assert.equal(await guide.getByRole("link").count(), 0);

      await page.unroute("**/api/fleet");
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await guide.getByText("Target: east · Local. Inventory available.", { exact: true }).waitFor();
      assert.equal(await guide.getByRole("link", { name: "Official Hermes installer and docs" }).count(), 1);

      await machine.selectOption("offline");
      await summary.click();
      await guide.getByText("Target: offline · Local. Inventory unavailable. Check the host before making changes.", { exact: true }).waitFor();
      assert.equal(await guide.getByText("Target: east", { exact: false }).count(), 0);
      await page.getByRole("button", { name: "Add profile manually" }).click();
      await page.getByRole("heading", { name: "Setup", exact: true }).waitFor();
      assert.equal(await page.getByLabel("Machine ID", { exact: true }).inputValue(), "offline");
      // GET-only helper checks are allowed; inspecting installation must not dispatch effects or load external sites.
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
