// Invoked by software_vault.py with an isolated OpenSSH peer and synthetic key.
const { chromium } = require("playwright");
const { readFileSync } = require("node:fs");
const { randomUUID } = require("node:crypto");
const assert = require("node:assert/strict");

const [origin, keyFile, sshFile, mode] = process.argv.slice(2);
async function main() {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
  try {
    const page = await browser.newPage({ viewport: { width: 390, height: 850 } });
    page.setDefaultTimeout(15000);
    const errs = [];
    page.on("pageerror", (e) => errs.push(e.message));
    const button = (name, inPage = page) => inPage.getByRole("button", { name, exact: true });
    const dialog = page.getByRole("dialog");
    const vault = page.locator("#view-vault");
    const go = async (name) => {
      if (await button("Menu").isVisible()) await button("Menu").click();
      await button(name).click();
      await page.getByRole("heading", { name, exact: true }).first().waitFor();
    };
    const text = (s) => page.getByText(s, { exact: true }).first();
    const filterRemote = async () => {
      const b = page.getByRole("button", { name: /^Filters/ });
      if (await b.isVisible() && await b.getAttribute("aria-expanded") === "false") await b.click();
      await page.getByLabel("Machine", { exact: true }).selectOption("fixture-remote");
    };
    await page.goto(origin + "/?view=software");
    await page.getByLabel("Access key").fill(readFileSync(keyFile, "utf8").trim());
    await button("Sign in").click();
    if (mode !== "ordinary") {
      await text("fixture-remote · Unlock Vault").waitFor();
      await filterRemote();
      assert.equal(await button("Open managed Skillstore install").isEnabled(), false);

      await button("Open Vault").click();
      await vault.getByLabel("Vault passphrase").fill("Synthetic vault passphrase " + randomUUID());
      await button("Create vault", vault).click();
      await text("Vault created and unlocked.").waitFor();
      await go("Software");
      await text("fixture-remote · Approve this machine’s key binding in Vault").waitFor();
      assert.equal(await button("Open managed Skillstore install").isEnabled(), false);
      await button("Open Vault").click();
      await button("Add credential", vault).click();
      await dialog.getByLabel("Credential name").fill("Fixture key");
      await dialog.getByLabel("Credential type").selectOption("ssh_private_key");
      const synthetic = readFileSync(sshFile, "utf8");
      await dialog.getByLabel("SSH private key", { exact: true }).evaluate((node, key) => {
        const clipboardData = new DataTransfer();
        clipboardData.setData("text/plain", key);
        const event = new Event("paste", { bubbles: true, cancelable: true });
        Object.defineProperty(event, "clipboardData", { value: clipboardData });
        node.dispatchEvent(event);
      }, synthetic);
      await button("Save credential", dialog).click();
      await text("Credential added.").waitFor();
      await button("Review binding", vault).click();
      await dialog.getByLabel("SSH credential").selectOption({ index: 1 });
      await dialog.getByLabel("I reviewed this machine and its SSH identity.").check();
      await button("Approve SSH binding", dialog).click();
      await text("SSH binding approved.").waitFor();

      await go("Software");
      await filterRemote();
      const updated = page.waitForResponse(response => new URL(response.url()).pathname === "/api/fleet");
      await button("Refresh").click();
      const report = (await (await updated).json()).find((host) => host.id === "fixture-remote");
      if (mode === "unix-unavailable") {
        assert.equal(report?.vault_ssh_status, "unavailable");
        assert.equal(await button("Open managed Skillstore install").isEnabled(), false);
        assert.equal(await page.getByRole("button", { name: "Inspect resource fixture-remote / sample-home" }).count(), 0);
        assert.deepEqual(errs, []);
        console.log("PASS no fallback to the working ordinary SSH alias when Vault SSH cannot launch");
        return;
      }
      assert.equal(report?.vault_ssh_status, "connected", "expected the live restricted OpenSSH peer to answer");
    }
    for (const item of ["manager", "home", "messaging", "router", "gateway", "workboard", "harness", "forge", "skillstore"])
      await page.getByRole("button", { name: `Inspect resource fixture-remote / sample-${item}` }).waitFor();
    await page.getByRole("button", { name: "Inspect resource fixture-remote / sample-home" }).click();
    await button("Check").click();
    await button("Confirm check").click();
    await page.getByText(/Native command exited zero/).first().waitFor();

    await go("Software");
    await filterRemote();
    await button("Open managed Skillstore install").click();
    await button("Preview installation").click();
    await text("Ready for owner review.").waitFor();
    await button("Confirm installation").click();
    await text("Installation verified.").waitFor();
    await button("Check installation receipt").click();
    await text("Installation verified.").waitFor();
    await text("Private registry · Verified").waitFor();

    if (mode === "vault") {
      await go("Vault");
      await button("Lock vault", vault).click();
      await button("Lock vault", dialog).click();
      await go("Software");
      await text("fixture-remote · Unlock Vault").waitFor();
      assert.equal(await page.getByRole("button", { name: "Inspect resource fixture-remote / sample-home" }).count(), 0);
      assert.equal(await button("Open managed Skillstore install").isEnabled(), false);
      assert(!(await page.locator("body").innerText()).includes("BEGIN OPENSSH PRIVATE KEY"));
    }
    assert.deepEqual(errs, []);
    console.log("PASS browser: nine remote registrations, exact check, Skillstore install and receipt (" + mode + ")");
  } finally {
    await browser.close();
  }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
