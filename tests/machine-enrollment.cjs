// With a built Manager and Playwright Chromium: node tests/machine-enrollment.cjs
const assert = require("node:assert/strict");
const { spawn, execFileSync } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const net = require("node:net");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

async function main() {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "manager-enroll-"));
  const bin = path.resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager");
  const key = randomBytes(32).toString("hex");
  const passphrase = "synthetic vault passphrase " + randomBytes(8).toString("hex");
  const write = (name, contents) =>
    fs.writeFileSync(path.join(root, name), contents, { mode: 0o600 });
  const config = "[[machine]]\nid = 'local'\nhostname = 'manager.example'\n"
    + "local = '" + root + "/node.toml'\n"
    + "[[machine]]\nid = 'sibling'\nhostname = '127.0.0.1'\n"
    + "local = '" + root + "/sibling.toml'\n";
  write("fleet.toml", config);
  write("node.toml", "id = 'local'\n[[resource]]\nid = 'manager'\nkind = 'manager'\n");
  write("sibling.toml", "id = 'sibling'\n[[resource]]\nid = 'manager'\nkind = 'manager'\n");
  write("key", key);
  execFileSync("ssh-keygen", ["-q", "-N", "", "-t", "ed25519", "-f", path.join(root, "host-fixture")]);
  const hostPin = fs.readFileSync(path.join(root, "host-fixture.pub"), "utf8").trim();
  let contacts = 0;
  const peer = net.createServer((socket) => { contacts++; socket.destroy(); }).listen(0, "127.0.0.1");
  await once(peer, "listening");
  let manager, browser;
  async function start() {
    manager = spawn(bin, ["serve", root, "--port", "0"], { stdio: ["ignore", "pipe", "inherit"] });
    return await new Promise((resolve, reject) => {
      manager.once("error", reject);
      manager.once("exit", (code) => reject(new Error("Manager startup failed: " + code)));
      manager.stdout.once("data", (data) => resolve(data.toString().trim()));
    });
  }
  async function stop() {
    if (manager?.exitCode === null && manager.signalCode === null) {
      const exit = once(manager, "exit");
      manager.kill();
      await exit;
    }
  }
  try {
    let origin = await start();
    browser = await chromium.launch({
      executablePath: process.env.CHROMIUM_BIN || undefined,
    });
    const page = await browser.newPage({ viewport: { width: 390, height: 850 } });
    const issues = [];
    page.on("pageerror", (e) => issues.push(e.message));
    // The debug build intentionally uses the full Vault derivation cost.
    page.setDefaultTimeout(60000);
    const button = (name, owner = page) => owner.getByRole("button", { name, exact: true });
    const dialog = page.getByRole("dialog", { name: "Add machine" });
    async function signIn() {
      await page.goto(origin + "/?view=machines");
      await page.getByLabel("Access key").fill(key);
      await button("Sign in").click();
      await button("Add machine").waitFor();
    }
    async function nav(name) {
      if (await button("Menu").isVisible()) await button("Menu").click();
      await button(name).click();
    }
    async function fill() {
      await dialog.getByLabel("Hostname or IP address").fill("127.0.0.1");
      await dialog.getByLabel("Machine ID (must match the remote helper)").fill("lab");
      await dialog.getByLabel("SSH username").fill("manager");
      await dialog.getByLabel("SSH port").fill(String(peer.address().port));
      await dialog.getByLabel("Trusted SSH host public key").fill(hostPin);
      await dialog.getByRole("checkbox").check();
    }
    await signIn();
    const unauthenticated = await fetch(origin + "/api/machine-enrollments", {
      method: "POST", headers: { Origin: origin, "Content-Type": "application/json" }, body: "{}",
    });
    assert.equal(unauthenticated.status, 401);
    await button("Add machine").click();
    assert.equal(await button("Save machine", dialog).isEnabled(), false);
    await button("Open Vault", dialog).click();
    await page.getByLabel("Vault passphrase").fill(passphrase);
    await button("Create vault").click();
    await page.getByText("Vault created and unlocked.", { exact: true }).waitFor();
    await nav("Machines");
    await button("Add machine").click();
    await fill();
    await dialog.getByLabel("Hostname or IP address").fill("https://127.0.0.1");
    await button("Save machine", dialog).click();
    await dialog.getByRole("status").filter({ hasText: "Check the hostname or IP" }).waitFor();
    assert.equal(fs.existsSync(path.join(root, "enrolled-machines.json")), false);
    await fill();
    // The Base64 is well formed, but it does not contain an SSH public key.
    await dialog.getByLabel("Trusted SSH host public key").fill("ssh-ed25519 " + "A".repeat(64));
    const rejectedHostKey = page.waitForResponse((response) =>
      response.url() === origin + "/api/machine-enrollments" && response.request().method() === "POST");
    await button("Save machine", dialog).click();
    assert.equal((await rejectedHostKey).status(), 400);
    await dialog.getByRole("status").filter({ hasText: "Check the hostname or IP" }).waitFor();
    assert.equal(fs.existsSync(path.join(root, "enrolled-machines.json")), false);
    await fill();
    const acceptedHostKey = page.waitForResponse((response) =>
      response.url() === origin + "/api/machine-enrollments" && response.request().method() === "POST");
    await button("Save machine", dialog).click();
    assert.equal((await acceptedHostKey).status(), 201);
    await dialog.getByRole("status").filter({ hasText: "Restart Agent Manager to load it" }).waitFor();
    await button("Close", dialog).click();
    await button("Add machine").click();
    await fill();
    await button("Save machine", dialog).click();
    await dialog.getByRole("status").filter({ hasText: "already registered" }).waitFor();
    await button("Close", dialog).click();
    assert.equal(contacts, 0);
    assert.equal(fs.readFileSync(path.join(root, "fleet.toml"), "utf8"), config);
    const saved = fs.readFileSync(path.join(root, "enrolled-machines.json"), "utf8");
    assert.equal(fs.statSync(path.join(root, "enrolled-machines.json")).mode & 0o777, 0o600);
    for (const forbidden of [key, passphrase, "BEGIN OPENSSH", "credential"]) {
      assert.equal(saved.includes(forbidden), false);
    }
    assert.equal(JSON.parse(saved)[0].id, "lab");
    await stop();
    origin = await start();
    await page.setViewportSize({ width: 1280, height: 900 });
    await signIn();
    await page.getByRole("heading", { name: "127.0.0.1 · lab", exact: true }).waitFor();
    const machine = page.getByLabel("Machine", { exact: true });
    assert.equal(await machine.locator("option[value=lab]").textContent(), "127.0.0.1 · lab");
    assert.equal(await machine.locator("option[value=sibling]").textContent(), "127.0.0.1 · sibling");
    await button("Inspect machine lab").click();
    await page.getByRole("heading", { name: "Machine: 127.0.0.1 · lab", exact: true }).waitFor();
    await button("Open Vault").click();
    await page.getByLabel("Vault passphrase").fill(passphrase);
    const fleetResponse = page.waitForResponse((r) => r.url() === origin + "/api/fleet" && r.request().headers()["x-manager-vault-session"]);
    await button("Unlock vault").click();
    await page.getByText("Add an SSH private key to review a binding.", { exact: true }).waitFor();
    const fleet = await fleetResponse;
    assert.equal((await fleet.json()).find((m) => m.id === "lab").vault_ssh_status, "unapproved");
    assert.equal(contacts, 0);
    assert.deepEqual(issues, []);
    console.log("Machine enrollment UI passed at mobile and desktop widths; no SSH before approval.");
  } finally {
    await browser?.close();
    await stop();
    peer.close();
    fs.rmSync(root, { recursive: true, force: true });
  }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
