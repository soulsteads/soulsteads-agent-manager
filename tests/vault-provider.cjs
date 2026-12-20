"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const {createHash, randomUUID} = require("node:crypto");
const playwright = require("playwright");

const [origin, accessPath, fixturePath] = process.argv.slice(2);
const engine = process.env.VAULT_BROWSER || "chromium";
const output = process.env.VAULT_OUTPUT;
const viewport = {
  width: Number(process.env.VAULT_WIDTH || 320),
  height: Number(process.env.VAULT_HEIGHT || 740),
};
const disabled = process.env.VAULT_DISABLED === "1";
const noProvider = process.env.VAULT_NO_PROVIDER === "1";
const access = fs.readFileSync(accessPath, "utf8").trim();
const fixture = disabled || noProvider ? null : readFixture(fixturePath);
const localPassword = "synthetic local passphrase " + randomUUID();
const wrongSecret = "synthetic rejected secret " + randomUUID();
const confidential = [access, localPassword, wrongSecret, fixture?.client_secret, fixture?.passphrase].filter(Boolean);
let stage = "browser launch";

function readFixture(file) {
  assert.equal(fs.statSync(file).mode & 0o077, 0, "fixture permissions");
  const shape = JSON.parse(fs.readFileSync(file, "utf8"));
  for (const key of ["provider", "client_secret", "passphrase", "api_item", "ssh_item", "ssh_machine"]) {
    assert(typeof shape[key] === "string" && shape[key], "required synthetic fixture field");
  }
  return shape;
}

function gate() {
  let open;
  const wait = new Promise(resolve => { open = resolve; });
  return {wait, open};
}

async function main() {
  assert(["chromium", "firefox", "webkit"].includes(engine), "supported browser engine");
  const browser = await playwright[engine].launch(engine === "chromium"
    ? {chromiumSandbox: true, executablePath: process.env.CHROMIUM || undefined}
    : {});
  try {
    const context = await browser.newContext({viewport, colorScheme: "light", hasTouch: viewport.width <= 390});
    if (engine === "chromium") {
      const sandbox = await context.newPage();
      await sandbox.goto("chrome://sandbox");
      const status = await sandbox.locator("body").innerText();
      assert.match(status, /Seccomp-BPF sandbox\s+Yes/i, "Chromium seccomp sandbox");
      assert.match(status, /adequately sandboxed/i, "Chromium sandbox attestation");
      await sandbox.close();
    }
    for (const name of ["manager.js", "vault.js", "vault-provider.js", "vault-provider.css"]) {
      const response = await context.request.get(new URL("/" + name, origin).href);
      assert.equal(response.status(), 200, "installed Vault asset is served");
      const installed = createHash("sha256").update(await response.body()).digest("hex");
      const source = createHash("sha256").update(fs.readFileSync(path.join(__dirname, "..", "web", name))).digest("hex");
      assert.equal(installed, source, "installed Vault asset matches the assigned checkout");
    }
    const page = await context.newPage();
    page.setDefaultTimeout(12_000);
    const exceptions = [];
    const posts = [];
    let token;
    page.on("pageerror", () => exceptions.push("page exception"));
    page.on("request", request => {
      if (new URL(request.url()).pathname !== "/api/vault") return;
      token = request.headers()["x-manager-vault-session"] || token;
      if (request.method() === "POST") posts.push(request.postDataJSON().op);
    });
    const button = (name, owner = page) => owner.getByRole("button", {name, exact: true});
    const heading = (name, owner = page) => owner.getByRole("heading", {name, exact: true});
    const vault = page.locator("#view-vault");
    const providers = vault.getByRole("region", {name: "Provider connections"});
    const dialog = page.getByRole("dialog");
    const card = name => vault.getByRole("article").filter({has: heading(name)});
    const providerNotice = providers.getByRole("status");
    const vaultNotice = vault.locator(".vault-shell > .vault-notice");
    const connect = button("Review connection", providers);
    const inspect = button("Inspect item", providers);
    const client = () => dialog.getByLabel("Personal API client secret");
    const password = () => dialog.getByLabel("Vaultwarden master password");
    const item = () => dialog.getByLabel("Item UUID");
    const type = () => dialog.getByLabel("Credential type");
    const count = op => posts.filter(item => item === op).length;

    async function go(name, target = page) {
      const menu = button("Menu", target);
      if (await menu.isVisible()) await menu.press("Enter");
      await button(name, target).press("Enter");
      await heading(name, target).first().waitFor();
    }

    async function signIn(target = page) {
      await target.goto(origin);
      await target.getByLabel("Access key").fill(access);
      await button("Sign in", target).press("Enter");
      await heading("Overview", target).first().waitFor();
    }

    async function current(route = "vault", tokenOverride = token) {
      const response = await context.request.get(new URL("/api/" + route, origin).href, {
        headers: {
          Authorization: "Bearer " + access,
          ...(tokenOverride ? {"X-Manager-Vault-Session": tokenOverride} : {}),
        },
      });
      assert.equal(response.status(), 200, "independent Manager readback");
      const result = await response.json();
      const json = JSON.stringify(result);
      assert(!confidential.some(value => json.includes(value)), "secret absent from readback");
      if (fixture) {
        assert(!json.includes(fixture.api_item) && !json.includes(fixture.ssh_item),
          "full remote item IDs absent from readback");
      }
      assert(!json.includes("BEGIN OPENSSH PRIVATE KEY"), "private SSH material absent from readback");
      return result;
    }

    async function fleet(expected) {
      const data = await current("fleet");
      const scoped = data.find(machine => machine.id === fixture.ssh_machine);
      assert(scoped && scoped.online === expected, "live SSH authorization state");
    }

    function browserFleet(expected) {
      return page.waitForResponse(async response => {
        if (!response.url().endsWith("/api/fleet") || response.status() !== 200) return false;
        const rows = await response.json();
        return rows.find(machine => machine.id === fixture.ssh_machine)?.online === expected;
      });
    }

    async function clean(target = page) {
      const reflected = await target.evaluate(() => JSON.stringify([
        document.documentElement.outerHTML,
        [...document.querySelectorAll("input, textarea")].map(field => field.value),
        {...localStorage}, {...sessionStorage}, location.href, document.title,
      ]));
      const cookies = JSON.stringify(await context.cookies(origin));
      assert(!confidential.some(value => reflected.includes(value) || cookies.includes(value)),
        "no credential in rendered, hidden or persisted browser state");
      assert(!reflected.includes("BEGIN OPENSSH PRIVATE KEY"), "SSH private bytes must never enter the UI");
    }

    async function capture(name, fullPage = false) {
      await clean();
      assert(await page.evaluate(() => document.documentElement.scrollWidth === window.innerWidth), "page fits the viewport");
      if (await dialog.isVisible()) {
        assert(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth + 1),
          "review fits its dialog width");
      }
      if (output) {
        const filename = [engine, viewport.width, name].join("-") + ".png";
        if (fullPage) await page.evaluate(() => window.scrollTo(0, 0));
        await page.screenshot({path: path.join(output, filename), fullPage});
      }
    }

    async function connectWith(secret) {
      await connect.press("Enter");
      await heading("Connect to Vaultwarden", dialog).waitFor();
      await client().fill(secret);
      await password().fill(fixture.passphrase);
      await button("Connect", dialog).press("Enter");
    }

    async function connected() {
      await providers.getByText("Connected", {exact: true}).waitFor();
      await inspect.waitFor();
      await providerNotice.getByText("Vaultwarden connected for this tab.").waitFor();
    }

    async function startInspect(id, kind) {
      await inspect.press("Enter");
      await heading("Inspect an item", dialog).waitFor();
      await item().fill(id);
      await type().selectOption(kind);
    }

    async function inspectItem(id, kind) {
      await startInspect(id, kind);
      await button("Inspect item", dialog).press("Enter");
      await heading("Review credential import", dialog).waitFor();
      const review = await dialog.innerText();
      assert(review.includes(id.slice(-8)) && !review.includes(id), "review shows only the expected item UUID suffix");
      assert(!review.includes("BEGIN OPENSSH"), "review omits SSH key material");
      if (kind === "ssh_private_key") assert.match(review, /SHA256:[A-Za-z0-9+/]+/);
    }

    async function offscreenMutation() {
      const refresh = fixture.mutation === "refresh";
      const operation = refresh ? "approve_provider_refresh" : "revoke_provider_import";
      const action = refresh ? "Approve refresh" : "Revoke import";
      const label = "Fixture SSH credential";
      const sshCard = card(label);
      const binding = card(fixture.ssh_machine);
      await inspectItem(fixture.ssh_item, "ssh_private_key");
      await dialog.getByLabel("Credential name").fill(label);
      await button("Approve import", dialog).press("Enter");
      await sshCard.waitFor();
      const original = (await current()).records.find(record => record.label === label);
      await button("Review binding", binding).press("Enter");
      await dialog.getByLabel("SSH credential").selectOption(original.id);
      await dialog.getByLabel("I reviewed this machine and its SSH identity.").check();
      const bound = browserFleet(true);
      await button("Approve SSH binding", dialog).press("Enter");
      await bound;
      await go("Machines");
      const remote = page.locator(".inventory-row").filter({has: heading(fixture.ssh_machine)});
      const local = page.locator(".inventory-row").filter({has: heading("fixture-local")});
      await remote.getByText("Reporting", {exact: true}).waitFor();

      const healthy = Promise.withResolvers();
      const deliveredFleet = gate(), releaseFleet = gate();
      let held = false;
      await page.route("**/api/fleet", async route => {
        if (held) return route.fallback();
        held = true;
        const response = await route.fetch();
        healthy.resolve(response);
        await releaseFleet.wait;
        await route.fulfill({response});
        deliveredFleet.open();
      });
      const committed = Promise.withResolvers();
      const releaseReceipt = gate();
      const matched = (request, op = operation) => request.url().endsWith("/api/vault")
        && request.method() === "POST" && request.postDataJSON()?.op === op;
      await page.route("**/api/vault", async route => {
        if (!matched(route.request())) return route.fallback();
        const response = await route.fetch();
        committed.resolve(response);
        await releaseReceipt.wait;
        if (fixture.mutation_lost) await route.abort("failed");
        else await route.fulfill({response});
      });

      await button("Refresh").press("Enter");
      try {
        const before = await (await healthy.promise).json();
        assert.equal(before.find(row => row.id === fixture.ssh_machine).online, true);
        if (refresh) {
          const scratch = path.dirname(fixturePath);
          fs.writeFileSync(path.join(scratch, "replace-key-ready"), "");
          for (let tries = 0; tries < 120 && !fs.existsSync(path.join(scratch, "replace-key-applied")); tries++) {
            await page.waitForTimeout(100);
          }
          assert(fs.existsSync(path.join(scratch, "replace-key-applied")), "the provider replaced the exact key");
        }
        const enteringFleet = browserFleet(true);
        await go("Vault");
        await enteringFleet;
        if (refresh) {
          await button("Refresh from provider", sshCard).press("Enter");
          await button("Inspect latest item", dialog).press("Enter");
          await button(action, dialog).waitFor();
        } else {
          await button(action, sshCard).press("Enter");
        }

        const originalToken = token;
        await button(action, dialog).press("Enter");
        const receipt = await committed.promise;
        assert.equal(receipt.status(), 200);
        const state = await receipt.json();
        const changed = state.records.find(record => record.id === original.id);
        const target = state.targets.find(row => row.machine === fixture.ssh_machine);
        assert.notEqual(changed.revision, original.revision);
        assert.equal(changed.source.state, refresh ? "active" : "revoked");
        assert.equal(target.credential_id || null, refresh ? original.id : null);
        if (refresh) assert.notEqual(changed.fingerprint, original.fingerprint);
        else assert(!changed.fingerprint);
        await fleet(false);

        await button("Close", dialog).press("Enter");
        await go("Machines");
        await remote.getByText("Reporting", {exact: true}).waitFor();
        assert.equal(await dialog.isVisible(), false);
        const reads = [];
        page.on("request", request => {
          const endpoint = new URL(request.url()).pathname;
          if (request.method() === "GET" && ["/api/vault", "/api/fleet"].includes(endpoint)) {
            reads.push({endpoint, originalScope: request.headers().authorization === "Bearer " + access
              && request.headers()["x-manager-vault-session"] === originalToken});
          }
        });
        const delivered = fixture.mutation_lost
          ? page.waitForEvent("requestfailed", {predicate: request => matched(request)})
          : page.waitForResponse(response => matched(response.request()));
        if (fixture.mutation_signed_out) {
          const locked = page.waitForResponse(response => matched(response.request(), "lock"));
          const menu = button("Menu");
          if (await menu.isVisible()) await menu.press("Enter");
          await button("Sign out").press("Enter");
          await page.getByLabel("Access key").waitFor();
          assert.equal((await locked).status(), 200);
          assert.equal((await current("vault", originalToken)).status, "locked");
          releaseReceipt.open();
          await delivered;
          releaseFleet.open();
          await deliveredFleet.wait;
          await clean();
          assert.deepEqual(reads, []);
        } else {
          const updated = browserFleet(false);
          void updated.catch(() => {});
          releaseReceipt.open();
          await delivered;
          await remote.getByText("Unavailable", {exact: true}).waitFor();
          await local.getByText("Reporting", {exact: true}).waitFor();
          await updated;
          releaseFleet.open();
          await deliveredFleet.wait;
          await page.locator("#refresh:enabled").waitFor();
          await remote.getByText("Unavailable", {exact: true}).waitFor();
          await capture(`offscreen-${fixture.mutation}`, true);
          assert.deepEqual(reads, [{endpoint: "/api/fleet", originalScope: true}]);
          await go("Vault");
          await sshCard.waitFor();
          assert.equal(await dialog.isVisible(), false);
          if (refresh) await sshCard.getByText(changed.fingerprint, {exact: true}).waitFor();
          else await sshCard.getByText("Provider import revoked.", {exact: true}).waitFor();
        }
        assert.equal(count(operation), 1, "the original mutation was never repeated");
        assert.deepEqual(exceptions, []);
        const result = fixture.mutation_lost ? "lost" : "delivered";
        const owner = fixture.mutation_signed_out ? " after sign-out" : " in the original owner session";
        console.log(`PASS offscreen ${fixture.mutation} with ${result} response${owner} (${engine} ${browser.version()})`);
      } finally {
        releaseReceipt.open();
        releaseFleet.open();
      }
    }

    stage = "locked and disabled states";
    await signIn();
    await go("Vault");
    if (disabled) {
      await heading("Vault unavailable", vault).waitFor();
      assert.equal(await providers.count(), 0);
      assert.equal(await vault.locator("input").count(), 0);
      await capture("lean-disabled");
      assert.equal(posts.length, 0);
      process.stdout.write("PASS lean Vault " + engine + " " + browser.version() + "\n");
      return;
    }

    await heading("Set up the local vault", vault).waitFor();
    assert.equal(await providers.count(), 0);
    await vault.getByLabel("Vault passphrase").fill(localPassword);
    await button("Create vault", vault).press("Enter");
    await vaultNotice.getByText("Vault created and unlocked.").waitFor();
    if (noProvider) {
      await providers.getByText("No Vaultwarden server configured").waitFor();
      assert.equal(await connect.count(), 0);
      assert.equal(await vault.locator('input[type="password"]').count(), 0);
      await capture("no-provider", true);
      process.stdout.write("PASS unconfigured Vault " + engine + " " + browser.version() + "\n");
      return;
    }

    stage = "unavailable provider cannot accept credentials";
    await page.route("**/api/vault", async route => {
      const response = await route.fetch();
      const result = await response.json();
      result.providers = result.providers.map(provider => ({...provider, state: "unavailable"}));
      await route.fulfill({response, json: result});
    }, {times: 1});
    await button("Recheck status", vault).press("Enter");
    await providers.getByText("Unavailable", {exact: true}).waitFor();
    assert.equal(await connect.count(), 0);
    assert.equal(await vault.locator('input[type="password"]').count(), 0);
    await button("Recheck connection", providers).press("Enter");
    await providers.getByText("Disconnected", {exact: true}).waitFor();

    stage = "masked connection, cancellation and history";
    await connect.press("Enter");
    await heading("Connect to Vaultwarden", dialog).waitFor();
    assert.match(await dialog.getByText("Server", {exact: true}).locator("..").innerText(), /https:\/\//);
    assert.equal(await client().getAttribute("type"), "password");
    assert.equal(await password().getAttribute("type"), "password");
    await capture("review-connection");
    await page.keyboard.press("Tab");
    assert(await client().evaluate(element => document.activeElement === element), "provider review precedes the first secret field");
    await client().fill(fixture.client_secret);
    await password().fill(fixture.passphrase);
    await page.keyboard.press("Escape");
    assert.equal(await dialog.count(), 0);
    assert(await connect.evaluate(element => document.activeElement === element), "Escape restores the keyboard opener");
    await connect.press("Enter");
    assert.equal(await client().inputValue(), "");
    assert.equal(await password().inputValue(), "");
    await client().fill(fixture.client_secret);
    await password().fill(fixture.passphrase);
    await page.goBack();
    await heading("Overview").first().waitFor();
    assert.equal(await vault.locator('input[type="password"]').count(), 0);
    await page.goForward();
    await providers.getByText("Disconnected", {exact: true}).waitFor();
    await clean();

    stage = "authentication rejection and genuine connection";
    const refusal = page.waitForResponse(response => {
      const request = response.request();
      return new URL(request.url()).pathname === "/api/vault" && request.method() === "POST"
        && request.postDataJSON().op === "connect_provider";
    });
    const releaseAuth = gate();
    await page.route("**/api/vault", async route => {
      await releaseAuth.wait;
      await route.continue();
    }, {times: 1});
    try {
      await connectWith(wrongSecret);
      assert.equal(await client().inputValue(), "");
      assert.equal(await password().inputValue(), "");
      assert(await client().evaluate(field => field.readOnly), "pending authentication blocks a new client secret draft");
      assert(await password().evaluate(field => field.readOnly), "pending authentication blocks a new password draft");
      await button("Close", dialog).waitFor();
    } finally {
      releaseAuth.open();
    }
    const refusalStatus = (await refusal).status();
    assert([422, 503].includes(refusalStatus), "wrong provider credentials fail closed");
    const refusalMessage = refusalStatus === 422
      ? "Vaultwarden rejected the credentials." : "The provider could not complete the request.";
    await dialog.getByText(refusalMessage, {exact: false}).waitFor();
    await button("Connect", dialog).and(dialog.locator('button:not([aria-disabled="true"])')).waitFor();
    assert.equal(await client().inputValue(), "");
    assert.equal(await password().inputValue(), "");
    await clean();
    const rejected = await current();
    const rejectedProvider = rejected.providers.find(provider => provider.id === fixture.provider);
    assert.equal(rejectedProvider.state, "disconnected");
    assert.equal(rejectedProvider.expires_in_seconds, null);
    assert.equal(rejected.records.length, 0);
    assert(!rejected.review && !rejected.targets.some(target => target.credential_id),
      "rejected provider authentication creates no review, credential or SSH approval");
    await client().fill(fixture.client_secret);
    await password().fill(fixture.passphrase);
    await button("Connect", dialog).press("Enter");
    await connected();
    const connectedProvider = (await current()).providers.find(provider => provider.id === fixture.provider);
    assert.equal(connectedProvider.state, "connected");
    assert(await inspect.evaluate(element => document.activeElement === element), "connection directs focus to inspection");
    if (fixture.mutation) {
      stage = `offscreen provider ${fixture.mutation} with a committed receipt`;
      await offscreenMutation();
      return;
    }

    stage = "a separate browser tab stays locked";
    const separate = await context.newPage();
    try {
      await signIn(separate);
      await go("Vault", separate);
      await heading("Unlock the local vault", separate).waitFor();
      assert.equal(await heading("Provider connections", separate).count(), 0);
      const locked = await current("vault", "");
      assert.equal(locked.status, "locked");
      assert(!locked.providers?.length && !locked.records?.length);
      await clean(separate);
    } finally {
      await separate.close();
    }

    stage = "exact enrollment, cancellation and unchanged local records";
    if (viewport.width <= 390) {
      assert((await inspect.boundingBox()).height >= 44, "inspect has a phone-size touch target");
      await inspect.tap();
      await heading("Inspect an item", dialog).waitFor();
      await button("Cancel", dialog).tap();
      assert.equal(await dialog.count(), 0);
    }
    await startInspect("wrong item UUID", "api_secret");
    await button("Inspect item", dialog).press("Enter");
    await dialog.getByText("Enter the full item UUID as shown in Vaultwarden.").waitFor();
    assert.equal(count("inspect_provider_item"), 0);
    await item().fill(fixture.api_item);
    await type().selectOption("ssh_private_key");
    await button("Inspect item", dialog).press("Enter");
    await dialog.getByText("Owner policy did not allow the requested item or action.", {exact: false}).waitFor();
    assert.equal(await item().inputValue() === fixture.api_item, true, "safe item draft remains after denial");
    assert.equal((await current()).records.length, 0);
    await page.keyboard.press("Escape");

    const delayed = gate();
    const release = gate();
    await page.route("**/api/vault", async route => {
      const response = await route.fetch();
      delayed.open();
      await release.wait;
      await route.fulfill({response});
    }, {times: 1});
    await startInspect(fixture.api_item, "api_secret");
    const inspectedBefore = count("inspect_provider_item");
    await button("Inspect item", dialog).press("Enter");
    try {
      await delayed.wait;
      const pendingButton = button("Inspect item", dialog);
      assert.equal(await pendingButton.getAttribute("aria-disabled"), "true");
      await pendingButton.focus();
      await page.keyboard.press("Enter");
      assert.equal(count("inspect_provider_item"), inspectedBefore + 1);
      await page.keyboard.press("Escape");
      assert.equal(await dialog.count(), 0);
    } finally {
      release.open();
    }
    await vault.locator('.vault-content[aria-busy="false"]').waitFor();
    await button("Recheck status", vault).press("Enter");
    await vaultNotice.getByText("Vault status updated.").waitFor();
    assert.equal(await dialog.count(), 0);
    assert.equal((await current()).records.length, 0);

    stage = "expired item review and dropped approval response";
    await page.route("**/api/vault", async route => {
      const response = await route.fetch();
      const result = await response.json();
      result.review.expires_in_seconds = 3;
      await route.fulfill({response, json: result});
    }, {times: 1});
    await inspectItem(fixture.api_item, "api_secret");
    await dialog.getByLabel("Credential name").fill("Fixture API credential");
    await dialog.getByText("This review ended.", {exact: false}).waitFor();
    assert.equal(await button("Approve import", dialog).count(), 0);
    assert.equal(count("approve_provider_import"), 0);
    await button("Inspect item", dialog).press("Enter");
    await heading("Review credential import", dialog).waitFor();
    assert.equal(await dialog.getByLabel("Credential name").inputValue(), "Fixture API credential");
    await capture("api-import-light");
    await page.route("**/api/vault", async route => {
      const response = await route.fetch();
      assert.equal(response.status(), 200, "actual approval succeeds before the response is lost");
      await route.abort("failed");
    }, {times: 1});
    await button("Approve import", dialog).press("Enter");
    await button("Check local vault", dialog).waitFor();
    await heading("Check import outcome", dialog).waitFor();
    assert.match(await dialog.innerText(), /Fixture API credential/);
    assert.equal(await dialog.locator("input").count(), 0);
    await button("Check local vault", dialog).press("Enter");
    const apiCard = card("Fixture API credential");
    await apiCard.waitFor();
    assert.equal(count("approve_provider_import"), 1);
    assert.equal(await button("Rotate", apiCard).count(), 0);
    const apiRecord = (await current()).records.find(row => row.label === "Fixture API credential");
    assert.equal(apiRecord.source.state, "active");
    assert.equal(apiRecord.source.item_suffix, fixture.api_item.slice(-8));

    stage = "real SSH import and independent scoped authorization";
    await inspectItem(fixture.ssh_item, "ssh_private_key");
    await dialog.getByLabel("Credential name").fill("Fixture SSH credential");
    await page.emulateMedia({colorScheme: "dark"});
    await capture("ssh-import-dark");
    await button("Approve import", dialog).press("Enter");
    await providerNotice.getByText("Credential imported into the local vault.").waitFor();
    const sshCard = card("Fixture SSH credential");
    await sshCard.getByText("Last refreshed", {exact: true}).waitFor();
    const original = (await current()).records.find(row => row.label === "Fixture SSH credential");
    assert.equal(original.source.item_suffix, fixture.ssh_item.slice(-8));
    assert.equal(await button("Rotate", sshCard).count(), 0);
    await fleet(false);
    const machine = card(fixture.ssh_machine);
    await button("Review binding", machine).press("Enter");
    await dialog.getByLabel("SSH credential").selectOption(original.id);
    await dialog.getByLabel("I reviewed this machine and its SSH identity.").check();
    const approvedFleet = fixture.trash_browser ? browserFleet(true) : null;
    await button("Approve SSH binding", dialog).press("Enter");
    await vaultNotice.getByText("SSH binding approved.").waitFor();
    await fleet(true);

    if (fixture.trash_browser) {
      stage = "provider Trash invalidates an older healthy Fleet in-flight response";
      await approvedFleet;
      await go("Machines");
      const remoteRow = page.locator(".inventory-row").filter({has: heading(fixture.ssh_machine)});
      const localRow = page.locator(".inventory-row").filter({has: heading("fixture-local")});
      await remoteRow.getByText("Reporting", {exact: true}).waitFor();
      const captured = Promise.withResolvers();
      const release = gate();
      const receipt = Promise.withResolvers();
      const settled = Promise.withResolvers();
      const releaseReceipt = gate();
      const inspection = request => request.url().endsWith("/api/vault") && request.method() === "POST"
        && request.postDataJSON()?.op === "inspect_provider_refresh";
      async function revokedVault() {
        await sshCard.getByText("Provider import revoked.", {exact: true}).waitFor();
        assert.equal(await sshCard.getByText("Key fingerprint", {exact: true}).count(), 0);
        await machine.getByText("Unbound", {exact: true}).waitFor();
        assert.equal(await dialog.isVisible(), false);
        await capture("trash-revoked-vault", true);
      }
      await page.route("**/api/vault", async route => {
        if (!inspection(route.request())) {
          await route.fallback();
          return;
        }
        try {
          const response = await route.fetch();
          receipt.resolve(response);
          await releaseReceipt.wait;
          if (fixture.trash_lost_response) await route.abort("failed");
          else await route.fulfill({response});
          settled.resolve(null);
        } catch (error) {
          receipt.reject(error);
          settled.resolve(error);
        }
      });
      let held = false;
      await page.route("**/api/fleet", async route => {
        if (held) {
          await route.fallback();
          return;
        }
        held = true;
        const originalFleet = await route.fetch();
        const originalRows = await originalFleet.json();
        const delivered = Promise.withResolvers();
        captured.resolve({originalRows, delivered: delivered.promise});
        await release.wait;
        try {
          await route.fulfill({response: originalFleet});
          delivered.resolve(null);
        } catch (error) {
          delivered.resolve(error);
        }
      });
      await button("Refresh").press("Enter");
      const {originalRows, delivered} = await captured.promise;
      try {
        assert.equal(originalRows.find(machine => machine.id === fixture.ssh_machine).online, true);
        const scratch = path.dirname(fixturePath);
        fs.writeFileSync(path.join(scratch, "trash-ready"), "");
        for (let tries = 0; tries < 120 && !fs.existsSync(path.join(scratch, "trash-applied")); tries++) {
          await page.waitForTimeout(100);
        }
        assert(fs.existsSync(path.join(scratch, "trash-applied")), "provider writer completed ordinary Trash");
        await go("Vault");
        await button("Refresh from provider", sshCard).press("Enter");
        const originalToken = token;
        const inspections = count("inspect_provider_refresh");
        await button("Inspect latest item", dialog).press("Enter");
        const result = await receipt.promise;
        assert.equal(result.status(), 404, "authoritative Trash inspection is refused");
        assert.equal((await result.body()).length, 0, "authoritative refusal has no response body");
        assert.equal(result.headers()["x-manager-vault-revoked-import"], original.id);
        assert.equal(result.headers()["x-manager-vault-affected-machines"], fixture.ssh_machine);
        assert.equal(await button("Approve refresh", dialog).count(), 0);
        if (fixture.trash_offscreen) {
          await button("Close", dialog).press("Enter");
          await go("Machines");
          await remoteRow.getByText("Reporting", {exact: true}).waitFor();
          assert.equal(await dialog.isVisible(), false);
          assert.equal(await vault.locator('input[type="password"]').count(), 0);
          await clean();
        }
        const observedReads = [];
        page.on("request", request => {
          const endpoint = new URL(request.url()).pathname;
          if (request.method() === "GET" && ["/api/vault", "/api/fleet"].includes(endpoint)) {
            observedReads.push({endpoint, originalScope: request.headers().authorization === "Bearer " + access
              && request.headers()["x-manager-vault-session"] === originalToken});
          }
        });
        const delivery = fixture.trash_lost_response
          ? page.waitForEvent("requestfailed", {predicate: request => inspection(request)})
          : page.waitForResponse(response => inspection(response.request()));
        if (fixture.trash_signed_out) {
          const locked = page.waitForResponse(response => response.url().endsWith("/api/vault")
            && response.request().postDataJSON()?.op === "lock");
          const menu = button("Menu");
          if (await menu.isVisible()) await menu.press("Enter");
          await button("Sign out").press("Enter");
          await page.getByLabel("Access key").waitFor();
          assert.equal((await locked).status(), 200);
          assert.equal((await current("vault", originalToken)).status, "locked");
          releaseReceipt.open();
          await delivery;
          assert.equal(await settled.promise, null);
          release.open();
          assert.equal(await delivered, null);
          await clean();
          assert.equal(await dialog.isVisible(), false);
          assert.deepEqual(observedReads, [], "the expired owner view issued no recovery read");
          assert.equal(count("inspect_provider_refresh"), inspections + 1, "provider inspection was never repeated");
          assert.deepEqual(exceptions, []);
          console.log(`PASS signed-out owner abandons offscreen Trash recovery without another read or mutation (${engine} ${browser.version()})`);
          return;
        }
        const updatedFleet = browserFleet(false);
        void updatedFleet.catch(() => {});
        releaseReceipt.open();
        const observed = await delivery;
        assert.equal(await settled.promise, null);
        if (!fixture.trash_lost_response) assert.equal(observed.status(), 404);
        if (!fixture.trash_offscreen) {
          if (fixture.trash_lost_response) {
            await heading("Check refresh outcome", dialog).waitFor();
            await sshCard.getByText("Provider import revoked.", {exact: true}).waitFor();
            await button("Check local vault", dialog).press("Enter");
          } else {
            await dialog.getByText("Its local copy and any SSH bindings were revoked.", {exact: false}).waitFor();
            await button("Close", dialog).press("Enter");
            assert(await heading("Fixture SSH credential", sshCard).evaluate(node => node === document.activeElement));
          }
          await revokedVault();
          await go("Machines");
        }
        await remoteRow.getByText("Unavailable", {exact: true}).waitFor();
        await localRow.getByText("Reporting", {exact: true}).waitFor();
        await updatedFleet;
        await fleet(false);
        if (fixture.trash_offscreen) {
          assert.deepEqual(observedReads, [{endpoint: "/api/fleet", originalScope: true}],
            "offscreen recovery reads Fleet once, with the original authorization and Vault session");
          assert.equal(await dialog.isVisible(), false);
        }
        assert.equal(count("inspect_provider_refresh"), inspections + 1, "provider inspection was never repeated");
      } finally {
        releaseReceipt.open();
        release.open();
        await delivered;
      }
      const deliveryError = await delivered;
      if (deliveryError) throw deliveryError;
      await page.locator("#refresh").evaluate(button => new Promise(resolve => {
        const waitForRefresh = () => button.disabled ? setTimeout(waitForRefresh, 50) : resolve();
        waitForRefresh();
      }));
      assert.equal(await remoteRow.getByText("Reporting", {exact: true}).count(), 0,
        "late healthy result cannot restore revoked machine visibility");
      await remoteRow.getByText("Unavailable", {exact: true}).waitFor();
      await capture("trash-updated-machines", true);
      if (fixture.trash_offscreen) {
        await go("Vault");
        await revokedVault();
      }
      assert.deepEqual(exceptions, []);
      const outcome = fixture.trash_lost_response ? "lost refusal with authoritative readback" : "authoritative refusal";
      const navigation = fixture.trash_offscreen ? " after leaving the pending Vault flow" : "";
      console.log(`PASS installed provider Trash updates Vault and Fleet after ${outcome}${navigation} and ignores a late healthy response (${engine} ${browser.version()})`);
      return;
    }

    stage = "disconnect, reviewed refresh and revocation";
    await button("Disconnect", providers).press("Enter");
    await providerNotice.getByText("Provider disconnected.", {exact: false}).waitFor();
    await fleet(true);
    await button("Refresh from provider", sshCard).press("Enter");
    await heading("Refresh from provider", dialog).waitFor();
    assert.match(await dialog.innerText(), /Fixture SSH credential/);
    await button("Go to connection", dialog).press("Enter");
    assert(await connect.evaluate(element => document.activeElement === element));
    await connectWith(fixture.client_secret);
    await connected();
    await button("Refresh from provider", sshCard).press("Enter");
    await button("Inspect latest item", dialog).press("Enter");
    await button("Approve refresh", dialog).waitFor();
    const review = await dialog.innerText();
    assert(review.includes("Fixture SSH credential") && review.includes(fixture.ssh_item.slice(-8))
      && review.includes("Authorize the new public key"), "refresh review names exact credential, action and effect");
    await capture("ssh-refresh-dark");
    await button("Approve refresh", dialog).press("Enter");
    await providerNotice.getByText("Local copy refreshed.").waitFor();
    const refreshed = (await current()).records.find(row => row.id === original.id);
    assert(refreshed.revision !== original.revision && refreshed.source.refreshed_ms >= original.source.refreshed_ms);
    await fleet(true);
    await button("Revoke import", sshCard).press("Enter");
    await heading("Revoke local import", dialog).waitFor();
    assert.match(await dialog.innerText(), /Fixture SSH credential/);
    await page.keyboard.press("Escape");
    await fleet(true);
    await button("Revoke import", sshCard).press("Enter");
    await button("Revoke import", dialog).press("Enter");
    await providerNotice.getByText("Local import revoked.").waitFor();
    assert.equal((await current()).records.find(row => row.id === original.id).source.state, "revoked");
    await machine.getByText("Unbound", {exact: true}).waitFor();
    await fleet(false);
    assert.equal(await vaultNotice.innerText(), "", "provider revoke clears older local approval notices");
    assert(await heading("Fixture SSH credential", sshCard).evaluate(element => document.activeElement === element),
      "focus remains on the explicitly revoked credential");
    const apiRefresh = button("Refresh from provider", apiCard);
    await apiRefresh.scrollIntoViewIfNeeded();
    assert(await page.locator("#skip").evaluate(element => element.getBoundingClientRect().bottom <= 0),
      "unfocused skip link must stay offscreen while viewing provider actions");
    await capture("vault-inventory-dark", true);
    await page.emulateMedia({colorScheme: "light"});
    await capture("vault-inventory-light", true);
    if (viewport.width >= 1440) {
      await page.evaluate(() => { document.documentElement.style.fontSize = "30px"; });
      await capture("vault-inventory-double-text-size", true);
      await page.evaluate(() => { document.documentElement.style.fontSize = ""; });
    }

    stage = "expired provider connection cannot inspect an item";
    await page.route("**/api/vault", async route => {
      const response = await route.fetch();
      const result = await response.json();
      result.providers = result.providers.map(provider => ({...provider, expires_in_seconds: 1}));
      await route.fulfill({response, json: result});
    }, {times: 1});
    await button("Recheck status", vault).press("Enter");
    await providers.getByText("Connection expired", {exact: true}).waitFor();
    assert.equal(await inspect.count(), 0);
    await connect.waitFor();

    stage = "sign-out teardown and expired session rejection";
    const signOut = page.waitForResponse(response => {
      const request = response.request();
      return new URL(request.url()).pathname === "/api/vault" && request.method() === "POST"
        && request.postDataJSON().op === "lock";
    });
    const menu = button("Menu");
    if (await menu.isVisible()) await menu.press("Enter");
    const previousToken = token;
    await button("Sign out").press("Enter");
    await page.getByLabel("Access key").waitFor();
    assert.equal((await signOut).status(), 200);
    assert.equal((await current("vault", previousToken)).status, "locked");
    assert.equal(await providers.count(), 0);
    assert.equal(await vault.locator("input").count(), 0);
    await clean();
    assert.deepEqual(exceptions, []);
    const details = [engine, browser.version(), viewport.width + "×" + viewport.height].join(" ");
    process.stdout.write("PASS installed Vaultwarden journey " + details +
      ", masked entry, tab isolation, exact review, lost response, API/SSH import, live SSH, refresh and revoke\n");
  } finally {
    await browser.close();
  }
}

main().catch(error => {
  let message = String(error.stack || error);
  for (const value of [...confidential, fixture?.api_item, fixture?.ssh_item].filter(Boolean)) {
    message = message.replaceAll(value, "[private fixture value]");
  }
  console.error("Vault provider browser case failed during " + stage + "\n" + message);
  process.exitCode = 1;
});
