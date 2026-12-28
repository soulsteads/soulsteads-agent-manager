// Run with MANAGER_BIN pointing to the built Manager. Uses a disposable native /health response fixture.
const { chromium } = require("playwright");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createServer } = require("node:http");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

async function main() {
  const root = mkdtempSync(join(tmpdir(), "manager-hindsight-health-"));
  const key = randomBytes(32).toString("hex");
  let healthy = false;
  const server = createServer((req, res) => {
    if (req.method === "GET" && req.url === "/dashboard") {
      res.writeHead(200, { "Content-Type": "text/html" }).end("<h1>Hindsight fixture dashboard</h1>");
      return;
    }
    if (req.method !== "GET" || req.url !== "/health") {
      res.writeHead(404).end();
      return;
    }
    res.writeHead(healthy ? 200 : 503, { "Content-Type": "application/json" });
    res.end(healthy ? '{"status":"healthy","database":"connected"}' : '{"status":"unhealthy","database":"disconnected"}');
  });
  let manager, browser;
  try {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
    write("key", key);
    write("node.toml", `id='lab'
[[resource]]
id='memory'
kind='hindsight'
port=${server.address().port}
hindsight_health=true
[[resource]]
id='unchecked-memory'
kind='hindsight'
port=${server.address().port}
`);
    write("fleet.toml", `[[machine]]
id='lab'
local='${join(root, "node.toml")}'
[[app]]
node='lab'
resource='memory'
name='Hindsight dashboard'
url='http://127.0.0.1:${server.address().port}/dashboard'
`);
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"), [
      "serve", root, "--port", "0",
    ], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined,
      args: process.env.CHROMIUM_FIXTURE_NO_SANDBOX === "1" ? ["--no-sandbox"] : [] });
    for (const width of [1280, 390, 320]) {
      healthy = false;
      const page = await browser.newPage({ viewport: { width, height: 800 } });
      await page.goto(url);
      await page.getByLabel("Access key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      await page.getByText("TCP open", { exact: true }).first().waitFor();
      await page.getByText("Hindsight readiness not verified", { exact: true }).first().waitFor();
      const query = page.getByRole("searchbox", { name: "Search inventory" });
      await query.fill("unchecked-memory");
      await page.getByText("unchecked-memory", { exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: /^Hindsight readiness findings/ }).count(), 0);
      await query.fill("");
      const failed = page.getByRole("button", { name: "Hindsight readiness findings · 1" });
      if (width <= 390) assert((await failed.boundingBox()).height >= 44);
      await failed.click();
      await query.fill("unchecked-memory");
      await page.getByText("No matching findings.", { exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: /^Hindsight readiness findings/ }).count(), 0);
      await page.getByRole("button", { name: "Clear filters", exact: true }).click();
      assert.equal(await query.inputValue(), "");
      await failed.click();
      healthy = true;
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await page.getByText("No matching findings.", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Hindsight readiness findings · 0" }).click();
      await page.getByText("Hindsight database ready", { exact: true }).first().waitFor();
      assert.equal(await page.getByText("Hindsight readiness not verified", { exact: true }).count(), 0);
      const menu = page.getByRole("button", { name: "Menu", exact: true });
      if (await menu.isVisible()) await menu.click();
      await page.getByRole("button", { name: "Applications", exact: true }).click();
      const link = page.getByRole("link", { name: /Open.*Hindsight dashboard/i });
      const [opened] = await Promise.all([page.context().waitForEvent("page"), link.click()]);
      await opened.getByRole("heading", { name: "Hindsight fixture dashboard" }).waitFor();
      await opened.close();
      if (await menu.isVisible()) await menu.click();
      await page.getByRole("button", { name: "Software", exact: true }).click();
      const hindsight = page.locator(".software-card").filter({ has: page.getByRole("heading", { name: "Hindsight", exact: true }) });
      await hindsight.getByText(/lab \/ memory/).first().waitFor({ timeout: 3500 });
      const writes = [];
      page.on("request", request => {
        if (request.url().startsWith(url + "/api/") && request.method() !== "GET") writes.push(request.url());
      });
      await hindsight.getByRole("button", { name: "Set up Hindsight", exact: true }).click({ timeout: 3500 });
      const plan = page.locator("#plan");
      await plan.getByRole("heading", { name: "Preview and confirm on the host", exact: true }).waitFor();
      assert.match(await plan.innerText(), /soulsteads-agent-manager hindsight install/);
      assert.match(await plan.innerText(), /Nothing is installed by this page/);
      assert.match(await plan.innerText(), /soulsteads-agent-manager hindsight status/);
      assert.equal(await page.getByRole("button", { name: "Build instructions", exact: true }).isVisible(), false);
      assert.deepEqual(writes, []);
      await page.close();
    }
  } finally {
    await browser?.close();
    if (manager?.exitCode === null && manager.pid) {
      const exited = once(manager, "exit");
      manager.kill();
      await exited;
    }
    server.close();
    rmSync(root, { recursive: true, force: true });
  }
}

main().catch((error) => { console.error(error); process.exitCode = 1; });
