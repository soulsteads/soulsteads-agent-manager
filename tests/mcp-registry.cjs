// MANAGER_BIN defaults to the local debug build. This fixture never speaks MCP.
const { chromium } = require("playwright");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createServer } = require("node:net");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

async function main() {
  const root = mkdtempSync(join(tmpdir(), "manager-mcp-registry-"));
  const key = randomBytes(32).toString("hex");
  let bytes = 0;
  const server = createServer((socket) => {
    socket.on("data", (data) => { bytes += data.length; });
  });
  let manager, browser;
  try {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
    write("key", key);
    write("east.toml", `id='east'
[[resource]]
id='search'
kind='mcp'
mcp_transport='streamable-http'
port=${server.address().port}
agents=['atlas']
`);
    write("west.toml", `id='west'
[[resource]]
id='search'
kind='mcp'
mcp_transport='stdio'
agents=['beacon']
`);
    write("fleet.toml", `[[machine]]
id='east'
group='studio'
local='${join(root, "east.toml")}'
[[machine]]
id='west'
group='field'
local='${join(root, "west.toml")}'
[[machine]]
id='away'
local='${join(root, "missing.toml")}'
`);
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"), [
      "serve", root, "--port", "0",
    ], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_BIN || undefined,
      args: process.env.CHROMIUM_FIXTURE_NO_SANDBOX === "1" ? ["--no-sandbox"] : [],
    });
    for (const width of [1280, 390, 320]) {
      const page = await browser.newPage({ viewport: { width, height: 800 } });
      page.setDefaultTimeout(8000);
      await page.goto(url);
      await page.getByLabel("Access key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      await page.locator("#shell").waitFor();
      const menu = page.getByRole("button", { name: "Menu", exact: true });
      const go = async (name) => {
        if (await menu.isVisible()) await menu.click();
        await page.getByRole("button", { name, exact: true }).click();
      };
      const filters = page.getByRole("button", { name: /^Filters/ });
      if (await filters.isVisible()) await filters.click();
      const product = page.locator("#product");
      assert.equal(await product.locator('option[value="mcp"]').count(), 1);
      await product.selectOption("mcp");
      await go("Software");
      assert.equal(await product.locator('option[value="mcp"]').count(), 0);
      assert.equal(await product.inputValue(), "");
      assert.equal(new URL(page.url()).searchParams.has("product"), false);
      await page.locator(".software-card").first().waitFor();
      await page.goBack();
      assert.equal(await product.inputValue(), "mcp");
      await page.goForward();
      assert.equal(await product.inputValue(), "");
      await go("MCP Registry");
      assert.equal(new URL(page.url()).searchParams.get("view"), "mcp-registry");
      const results = page.locator("#content");
      const http = results.locator(".inventory-row").filter({ hasText: "Streamable HTTP" });
      const stdio = results.locator(".inventory-row").filter({ hasText: "Configured only" });
      await http.getByText("TCP open", { exact: true }).waitFor();
      await stdio.getByText("Agents: beacon", { exact: true }).waitFor();
      await results.getByText("MCP inventory unknown for this machine", { exact: true }).waitFor();
      assert.equal(await results.getByRole("heading", { name: "search", exact: true }).count(), 2);
      assert.equal(await results.getByRole("button", { name: /^(Start|Restart|Stop|Check)$/ }).count(), 0);
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
      if (await filters.isVisible()) await filters.click();
      await page.locator("#machine").selectOption("west");
      assert.equal(await http.count(), 0);
      await stdio.getByText("Agents: beacon", { exact: true }).waitFor();
      await page.locator("#machine").selectOption("");
      const query = page.getByRole("searchbox", { name: "Search inventory" });
      await query.fill("atlas");
      await http.getByText("Agents: atlas", { exact: true }).waitFor();
      assert.equal(await stdio.count(), 0);
      await query.fill("");
      if (width === 320) {
        await new Promise((done, reject) => server.close((err) => err ? reject(err) : done()));
        await page.getByRole("button", { name: "Refresh", exact: true }).click();
        await http.getByText("TCP unavailable", { exact: true }).waitFor();
        await stdio.getByText("Configured only", { exact: true }).waitFor();
      }
      await page.goto(new URL("/?view=software&product=mcp", url).href);
      await page.locator(".software-card").first().waitFor();
      assert.equal(await product.inputValue(), "");
      assert.equal(new URL(page.url()).searchParams.has("product"), false);
      await page.close();
    }
    assert.equal(bytes, 0, "inventory must not send MCP messages or credentials");
  } finally {
    await browser?.close();
    if (manager?.exitCode === null && manager.pid) {
      const exited = once(manager, "exit");
      manager.kill();
      await exited;
    }
    if (server.listening) server.close();
    rmSync(root, { recursive: true, force: true });
  }
}

main().catch((error) => { console.error(error); process.exitCode = 1; });
