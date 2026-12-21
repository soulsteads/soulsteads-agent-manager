// Run with Playwright and a sandbox-capable Chromium against the installed Manager.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

const bin = path.resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager");
const root = fs.mkdtempSync(path.join(os.tmpdir(), "manager-session-"));
const key = randomBytes(32).toString("hex");
const password = "fixture passphrase " + randomBytes(12).toString("hex");
const storageKey = "manager-session";

function fixture(mode) {
  const folder = fs.mkdtempSync(path.join(root, mode + "-"));
  const write = (file, text) => fs.writeFileSync(path.join(folder, file), text, { mode: 0o600 });
  write("key", key);
  write("node.toml", "id='local'\n[[resource]]\nid='test-console'\nkind='manager'\nport=7810\n");
  write("fleet.toml", `[[machine]]\nid='local'\nlocal='${folder}/node.toml'\n`);
  return folder;
}
async function serve(folder, port = 0) {
  const child = spawn(bin, ["serve", folder, "--port", String(port)], { stdio: ["ignore", "pipe", "inherit"] });
  const [chunk] = await once(child.stdout, "data");
  return { child, url: String(chunk).trim() };
}
async function stop(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, "exit");
  child.kill();
  await exited;
}
function button(page, name) {
  return page.getByRole("button", { name, exact: true });
}
async function signIn(page, mode, credential) {
  const sign = button(page, "Sign in");
  await sign.waitFor();
  if (mode === "legacy") await page.getByLabel("Access key").fill(credential);
  else {
    await page.getByLabel("Username", { exact: true }).fill("owner");
    await page.getByLabel("Password", { exact: true }).fill(credential);
  }
  await sign.click();
}
async function inventory(page) {
  await page.locator("#shell").waitFor({ state: "visible", timeout: 3500 });
  await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
}
async function tabState(page) {
  return page.evaluate(key => ({
    token: sessionStorage.getItem(key), keys: Object.keys(sessionStorage),
    persistent: localStorage.length, cookies: document.cookie,
  }), storageKey);
}
const auth = token => ({ Authorization: "Bearer " + token });

async function exercise(browser, mode) {
  const folder = fixture(mode);
  let { child, url } = await serve(folder);
  const context = await browser.newContext();
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  page.setDefaultTimeout(6000);
  try {
    if (mode === "account") {
      const setup = await fetch(url + "/api/owner/setup", {
        method: "POST", headers: { ...auth(key), Origin: url, "Content-Type": "application/json" },
        body: JSON.stringify({ username: "owner", password }),
      });
      assert.equal(setup.status, 200);
    } else {
      const foreign = await fetch(url + "/api/owner/legacy-login", {
        method: "POST", headers: { ...auth(key), Origin: "http://127.0.0.1:1" },
      });
      assert.equal(foreign.status, 403);
    }
    await page.goto(url);
    await signIn(page, mode, "incorrect");
    await page.locator("#problem").getByText(/not accepted/).waitFor();
    assert.equal((await tabState(page)).token, null);
    if (mode === "account") await new Promise(resolve => setTimeout(resolve, 550));
    await signIn(page, mode, mode === "account" ? password : key);
    await inventory(page);
    await page.reload();
    await inventory(page); // Baseline fails here: it returns to sign-in.
    const first = await tabState(page);
    assert.match(first.token || "", /^owner\.[a-f0-9]{64}$/);
    assert.deepEqual(first.keys, [storageKey]);
    assert.equal(first.persistent, 0);
    assert.equal(first.cookies, "");
    assert(!JSON.stringify(first).includes(key) && !JSON.stringify(first).includes(password));
    assert(!page.url().includes(first.token));
    if (mode === "account") {
      const paths = "**/api/{fleet,apps,history}";
      await page.route(paths, route => route.fulfill({ status: 503 }));
      await page.reload();
      await inventory(page);
      await page.getByText("Manager unavailable. Refresh to try again.", { exact: false }).waitFor();
      assert.equal((await tabState(page)).token, first.token);
      assert.equal((await fetch(url + "/api/fleet", { headers: auth(first.token) })).status, 200);
      await page.unroute(paths);
      await button(page, "Refresh").click();
      await page.getByText("test-console", { exact: true }).first().waitFor();
      await inventory(page);
      assert.equal((await tabState(page)).token, first.token);
    }
    const newTab = await context.newPage();
    await newTab.goto(url);
    await button(newTab, "Sign in").waitFor();
    assert.equal((await tabState(newTab)).token, null);
    await newTab.close();

    if (mode === "legacy") {
      await button(page, "Vault").click();
      await page.getByRole("heading", { name: "Set up the local vault", exact: true }).waitFor();
      const vaultPassphrase = "private fixture vault " + randomBytes(12).toString("hex");
      await page.getByLabel("Vault passphrase").fill(vaultPassphrase);
      await button(page, "Create vault").click();
      await page.getByText("Vault created and unlocked.", { exact: true }).waitFor();
      const request = page.waitForRequest(item => item.url().endsWith("/api/fleet"));
      await page.reload();
      await inventory(page);
      await page.getByRole("heading", { name: "Unlock the local vault", exact: true }).waitFor();
      assert.equal((await request).headers()["x-manager-vault-session"], undefined);
      assert.equal((await tabState(page)).token, first.token);
      assert(!JSON.stringify(await tabState(page)).includes(vaultPassphrase));
      await button(page, "Overview").click();
    }

    await page.route("**/api/fleet", async route => {
      const reply = await route.fetch();
      await pending;
      await route.fulfill({ response: reply });
    });
    let release;
    const pending = new Promise(resolve => { release = resolve; });
    const fleet = page.waitForRequest(request => request.url().endsWith("/api/fleet"));
    await button(page, "Refresh").click();
    await fleet;
    const logout = page.waitForResponse(response => response.url().endsWith("/api/owner/logout"));
    await button(page, "Sign out").click();
    assert.equal((await logout).status(), 204);
    release();
    await page.unrouteAll({ behavior: "wait" });
    assert.equal((await fetch(url + "/api/fleet", { headers: auth(first.token) })).status, 401);
    assert.equal((await tabState(page)).token, null);
    await page.reload();
    await button(page, "Sign in").waitFor();

    await signIn(page, mode, mode === "account" ? password : key);
    await inventory(page);
    const next = (await tabState(page)).token;
    let trusted = key;
    assert.notEqual(next, first.token);
    if (mode === "legacy") {
      const migration = await fetch(url + "/api/owner/setup", {
        method: "POST", headers: { ...auth(key), Origin: url, "Content-Type": "application/json" },
        body: JSON.stringify({ username: "owner", password }),
      });
      assert.equal(migration.status, 200);
      assert.equal((await fetch(url + "/api/fleet", { headers: auth(next) })).status, 401);
      await page.reload();
      await page.getByLabel("Username", { exact: true }).waitFor();
      assert.equal((await tabState(page)).token, null);
    } else {
      await stop(child);
      trusted = randomBytes(32).toString("hex");
      fs.writeFileSync(path.join(folder, "key"), trusted, { mode: 0o600 });
      const restarted = await serve(folder, new URL(url).port);
      child = restarted.child;
      assert.equal(restarted.url, url);
      await page.reload();
      await button(page, "Sign in").waitFor();
      assert.equal((await tabState(page)).token, null);
      assert.equal((await fetch(url + "/api/fleet", { headers: auth(next) })).status, 401);
      assert.equal((await fetch(url + "/api/fleet", { headers: auth(key) })).status, 401);
    }
    assert.equal((await fetch(url + "/api/fleet", { headers: auth(trusted) })).status, 200);
    assert.deepEqual(errors, []);
    console.log(`PASS ${mode}: reload, isolated tab, logout during pending inventory, revocation, API key compatibility`);
  } finally { await context.close(); await stop(child); }
}

async function storageDisabled(browser) {
  const { child, url } = await serve(fixture("legacy"));
  const page = await browser.newPage();
  await page.addInitScript(() => Object.defineProperty(window, "sessionStorage", {
    get() { throw new DOMException("Fixture denies storage", "SecurityError"); },
  }));
  try {
    await page.goto(url);
    await signIn(page, "legacy", key);
    await inventory(page);
    await page.reload();
    await button(page, "Sign in").waitFor();
    console.log("PASS storage disabled: in-memory access works, reload requests sign-in");
  } finally { await page.close(); await stop(child); }
}

async function main() {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
  try {
    const selection = process.argv[2];
    if (!selection || selection === "legacy") await exercise(browser, "legacy");
    if (!selection || selection === "account") await exercise(browser, "account");
    if (!selection) await storageDisabled(browser);
  } finally { await browser.close(); }
}
main().catch(error => { console.error(error); process.exitCode = 1; })
  .finally(() => fs.rmSync(root, { recursive: true, force: true }));
