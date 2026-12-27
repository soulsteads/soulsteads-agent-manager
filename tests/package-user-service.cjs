// Only the fresh Manager unit already installed by the checked hosted fixture.
const assert = require("node:assert/strict");
const {execFileSync} = require("node:child_process");
const {randomBytes} = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const {chromium} = require("playwright");

const [bin, root, url] = process.argv.slice(2);
let stage = "browser launch";
async function go() {
  assert.match(url, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
  const browser = await chromium.launch({executablePath: process.env.CHROMIUM, chromiumSandbox: true});
  try {
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.route("**/*", route => new URL(route.request().url()).origin === url
      ? route.continue() : route.abort());
    stage = "issue synthetic owner code";
    const code = execFileSync("python3", [path.join(__dirname, "owner_enrollment_fixture.py"), bin, root],
      {encoding: "utf8"}).trim();
    assert.ok(/^[0-9a-f]{32}$/.test(code));
    const password = "disposable owner " + randomBytes(16).toString("hex");
    stage = "enroll owner";
    await page.goto(url);
    await page.getByLabel("One-time enrollment code").fill(code);
    await page.getByLabel("Username", {exact:true}).fill("owner");
    await page.getByLabel("Password", {exact:true}).fill(password);
    await page.getByRole("button", {name:"Create account", exact:true}).click();
    await page.getByRole("heading", {name:"Sign in", exact:true}).waitFor();
    const record = fs.readFileSync(path.join(root, "owner-account.json"));
    assert.ok(JSON.parse(record).hash.startsWith("$argon2id$"));
    assert.ok(!record.includes(password));
    assert.ok(!fs.existsSync(path.join(root, "owner-enrollment.json")));
    async function signIn() {
      await page.getByLabel("Username", {exact:true}).fill("owner");
      await page.getByLabel("Password", {exact:true}).fill(password);
      const pending = page.waitForRequest(r => r.url() === url + "/api/fleet");
      await page.getByRole("button", {name:"Sign in",exact:true}).click();
      await page.getByRole("button", {name:"Sign out"}).waitFor();
      const header = (await pending).headers().authorization;
      assert.ok(header.startsWith("Bearer owner."));
      return header;
    }
    stage = "sign in";
    const header = await signIn();
    stage = "restart only fixture service";
    // Python preflight and copied binary/fragment checks have already passed.
    execFileSync("/usr/bin/systemctl", ["--user","restart","soulsteads-agent-manager.service"],
      {timeout:15000, stdio:"pipe"});
    stage = "wait for readiness after restart";
    let ready = false;
    for (let i = 0; i < 30 && !ready; i++) {
      try { ready = (await fetch(url + "/api/fleet", {signal: AbortSignal.timeout(1000)})).status === 401; }
      catch {}
      if (!ready) await new Promise(resolve => setTimeout(resolve, 500));
    }
    assert.ok(ready);
    stage = "verify old session revoked and owner preserved";
    assert.equal((await fetch(url + "/api/fleet", {headers:{authorization:header}})).status,401);
    assert.ok(fs.readFileSync(path.join(root,"owner-account.json")).equals(record));
    await page.reload();
    await page.getByRole("heading", {name:"Sign in", exact:true}).waitFor();
    const newHeader = await signIn();
    stage = "sign out";
    const logout = page.waitForResponse(r => r.url() === url + "/api/owner/logout");
    await page.getByRole("button", {name:"Sign out"}).click();
    assert.equal((await logout).status(),204);
    assert.equal((await fetch(url + "/api/fleet",{headers:{authorization:newHeader}})).status,401);
    console.log("PASS: real installed service owner enrollment, sign-in, restart persistence and logout");
  } finally { await browser.close(); }
}
go().catch(() => {console.error("FAIL: packaged browser stage: " + stage);process.exitCode=1;});
