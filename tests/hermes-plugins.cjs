const assert = require("node:assert/strict");
const { existsSync, chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } = require("node:fs");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { randomBytes } = require("node:crypto");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const { chromium } = require("playwright");

(async () => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "manager-plugins-")));
  const hermes = join(root, "hermes");
  const home = join(hermes, "profiles", "example");
  const plugin = join(home, "plugins", "reporting", "plugin.yaml");
  const sibling = join(hermes, "profiles", "untouched");
  const config = "plugins:\n  enabled: [reporting]\n  disabled: []\n";
  const write = (path, value) => writeFileSync(path, value, { mode: 0o600 });
  const key = randomBytes(32).toString("hex");
  mkdirSync(join(home, "plugins", "reporting"), { recursive: true });
  mkdirSync(sibling, { recursive: true });
  chmodSync(home, 0o700);
  chmodSync(sibling, 0o700);
  write(plugin, "name: reporting\nkind: standalone\n");
  write(join(home, "config.yaml"), config);
  write(join(sibling, "config.yaml"), config);
  write(join(root, "key"), key);
  write(join(root, "hermes-fixture"), `#!/bin/sh
set -eu
if [ "$*" = 'config check' ]; then exit 0; fi
test "$HERMES_HOME" = '${home}'
test "$HERMES_SAFE_MODE" = 1
test "$*" = 'plugins disable reporting'
printf 'plugins:\\n  enabled: []\\n  disabled: [reporting]\\n' > "$HERMES_HOME/config.yaml"
`);
  chmodSync(join(root, "hermes-fixture"), 0o700);
  write(join(root, "node.toml"), `id = "studio"
[[hermes_root]]
id = "user"
path = '${hermes}'
[[resource]]
id = "example"
kind = "hermes"
path = '${home}'
cli = '${root}/hermes-fixture'
hermes_plugins = {root = "user", profile = "example", disable = true}
`);
  write(join(root, "fleet.toml"), `[[machine]]
id = "studio"
local = '${root}/node.toml'
`);
  const manager = spawn(process.env.MANAGER_BIN, ["serve", root, "--port", "0"]);
  let browser;
  try {
    const url = (await once(manager.stdout, "data"))[0].toString().trim();
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    for (const width of [390, 1280]) {
      write(join(home, "config.yaml"), config);
      const page = await browser.newPage({ viewport: { width, height: 844 } });
      page.setDefaultTimeout(10_000);
      await page.goto(url);
      await page.locator("#key").fill(key);
      await page.getByRole("button", { name: "Sign in", exact: true }).click();
      await page.locator("#shell").waitFor();
      if (await page.locator("#menu").isVisible()) await page.locator("#menu").click();
      await page.getByRole("button", { name: "Hermes", exact: true }).click();
      await page.getByRole("button", { name: "Inspect resource studio / example", exact: true }).click();
      await page.getByText("Hermes plugins", { exact: true }).click();
      await page.getByText("Enabled in config", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Disable reporting", exact: true }).click();
      await page.getByRole("button", { name: "Cancel", exact: true }).click();
      assert.equal(readFileSync(join(home, "config.yaml"), "utf8"), config);
      await page.getByRole("button", { name: "Disable reporting", exact: true }).click();
      await page.getByRole("button", { name: "Confirm disable", exact: true }).click();
      await page.getByText("Disabled in config", { exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: "Disable reporting", exact: true }).count(), 0);
      assert.equal(readFileSync(join(sibling, "config.yaml"), "utf8"), config);
      assert.ok(existsSync(plugin));
      assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth));
      await page.close();
      console.log(`Hermes plugin view, cancellation, and profile-scoped disable: passed in Chromium at ${width}px`);
    }
  } finally {
    await browser?.close();
    manager.kill();
    rmSync(root, { recursive: true, force: true });
  }
})().catch((error) => { console.error(error); process.exitCode = 1; });
