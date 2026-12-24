"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const {chromium} = require("playwright");

async function main() {
  const {origin, access, passphrase} = JSON.parse(fs.readFileSync(0, "utf8"));
  const browser = await chromium.launch({chromiumSandbox: true, executablePath: process.env.CHROMIUM_BIN});
  try {
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 850}});
      try {
        await page.goto(origin);
        await page.getByLabel("Access key").fill(access);
        await page.getByRole("button", {name: "Sign in", exact: true}).click();
        await page.getByRole("heading", {name: "Overview", exact: true}).waitFor();
        const menu = page.getByRole("button", {name: "Menu", exact: true});
        if (await menu.isVisible()) await menu.click();
        await page.getByRole("button", {name: "Vault", exact: true}).click();
        const heading = page.getByRole("heading", {name: "Dashboard sign-ins"});
        await page.getByLabel("Vault passphrase").waitFor();
        assert.equal(await heading.count(), 0, "a locked Vault must not render binding metadata");
        await page.getByLabel("Vault passphrase").fill(passphrase);
        await page.getByRole("button", {name: "Unlock vault", exact: true}).click();
        await heading.waitFor();
        const dashboards = page.locator("section.vault-group").filter({has: heading});
        await dashboards.getByRole("article").filter({hasText: "Manual dashboard"})
          .getByText("Manual sign-in.", {exact: false}).waitFor();
        await dashboards.getByRole("article").filter({hasText: "Missing dashboard key"})
          .getByText("Credential missing.", {exact: false}).waitFor();
        const linked = dashboards.getByRole("article").filter({
          has: page.getByRole("heading", {name: "workboard", exact: true}),
        });
        await linked.getByText("Credential linked.", {exact: false}).waitFor();
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), width);
        const state = await page.locator("body").innerText();
        assert(!state.includes(passphrase) && !state.includes("launch.sock"),
          "rendered dashboard metadata must omit the passphrase and socket path");
      } finally {
        await page.close();
      }
    }
  } finally {
    await browser.close();
  }
}
main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
