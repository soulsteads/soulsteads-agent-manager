"use strict";

// Opt-in real local Manager + Chromium test. SKILLSTORE_PLUGIN_FIXTURE points
// to the two official v0.3.0 files, which are copied but never executed.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { chromium } = require("playwright");
const { createInterface } = require("node:readline");
const { once } = require("node:events");

async function main() {
  const fixture = process.env.SKILLSTORE_PLUGIN_FIXTURE;
  const bin = process.env.MANAGER_BIN;
  assert(fixture && bin && process.env.CHROMIUM, "set fixture, Manager binary and Chromium paths");
  const lab = fs.mkdtempSync(path.join(fs.realpathSync(os.tmpdir()), "manager-plugin-"));
  const hermes = path.join(lab, "hermes");
  const profile = path.join(hermes, "profiles", "research");
  const other = path.join(hermes, "profiles", "writing");
  const artifact = path.join(lab, "staged");
  const policy = path.join(lab, "node.toml");
  const key = randomBytes(32).toString("hex");
  const config = "plugins:\n  disabled: [skillstore]\n  enabled: [existing]\n";
  const plugin = path.join(profile, "plugins", "skillstore");
  const quoted = JSON.stringify;
  const files = ["plugin.yaml", "__init__.py"];
  let child;
  let browser;
  try {
    for (const p of [hermes, profile, other]) {
      fs.mkdirSync(path.join(p, "plugins"), { recursive: true, mode: 0o700 });
      fs.writeFileSync(path.join(p, "config.yaml"), config, { mode: 0o600 });
      fs.writeFileSync(path.join(p, ".env"), "TEST_PRIVATE_MARKER=never_return_this\n", { mode: 0o600 });
    }
    fs.mkdirSync(artifact, { mode: 0o700 });
    for (const f of files) fs.copyFileSync(path.join(fixture, f), path.join(artifact, f));
    fs.writeFileSync(path.join(lab, "key"), key, { mode: 0o600 });
    fs.writeFileSync(path.join(lab, "fleet.toml"), `[[machine]]\nid="lab"\nlocal=${quoted(policy)}\n`, { mode: 0o600 });
    fs.writeFileSync(policy, `id="lab"
[[hermes_root]]
id="primary"
path=${quoted(hermes)}
[[resource]]
id="research"
kind="hermes"
path=${quoted(profile)}
hermes_plugins={root="primary",profile="research"}
[[resource]]
id="writing"
kind="hermes"
path=${quoted(other)}
[[hermes_skillstore_plugin]]
root="primary"
profile="research"
artifact=${quoted(artifact)}
`, { mode: 0o600 });
    child = spawn(bin, ["serve", lab, "--port", "0"], { stdio: ["ignore", "pipe", "inherit"] });
    const lines = createInterface({ input: child.stdout });
    const [origin] = await once(lines, "line");
    assert.match(origin, /^http:\/\/127\.0\.0\.1:/);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    const unrelated = path.join(profile, "plugins", "reporting");
    fs.mkdirSync(unrelated, { mode: 0o700 });
    fs.writeFileSync(path.join(unrelated, "plugin.yaml"), "name: reporting\nkind: standalone\n", { mode: 0o600 });
    const page = await browser.newPage({ viewport: { width: 390, height: 840 } });
    await page.goto(origin);
    await page.getByLabel("Access key").fill(key);
    const button = (name) => page.getByRole("button", { name, exact: true });
    await button("Sign in").click();
    await page.locator("#shell").waitFor({ state: "visible" });
    const menu = button("Menu");
    if (await menu.isVisible() && (await menu.getAttribute("aria-expanded")) === "false") await menu.click();
    await button("Hermes").click();
    await page.getByRole("combobox", { name: "Machine", exact: true }).selectOption("lab");
    const select = page.getByRole("combobox", { name: "Discovered profile", exact: true });
    await select.selectOption("research");
    const review = button("Review Skillstore plugin install");
    const install = button("Install disabled plugin");
    await review.click();
    await install.waitFor();
    assert.equal(fs.existsSync(plugin), false);
    await button("Cancel plugin install").click();
    assert.equal(fs.existsSync(plugin), false);
    await review.click();
    await install.waitFor();
    const updatedConfig = config + "# Owner updated unrelated settings\n";
    fs.writeFileSync(path.join(profile, "config.yaml"), updatedConfig);
    await install.click();
    await page.getByText("The profile or approval changed.", { exact: false }).waitFor();
    assert.equal(fs.existsSync(plugin), false);
    await review.click();
    await install.click();
    await page.getByText("was installed and is disabled", { exact: false }).waitFor();
    assert.equal(fs.readFileSync(path.join(profile, "config.yaml"), "utf8"), updatedConfig);
    assert.equal(fs.existsSync(path.join(other, "plugins", "skillstore")), false);
    assert.equal(fs.existsSync(path.join(profile, "skills")), false);
    assert.equal((await page.locator("body").innerText()).includes("never_return_this"), false);
    for (const f of files) {
      assert.deepEqual(fs.readFileSync(path.join(plugin, f)), fs.readFileSync(path.join(artifact, f)));
    }
    await review.click();
    await page.getByText("already present and disabled", { exact: false }).waitFor();
    const inventory = await page.evaluate(async (token) => {
      const response = await fetch("/api/hermes-plugins/lab/research", {
        headers: { Authorization: `Bearer ${token}` },
      });
      if (!response.ok) throw new Error(`Unexpected inventory response ${response.status}`);
      return response.json();
    }, key);
    assert.equal(inventory.outcome, "listed");
    assert.deepEqual(inventory.plugins, [
      { id: "reporting", status: "not_enabled", can_disable: false },
      { id: "skillstore", status: "unsupported", can_disable: false },
    ]);
    await select.selectOption("writing");
    await review.click();
    await page.getByText("could not be verified", { exact: false }).waitFor();
    assert.equal(await install.count(), 0);
    console.log("Hermes Skillstore plugin review, cancel, stale confirmation, install and profile isolation passed.");
  } finally {
    await browser?.close();
    if (child && child.exitCode === null) {
      child.kill();
      await once(child, "exit");
    }
    fs.rmSync(lab, { recursive: true, force: true });
  }
}

main().catch((error) => { console.error(error); process.exitCode = 1; });
