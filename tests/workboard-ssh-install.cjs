// Invoked only inside the disposable, loopback-only ssh_fleet.py fixture.
const assert = require("node:assert/strict");
const { readFileSync, readdirSync } = require("node:fs");
const { join } = require("node:path");
const { chromium } = require("playwright");

async function main() {
  const [url, root, original, replacement] = process.argv.slice(2);
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN });
  try {
    const page = await browser.newPage({ viewport: { width: 390, height: 850 } });
    page.setDefaultTimeout(6000);
    await page.goto(url + "/?view=software");
    await page.getByLabel("Access key").fill(readFileSync(join(root, "key"), "utf8"));
    await page.getByRole("button", { name: "Sign in", exact: true }).click();
    const filters = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
    await filters.waitFor();
    if (await filters.getAttribute("aria-expanded") === "false") await filters.click();
    await page.locator('#machine option[value="fixture-remote"]').waitFor({ state: "attached" });
    await page.getByLabel("Machine", { exact: true }).selectOption("fixture-remote");
    assert.equal(await page.getByRole("button", { name: "Check local Model Router install" }).isDisabled(), true);
    const inspect = page.getByRole("button", { name: "Check SSH Workboard install" });
    const review = page.getByRole("button", { name: "Review Workboard installation" });
    const confirm = page.getByRole("button", { name: "Confirm Workboard installation" });
    if (original) {
      let confirms = 0;
      let result;
      await page.route("**/api/native-install/fixture-remote/workboard/confirm", async route => {
        confirms++;
        try {
          const response = await route.fetch();
          if (response.ok()) result = await response.json();
        } finally {
          await route.abort();
        }
      });
      await inspect.click();
      await review.click();
      await confirm.waitFor();
      await page.getByText(original, { exact: true }).waitFor();
      await confirm.click();
      const recovery = page.getByText(/Installation outcome unknown\./);
      await recovery.waitFor();
      await recovery.getByText(original, { exact: true }).waitFor();
      assert.equal(await page.getByText(replacement, { exact: true }).count(), 0);
      assert.equal(await confirm.count(), 0);
      assert.equal(confirms, 1);
      assert.deepEqual(result, { outcome: "unconfirmed", install_directory: original });
      return;
    }
    await inspect.click();
    await review.click();
    await confirm.waitFor();
    await page.getByRole("button", { name: "Cancel review" }).click();
    await page.getByText("Review canceled. No install request was submitted.").waitFor();
    assert.deepEqual(readdirSync(join(root, "installed")), []);
    await inspect.click();
    await review.click();
    await confirm.waitFor();
    await page.getByText(/Install only Workboard v0\.5\.0 on .* over enrolled SSH/).waitFor();
    await page.getByText(join(root, "installed", "soulsteads-agent-workboard-v0.5.0"), { exact: true }).waitFor();
    assert.deepEqual(readdirSync(join(root, "installed")), []);
    await confirm.click();
    await page.getByText(/Workboard binary and receipt verified/).waitFor();
    await inspect.click();
    await page.getByText(/Installed binary matches its recorded receipt/).waitFor();
  } finally {
    await browser.close();
  }
}

main().catch(error => { console.error(error.message); process.exitCode = 1; });
