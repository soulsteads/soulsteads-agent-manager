"use strict";

// Run with node --test (Playwright and Chromium required). Only the browser
// and checked-in web assets are real; this loopback server has no backup effects.
const assert = require("node:assert/strict");
const { readFile } = require("node:fs/promises");
const { createServer } = require("node:http");
const path = require("node:path");
const { test } = require("node:test");
const { chromium } = require("playwright");

const scope = { node: "fixture-node", root: "user-root", profile: "atlas", destination: "private-archive" };
const base = `/api/skillstore-backup/${scope.node}/${scope.root}/${scope.profile}`;
const destination = `${base}/${scope.destination}`;
const receiptPath = (ticket) => `${destination}/receipts/${ticket}`;
const entry = "Back up skills to Skillstore";
const fixtureKey = "fixture-only-no-real-access";
const review = "cb9cb111-72bb-4471-bf29-e850346e9cb1";
const skill = { candidate_id: "a".repeat(64), name: "fixture-skill", digest: "sha256:" + "b".repeat(64) };
const disposition = "X-Manager-Backup-Disposition";
const button = (view, name) => view.getByRole("button", { name, exact: true });
const visible = (locator) => locator.waitFor({ state: "visible" });
const routeParams = (view, ticket) => ({ view, ...Object.fromEntries(
  Object.entries({ ...scope, ticket }).map(([key, value]) => ["backup_" + key, value]),
) });
const query = (url) => Object.fromEntries(new URL(url).searchParams);

function json(res, data, status = 200, headers = {}) {
  res.writeHead(status, { "Content-Type": "application/json", ...headers });
  res.end(JSON.stringify(data));
}

function completed(ticket) {
  return { ...scope, ticket, transport: "local", status: "complete", can_review_again: false,
    items: [{ ...skill, status: "saved", initial_revision: 1 }] };
}

async function fixture(t, handlePost) {
  const web = path.join(__dirname, "../web");
  const assets = new Map([["/", "index.html"], ...[
    "mark.svg", "style.css", "storage.css", "containers.css", "vault.css", "skillstore-backup.css",
    "storage.js", "containers.js", "setup.js", "vault.js", "skillstore-backup.js", "manager.js",
    "vault-provider.css", "vault-provider.js", "software.js",
  ].map((name) => ["/" + name, name])]);
  const types = { ".js": "text/javascript", ".css": "text/css", ".html": "text/html", ".svg": "image/svg+xml" };
  const posts = [], reads = [], failures = [], records = new Map(), history = [];
  const session = "owner." + "a".repeat(64);
  const server = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, "http://127.0.0.1");
      const pathname = url.pathname;
      const asset = req.method === "GET" && assets.get(pathname);
      if (asset) {
        res.setHeader("Content-Type", types[path.extname(asset)]);
        return res.end(await readFile(path.join(web, asset)));
      }
      if (req.method === "GET" && pathname === "/api/owner")
        return json(res, { mode: "legacy", session_active: req.headers.authorization === "Bearer " + session });
      if (req.method === "POST" && pathname === "/api/owner/legacy-login") {
        assert.equal(req.headers.authorization, "Bearer " + fixtureKey);
        return json(res, { session });
      }
      assert.equal(req.headers.authorization, "Bearer " + session);
      if (req.method === "GET") {
        if (pathname === "/api/fleet") return json(res, [{ id: scope.node, online: true, transport: "local", resources: [] }]);
        if (pathname === "/api/apps") return json(res, []);
        if (pathname === "/api/history") return json(res, history);
        if (pathname === `/api/hermes/${scope.node}`) return json(res, { node: scope.node,
          roots: [{ id: scope.root, profiles: [{ id: scope.profile, registered: [], can_register: false }] }] });
        if (pathname === base) return json(res, { destinations: [{ id: scope.destination }] });
        if (pathname === `${destination}/preview`) return json(res, { review, items: [{ ...skill, status: "eligible" }] });
        if (pathname.startsWith(receiptPath(""))) {
          const ticket = pathname.slice(receiptPath("").length);
          assert.match(ticket, /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
          reads.push(pathname);
          return records.has(ticket) ? json(res, records.get(ticket)) : json(res, {}, 404, { [disposition]: "receipt-absent" });
        }
      }
      if (req.method === "POST" && (pathname === destination || pathname.startsWith(receiptPath("")))) {
        let raw = "";
        for await (const chunk of req) raw += chunk;
        const body = JSON.parse(raw);
        posts.push(body);
        return handlePost(res, body, pathname);
      }
      assert.fail(`Unexpected request: ${req.method} ${pathname}`);
    } catch (error) {
      failures.push(error);
      res.destroy();
    }
  });
  await new Promise((resolve, reject) => server.listen(0, "127.0.0.1", resolve).once("error", reject));
  let browser;
  t.after(async () => {
    try { await browser?.close(); }
    finally {
      await new Promise((resolve) => { server.close(resolve); server.closeAllConnections(); });
    }
    assert.deepEqual(failures, []);
  });
  browser = await chromium.launch({ executablePath: process.env.CHROMIUM || undefined, timeout: 10000 });
  const origin = `http://127.0.0.1:${server.address().port}`;
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, serviceWorkers: "block" });
  await context.route("**/*", (route) => {
    if (new URL(route.request().url()).origin === origin) return route.continue();
    failures.push(new Error("Browser tried to reach a non-fixture origin"));
    return route.abort();
  });
  await context.addInitScript((endpoint) => {
    const fetch = window.fetch;
    window.fetch = (url, options) => {
      if (url === endpoint && options?.method === "POST") window.initialBackupDispatchURL = location.href;
      return fetch(url, options);
    };
  }, destination);
  const page = await context.newPage();
  page.setDefaultTimeout(4000);
  page.on("pageerror", (error) => failures.push(error));
  const view = page.getByRole("region", { name: "Skillstore backup", exact: true });
  return { origin, page, view, posts, reads, records, history };
}

async function signIn(page) {
  await page.getByLabel("Access key").fill(fixtureKey);
  await button(page, "Sign in").click();
  await visible(page.locator("#shell"));
}

async function submitFromHermes({ page, origin, view }) {
  await page.goto(origin + "/?view=hermes");
  await signIn(page);
  const discovery = page.getByRole("region", { name: "Hermes profile discovery" });
  await page.getByRole("combobox", { name: "Machine", exact: true }).selectOption(scope.node);
  await discovery.getByRole("combobox", { name: "Discovered profile" }).selectOption(scope.profile);
  await button(discovery, entry).click();
  await button(view, "Preview skills").click();
  await view.getByRole("checkbox", { name: "Select " + skill.name, exact: true }).check();
  await button(view, "Review private backup").click();
  await button(view.getByRole("dialog"), "Save private backup").click();
}

const waitForUnconfirmed = (view) => visible(view.getByText(/save acknowledgement is unconfirmed/i));
const waitForSaved = (view) => visible(view.getByRole("list", { name: "Per-skill backup results" })
  .getByText("Backed up", { exact: true }));

test("a lost initial acknowledgement retains the exact Hermes receipt before dispatch and across reload", { timeout: 25000 }, async (t) => {
  const app = await fixture(t, (res, { ticket }) => json(res, completed(ticket)));
  const { origin, page, view, posts, reads, records } = app;
  let acknowledged;
  await page.route(origin + destination, async (route) => {
    acknowledged = (await route.fetch({ maxRedirects: 0 })).status();
    await route.abort();
  }, { times: 1 });
  await submitFromHermes(app);
  await waitForUnconfirmed(view);
  assert.equal(acknowledged, 200);
  assert.equal(posts.length, 1);
  const { ticket } = posts[0];
  assert.deepEqual(posts[0], { review, ticket, selected: [skill.candidate_id] });
  const expected = routeParams("hermes", ticket);
  assert.deepEqual(query(await page.evaluate(() => window.initialBackupDispatchURL)), expected,
    "the exact receipt must be in the URL before the first POST");
  assert.deepEqual(query(page.url()), expected);

  await page.reload();
  await page.locator("#shell").waitFor({ state: "visible" });
  await waitForUnconfirmed(view);
  assert.equal(await button(page, "Hermes").getAttribute("aria-current"), "page");
  assert.deepEqual(query(page.url()), expected, "receipt-absent without a refused POST must not clear the route");
  assert.deepEqual(reads, [receiptPath(ticket)]);
  assert.equal(await button(view, "Preview skills").count(), 0);
  await visible(view.getByText(ticket, { exact: true }));

  records.set(ticket, completed(ticket));
  await button(view, "Refresh receipt").click();
  await waitForSaved(view);
  assert.deepEqual(reads, [receiptPath(ticket), receiptPath(ticket)]);
  assert.equal(posts.length, 1, "reload and refresh must not submit another backup");

  await button(view, "Back").click();
  assert.deepEqual(query(page.url()), { view: "hermes" });
  await view.waitFor({ state: "hidden" });
  await page.goBack();
  await waitForSaved(view);
  assert.deepEqual(query(page.url()), expected, "intentional close leaves the receipt available through browser Back");
  assert.equal(posts.length, 1);
});

test("only an explicit refusal followed by exact receipt absence clears the route", { timeout: 25000 }, async (t) => {
  const app = await fixture(t, (res) => json(res, {}, 503, { [disposition]: "not-admitted" }));
  const { origin, page, view, posts, reads } = app;
  // First exact GET reaches the fixture, but an intermediary strips its proof.
  await page.route(origin + receiptPath("*"), async (route) => {
    const reply = await route.fetch({ maxRedirects: 0 });
    await route.fulfill({ status: reply.status(), json: {} });
  }, { times: 1 });
  await submitFromHermes(app);
  await waitForUnconfirmed(view);
  assert.equal(posts.length, 1);
  const { ticket } = posts[0];
  assert.deepEqual(reads, [receiptPath(ticket)]);
  assert.deepEqual(query(page.url()), routeParams("hermes", ticket));
  assert.equal(await button(view, "Preview skills").count(), 0);

  await button(view, "Refresh receipt").click();
  await visible(view.getByText(/refused this backup before creating a receipt/i));
  await visible(button(view, "Preview skills"));
  assert.deepEqual(reads, [receiptPath(ticket), receiptPath(ticket)]);
  assert.deepEqual(query(page.url()), { view: "hermes" }, "the proven unadmitted receipt must be removed from the URL");
  assert.equal(posts.length, 1, "refusal reconciliation must not submit another backup");
});

test("an Activity receipt stays on the same ticket through reload and explicit reapproval", { timeout: 25000 }, async (t) => {
  const ticket = "8b9523c2-d15b-4c0d-9fc0-ee3684a602e5";
  const reviewResult = { review, items: [{ ...skill, status: "eligible" }] };
  const app = await fixture(t, (res, body, pathname) => {
    if (pathname === receiptPath(ticket) + "/review") {
      assert.deepEqual(body, {});
      return json(res, reviewResult);
    }
    assert.equal(pathname, receiptPath(ticket) + "/reapprove");
    const data = completed(ticket);
    app.records.set(ticket, data);
    return json(res, data);
  });
  const { origin, page, view, history, records, posts, reads } = app;
  records.set(ticket, { ...completed(ticket), status: "unconfirmed", can_review_again: true,
    items: [{ ...skill, status: "unconfirmed", head_revision: 0 }] });
  history.push({ action: "skillstore_backup", node: scope.node, outcome: "unknown", ticket, time: 1,
    backup: { root: scope.root, profile: scope.profile, destination: scope.destination, transport: "local" } });
  await page.goto(origin + "/?view=activity");
  await signIn(page);
  await page.getByText("Receipt", { exact: true }).click();
  await button(page, "Open Skillstore backup").click();
  const expected = routeParams("activity", ticket);
  await visible(button(view, "Review same selection again"));
  assert.deepEqual(query(page.url()), expected);

  history.length = 0;
  await page.reload();
  await page.locator("#shell").waitFor({ state: "visible" });
  await button(view, "Review same selection again").click();
  await button(view, "Review private backup").click();
  await button(view.getByRole("dialog"), "Save private backup").click();
  await waitForSaved(view);
  assert.equal(posts.length, 2);
  const { attempt } = posts[1];
  assert.match(attempt, /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/);
  assert.notEqual(attempt, ticket);
  assert.deepEqual(posts[1], { review, attempt, selected: [skill.candidate_id] });
  assert.deepEqual(reads, [receiptPath(ticket), receiptPath(ticket)]);
  assert.deepEqual(query(page.url()), expected);
});
