"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const {once} = require("node:events");
const {test} = require("node:test");
const {chromium} = require("playwright");

const {origin, access, passphrase, apps} = JSON.parse(fs.readFileSync(0, "utf8"));
const handshake = "X-Skillstore-Launch";
const landing = "Synthetic companion landing";

async function check(browser, {product = "skillstore", width = 1280, version, expose, outcome}) {
  const {port, ticket, resource} = apps[product];
  const destination = `http://127.0.0.1:${port}`;
  const issuance = `/api/app-login/fixture/${resource}`;
  const redeems = [];
  const landings = [];
  const entered = Promise.withResolvers();
  const release = Promise.withResolvers();
  let issued = 0;
  const peer = http.createServer(async (request, response) => {
    if (request.method === "POST" && request.url === "/login/manager/redeem") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const valid = body === new URLSearchParams({ticket}).toString()
        && request.headers.origin === origin && !request.headers.referer
        && !request.headers.authorization && !request.headers["x-manager-vault-session"]
        && request.headers["content-type"] === "application/x-www-form-urlencoded;charset=UTF-8";
      redeems.push(valid);
      entered.resolve();
      if (outcome === "stale") await release.promise;
      response.writeHead(valid ? 204 : 400, {
        "Access-Control-Allow-Origin": origin,
        "Access-Control-Allow-Credentials": "true",
        ...(version && {[handshake]: version}),
        ...(expose && {"Access-Control-Expose-Headers": handshake}),
      }).end();
    } else if (request.method === "GET" && request.url !== "/favicon.ico") {
      landings.push(request.url === "/" && !request.headers.referer);
      response.writeHead(200, {"Content-Type": "text/html"}).end(`<h1>${landing}</h1>`);
    } else {
      response.writeHead(404).end();
    }
  }).listen(port, "127.0.0.1");
  await once(peer, "listening");
  const context = await browser.newContext({viewport: {width, height: 850}});
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(12_000);
    page.on("request", request => {
      if (request.url() === origin + issuance && request.method() === "POST") issued++;
    });
    if (outcome === "malformed") {
      await page.route(origin + issuance, async route => {
        const response = await route.fetch();
        assert.equal(response.status(), 200);
        await route.fulfill({response, json: {ticket: ticket + "\n"}});
      });
    }
    const button = name => page.getByRole("button", {name, exact: true});
    async function go(name) {
      if (!await button(name).isVisible() && await button("Menu").isVisible())
        await button("Menu").click();
      await button(name).click();
    }
    async function unlock() {
      await page.getByLabel("Vault passphrase").fill(passphrase);
      await button("Unlock vault").click();
      await page.getByText("Vault unlocked.", {exact: true}).waitFor();
    }

    await page.goto(origin);
    await page.getByLabel("Access key").fill(access);
    await button("Sign in").click();
    await page.getByRole("heading", {name: "Overview", exact: true}).waitFor();
    await go("Vault");
    await unlock();
    await go("Applications");
    const launch = page.getByRole("link", {name: `Open ${product} ↗`, exact: true});
    const launchNode = await launch.elementHandle();
    assert.equal(await launch.getAttribute("href"), destination + "/", "manual entry remains a plain link");
    await launch.click();

    if (outcome === "fragment" || outcome === "plain") {
      await page.getByRole("heading", {name: landing, exact: true}).waitFor();
      const fragment = outcome === "fragment" ? `#manager-launch=${ticket}` : "";
      assert(await page.evaluate(({destination, fragment}) => location.origin === destination
        && location.pathname === "/" && !location.search && location.hash === fragment,
      {destination, fragment}), "landing must carry only the expected fragment");
      assert.deepEqual(landings, [true], "landing request must not carry the ticket or referrer");
    } else if (outcome === "stale") {
      await Promise.race([entered.promise, new Promise((_, reject) => {
        const timeout = setTimeout(() => reject(new Error("redemption never started")), 12_000);
        entered.promise.then(() => clearTimeout(timeout));
      })]);
      await go("Vault");
      await button("Lock vault").click();
      await page.getByRole("dialog").getByRole("button", {name: "Lock vault", exact: true}).click();
      await page.getByText("Vault locked. Vault-backed SSH access ended.", {exact: true}).waitFor();
      await unlock();
      release.resolve();
      await page.waitForFunction(link => !link.hasAttribute("aria-busy"), launchNode);
      assert.equal(new URL(page.url()).origin, origin, "a new Vault unlock cannot finish an earlier launch");
      assert.deepEqual(landings, []);
    } else {
      const result = await Promise.race([
        page.getByText(`${product} sign-in did not complete. Check the Vault binding and application setup, or open in a new tab to sign in manually.`, {exact: true})
          .waitFor().then(() => "manual entry"),
        page.getByRole("heading", {name: landing, exact: true}).waitFor().then(() => "navigated"),
      ]);
      assert.equal(result, "manual entry", "Manager must fail closed and show the manual-entry guidance");
      assert.equal(new URL(page.url()).origin, origin);
      assert.deepEqual(landings, []);
    }
    assert.equal(issued, 1);
    assert.deepEqual(redeems, outcome === "malformed" ? [] : [true], "only the original valid ticket may be redeemed");
  } finally {
    release.resolve();
    await context.close();
    await new Promise((resolve, reject) => peer.close(error => error ? reject(error) : resolve()));
  }
}

// Run against the Manager console and disposable issuers from vault_app_launch.py.
test("Manager browser launch handoff", async t => {
  const browser = await chromium.launch({chromiumSandbox: true, executablePath: process.env.CHROMIUM_BIN});
  try {
    for (const width of [1280, 390]) {
      await t.test(`Skillstore lands with the exact ticket fragment at width ${width}`,
        () => check(browser, {width, version: "tab-v1", expose: true, outcome: "fragment"}));
    }
    for (const [name, version, expose] of [
      ["missing", undefined, false], ["wrong", "tab-v2", true], ["unexposed", "tab-v1", false],
    ]) {
      await t.test(`Skillstore fails closed with a ${name} handshake`,
        () => check(browser, {version, expose, outcome: "manual"}));
    }
    await t.test("Skillstore refuses a malformed ticket before posting it",
      () => check(browser, {version: "tab-v1", expose: true, outcome: "malformed"}));
    await t.test("Skillstore cannot finish under a replacement Vault unlock",
      () => check(browser, {version: "tab-v1", expose: true, outcome: "stale"}));
    await t.test("Workboard still accepts an ordinary 204 on the same redeem path",
      () => check(browser, {product: "workboard", outcome: "plain"}));
  } finally {
    await browser.close();
  }
});
