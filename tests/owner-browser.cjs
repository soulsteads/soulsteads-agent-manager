// Run against a locally built Manager; only two disposable loopback accounts.
const assert = require("node:assert/strict");
const { once } = require("node:events");
const { spawn, execFileSync } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");
const bin = path.resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager");
const base = fs.mkdtempSync(path.join(os.tmpdir(), "manager-owner-"));
const delay = () => new Promise(resolve => setTimeout(resolve, 550));
const nodes = [];
const rootFor = (name, key, enrollment) => {
  const root = fs.mkdtempSync(path.join(base, name + "-"));
  const write = (name, value) => fs.writeFileSync(path.join(root, name), value, { mode: 0o600 });
  write("key", key);
  write(enrollment ? "owner-enrollment-required" : "owner-setup-required", "");
  write("node.toml", "id='local'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n");
  write("fleet.toml", `[[machine]]\nid='local'\nlocal='${root}/node.toml'\n`);
  return root;
};
// Use a private synthetic PTY fixture so the actual host CLI, not a test-only
// verifier or HTTP issuance route, supplies the enrollment proof.
function issueCode(root) {
  const code = execFileSync("python3", [path.join(__dirname, "owner_enrollment_fixture.py"), bin, root], { encoding: "utf8" }).trim();
  assert.match(code, /^[0-9a-f]{32}$/);
  return code;
}
async function submitSetup(url, bearer) {
  return fetch(url + "/api/owner/setup", {
    method: "POST",
    headers: { authorization: "Bearer " + bearer, origin: url, "content-type": "application/json" },
    body: JSON.stringify({username: "not-the-owner", generate: true}),
  });
}
async function serve(root) {
  const child = spawn(bin, ["serve", root, "--port", "0"], { stdio: ["ignore", "pipe", "inherit"] });
  nodes.push(child);
  const [line] = await once(child.stdout, "data");
  return { child, url: line.toString().trim() };
}
async function stop(child) {
  if (child.exitCode === null && child.signalCode === null) {
    const exited = once(child, "exit");
    child.kill();
    await exited;
  }
}
async function go() {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
  try {
    for (const [enrollment, generate] of [[false,false],[false,true],[true,false],[true,true]]) {
      const key = randomBytes(32).toString("hex");
      const root = rootFor(generate ? "generated" : "chosen", key, enrollment);
      const oldCode = enrollment ? issueCode(root) : null;
      const proof = enrollment ? issueCode(root) : key;
      const { child, url } = await serve(root);
      if (enrollment) {
        assert.notEqual(oldCode, proof);
        assert.equal((await submitSetup(url, key)).status, 401, "API key must not enroll an owner");
        assert.equal((await submitSetup(url, oldCode)).status, 401, "Reissued code must invalidate old proof");
        assert.equal(fs.existsSync(path.join(root, "owner-account.json")), false);
      }
      const page = await browser.newPage({ viewport: generate ? {width: 390, height: 780} : {width: 1280, height: 720} });
      page.setDefaultTimeout(7000);
      const errors = [];
      page.on("pageerror", e => errors.push(e.message));
      await page.goto(url);
      const enroll = page.getByRole("button", { name: "Create account", exact: true });
      await enroll.waitFor();
      await page.getByRole("heading", { name: "Create the first owner account", exact: true }).waitFor();
      if (enrollment) {
        await page.getByText("Where to find the enrollment code", { exact: true }).click();
        await page.getByText("Run account-enrollment using the command printed by the installer", { exact: false }).waitFor();
      }
      await page.getByLabel(enrollment ? "One-time enrollment code" : "Private setup key").fill(proof);
      await page.getByLabel("Username", { exact: true }).fill("owner");
      let password = "disposable chosen " + randomBytes(8).toString("hex");
      if (generate) await page.getByLabel("Generate a password for me").check();
      else await page.getByLabel("Password", { exact: true }).fill(password);
      await enroll.click();
      if (generate) {
        const display = page.locator("#generated-password");
        await display.waitFor();
        password = await display.inputValue();
        assert.match(password, /^[0-9a-f]{32}$/);
        await page.getByRole("button", { name: "I saved it" }).click();
        assert.equal(await display.inputValue(), "");
      }
      const signIn = page.getByRole("button", { name: "Sign in", exact: true });
      await signIn.waitFor();
      await page.getByRole("heading", { name: "Sign in", exact: true }).waitFor();
      assert.equal(await page.locator("#enrollment-help").isVisible(),false);
      const file = path.join(root, "owner-account.json");
      const record = fs.readFileSync(file, "utf8");
      assert.ok(JSON.parse(record).hash.startsWith("$argon2id$"));
      assert.ok(!record.includes(password));
      assert.equal(fs.statSync(file).mode & 0o777, 0o600);
      if (enrollment) {
        assert.equal(fs.existsSync(path.join(root, "owner-enrollment.json")), false);
        assert.equal((await submitSetup(url, proof)).status, 409, "Used code must never replace an account");
        assert.equal(fs.readFileSync(file,"utf8"), record);
      }
      await delay();
      await page.getByLabel("Username", { exact: true }).fill("owner");
      await page.getByLabel("Password", { exact: true }).fill(password);
      let request = page.waitForRequest(r => r.url() === `${url}/api/fleet`);
      await signIn.click();
      await page.locator("#shell").waitFor({ state: "visible" });
      const header = (await request).headers().authorization;
      assert.ok(header.startsWith("Bearer owner."));
      if (generate) await page.getByRole("button", { name: "Menu", exact: true }).click();
      const logout = page.waitForResponse(r => r.url() === `${url}/api/owner/logout`);
      await page.getByRole("button", { name: "Sign out" }).click();
      assert.equal((await logout).status(), 204);
      assert.equal((await fetch(url + "/api/fleet", { headers: { authorization: header } })).status, 401);
      assert.equal((await fetch(url + "/api/fleet", { headers: { authorization: "Bearer " + key } })).status, 200);
      await page.getByLabel("Username", { exact: true }).fill("owner");
      await page.getByLabel("Password", { exact: true }).fill(password);
      // A fast sign-out can finish inside the 500 ms login cooldown.
      await delay();
      request = page.waitForRequest(r => r.url() === `${url}/api/fleet`);
      await signIn.click();
      await page.locator("#shell").waitFor({ state: "visible" });
      const oldSession = (await request).headers().authorization;
      assert.deepEqual(errors, []);
      await page.close();
      await stop(child);
      const restarted = await serve(root);
      const restore = await browser.newPage();
      await restore.goto(restarted.url);
      await restore.getByLabel("Username", { exact: true }).fill("owner");
      assert.equal(await restore.locator("#key-field").isVisible(), false);
      assert.equal((await fetch(restarted.url + "/api/fleet", { headers: { authorization: oldSession } })).status, 401);
      await restore.getByLabel("Password", { exact: true }).fill(password);
      await restore.getByRole("button", { name: "Sign in", exact: true }).click();
      await restore.getByRole("button", { name: "Sign out" }).waitFor();
      await restore.close();
      await stop(restarted.child);
    }
  } finally { await browser.close(); }
}
go().then(() => console.log("Owner setup passed (legacy and one-time code, chosen/generated, reissue/replay denial, relaunch, sign-out, and trusted API key)."))
  .catch(error => { console.error(error); process.exitCode = 1; })
  .finally(async () => {
    await Promise.all(nodes.map(stop));
    fs.rmSync(base, { recursive: true, force: true });
  });
