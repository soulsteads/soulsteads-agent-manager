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
  const root = mkdtempSync(join(tmpdir(), "manager-messaging-health-"));
  const key = randomBytes(32).toString("hex");
  let healthy = false;
  const server = createServer((req, res) => {
    if (req.method !== "GET" || req.url !== "/health") {
      res.writeHead(404).end();
      return;
    }
    res.writeHead(200, { "Content-Type": healthy ? "application/json" : "text/html" });
    res.end(healthy ? '{"status":"ok","connector":"web","clients":0}' : "<p>Starting</p>");
  });
  let manager, browser;
  try {
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
    write("key", key);
    write("node.toml", `id='lab'
[[resource]]
id='chat'
kind='messaging'
port=${server.address().port}
messaging_web_health=true
`);
    write("fleet.toml", `[[machine]]\nid='lab'\nlocal='${join(root, "node.toml")}'\n`);
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"), [
      "serve", root, "--port", "0",
    ], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
    for (const width of [1280, 390]) {
      healthy = false;
      const page = await browser.newPage({ viewport: { width, height: 800 } });
      await page.goto(url);
      await page.getByLabel("Access key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      await page.getByText("TCP open", { exact: true }).first().waitFor();
      await page.getByText("Messaging web not responding", { exact: true }).first().waitFor();
      await page.getByRole("button", { name: "Messaging web findings · 1" }).click();
      healthy = true;
      await page.getByRole("button", { name: "Refresh", exact: true }).click();
      await page.getByText("No matching findings.", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Messaging web findings · 0" }).click();
      await page.getByText("Messaging web responding", { exact: true }).first().waitFor();
      assert.equal(await page.getByText("Messaging web not responding", { exact: true }).count(), 0);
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
