// Run with the installed MANAGER_BIN, CHROMIUM and Playwright in NODE_PATH.
"use strict";

const assert = require("node:assert/strict");
const { randomBytes } = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { test } = require("node:test");
const { chromium } = require("playwright");

const id = "a".repeat(64);
const revision = "b".repeat(64);
const started = "2026-01-01T00:00:00Z";
const owners = ["local", "peer"];
const receiptPath = (receipt) => `/api/containers/${receipt.node}/receipts/${receipt.ticket}`;
const deferred = () => Promise.withResolvers();

async function consoleUrl(child) {
  const lines = createInterface({ input: child.stdout });
  try {
    const [url] = await once(lines, "line", { signal: AbortSignal.timeout(5000) });
    assert.match(url, /^http:\/\/127\.0\.0\.1:[0-9]+$/);
    return url;
  } finally {
    lines.close();
  }
}

async function signIn(page, origin, key) {
  await page.goto(origin);
  await page.getByLabel("Access key").fill(key);
  await page.getByRole("button", { name: "Sign in" }).click();
  await page.getByRole("navigation", { name: "Agent inventory" }).waitFor();
}

function nav(page, name) {
  return page.getByRole("navigation", { name: "Agent inventory" }).getByRole("button", { name, exact: true }).click();
}

function refresh(page) {
  return page.getByRole("button", { name: "Refresh", exact: true }).click();
}

async function inspect(page, node) {
  await page.getByRole("button", { name: new RegExp(`^Inspect worker [a-f0-9]{12} on ${node}$`) }).click();
  return page.locator(".container-detail");
}

async function openReceipt(page, receipt) {
  await nav(page, "Activity");
  await refresh(page);
  const detail = page.locator(`details[data-ticket="${receipt.ticket}"]`);
  await detail.locator("summary").click();
  await detail.getByRole("button", { name: "Open exact container" }).click();
  return page.locator(".container-detail");
}

async function submit(page, detail, action) {
  await detail.getByRole("button", { name: action, exact: true }).click();
  await page.getByRole("dialog").getByRole("button", { name: `${action} container`, exact: true }).click();
}

function controls(page, name, enabled) {
  return page.waitForFunction(({ name, enabled }) => [...document.querySelectorAll("#containers .container-action")]
    .some((button) => button.textContent === name && button.getAttribute("aria-disabled") === String(!enabled)), { name, enabled });
}

test("Refresh reconciles exact pending receipts while preserving scope and terminal results", { timeout: 60_000 }, async () => {
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), "manager-container-receipts-"));
  const key = randomBytes(32).toString("hex");
  fs.writeFileSync(path.join(scratch, "key"), `${key}\n`, { mode: 0o600 });
  fs.writeFileSync(path.join(scratch, "fleet.toml"), owners.map((node) =>
    `[[machine]]\nid="${node}"\nlocal="${scratch}/${node}.toml"\n`).join("\n"), { mode: 0o600 });
  for (const node of owners) {
    fs.writeFileSync(path.join(scratch, `${node}.toml`),
      `id="${node}"\n[[resource]]\nid="manager"\nkind="manager"\nport=7810\n`, { mode: 0o600 });
  }
  const manager = spawn(process.env.MANAGER_BIN, ["serve", scratch, "--port", "0"], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  let browser;
  const receipts = new Map();
  const reads = [];
  const posts = [];
  const errors = [];
  const state = new Map(owners.map((node) => [node, "created"]));
  const mutations = new Map(owners.map((node) => [node, deferred()]));
  const nextRead = new Map();
  const finish = (node, outcome = "verified") => {
    const receipt = [...receipts.values()].findLast((entry) => entry.node === node);
    receipt.outcome = outcome;
    if (outcome === "verified") state.set(node, "running");
    mutations.get(node).resolve();
  };
  const turn = (node, verb) => ({ node, verb, ready: deferred() });
  const actor = new Map(owners.map((node) => [node, turn(node, "start")]));
  const intercept = async (route, context) => {
    const url = new URL(route.request().url());
    if (url.pathname === "/api/history") return route.fulfill({ json: [...receipts.values()] });
    if (url.pathname === "/api/containers") {
      return route.fulfill({ json: owners.map((node) => ({ node, group: node, transport: "local", report: {
        status: "ready", partial: false, truncated: false, containers: [{ id, revision, name: "worker",
          image: "test:one", image_id: `sha256:${id}`, state: state.get(node), created_at: started,
          started_at: state.get(node) === "running" ? started : null, finished_at: null, health: null,
          actions: state.get(node) === "running" ? ["stop", "restart"] : ["start"] }],
      } })) });
    }
    const [, node, ticket] = url.pathname.match(/^\/api\/containers\/(local|peer)(?:\/receipts\/([^/]+))?$/) || [];
    if (!node) return route.continue();
    if (!ticket) {
      assert.equal(route.request().method(), "POST");
      assert.equal(context, "actor");
      const body = route.request().postDataJSON();
      assert.equal(body.id, id);
      assert.equal(body.action, actor.get(node).verb);
      const receipt = { ...body, node, time: 1, action: `container_${body.action}`, outcome: "pending" };
      posts.push(receipt.ticket);
      receipts.set(receipt.ticket, receipt);
      actor.get(node).ready.resolve(receipt);
      await mutations.get(node).promise;
      return route.fulfill({ json: receipt });
    }
    assert.equal(route.request().method(), "GET");
    const receipt = receipts.get(ticket);
    assert.equal(node, receipt.node);
    const snapshot = { ...receipt };
    reads.push({ context, node, ticket });
    const behavior = nextRead.get(context + ticket);
    if (behavior) {
      nextRead.delete(context + ticket);
      await behavior(route, snapshot);
    } else {
      await route.fulfill({ json: snapshot });
    }
  };
  const expectRead = (page, receipt, action) => {
    const response = page.waitForResponse((reply) => new URL(reply.url()).pathname === receiptPath(receipt));
    return Promise.all([response, action()]).then(([reply]) => reply);
  };
  try {
    const origin = await consoleUrl(manager);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    const contexts = await Promise.all([browser.newContext(), browser.newContext()]);
    const pages = await Promise.all(contexts.map((context) => context.newPage()));
    const [acting, watching] = pages;
    for (const [index, page] of pages.entries()) {
      page.setDefaultTimeout(8000);
      await page.route(`${origin}/api/**`, (route) => intercept(route, index ? "observer" : "actor"));
      page.on("pageerror", (error) => errors.push(error.message));
      await signIn(page, origin, key);
    }
    await nav(acting, "Containers");
    await submit(acting, await inspect(acting, "local"), "Start");
    const local = await actor.get("local").ready.promise;
    await acting.getByRole("button", { name: "Back to containers" }).click();
    await submit(acting, await inspect(acting, "peer"), "Start");
    const peer = await actor.get("peer").ready.promise;
    for (const receipt of [local, peer]) {
      const reply = await expectRead(watching, receipt, () => openReceipt(watching, receipt));
      assert.equal((await reply.json()).outcome, "pending");
      await controls(watching, "Start", false);
    }
    await watching.getByRole("button", { name: "Back to containers" }).click();
    await watching.getByRole("combobox", { name: "Machine" }).selectOption("local");
    await inspect(watching, "local");
    const before = reads.length;
    nextRead.set("observer" + local.ticket, (route) => route.fulfill({ status: 503 }));
    assert.equal((await expectRead(watching, local, () => refresh(watching))).status(), 503);
    await controls(watching, "Start", false);
    assert.deepEqual(reads.slice(before).map((read) => read.node), ["local"]);

    const oldRead = deferred();
    const oldReply = deferred();
    nextRead.set("observer" + local.ticket, async (route, snapshot) => {
      oldRead.resolve();
      await oldReply.promise;
      await route.fulfill({ json: snapshot });
    });
    await refresh(watching);
    await oldRead.promise;
    finish("local");
    const recovery = watching.waitForResponse(async (reply) => new URL(reply.url()).pathname === receiptPath(local)
      && (await reply.json()).outcome === "verified");
    await refresh(watching);
    oldReply.resolve();
    await recovery;
    await controls(watching, "Stop", true);
    await watching.getByRole("button", { name: "Back to containers" }).click();
    await watching.getByRole("combobox", { name: "Machine" }).selectOption("");
    await inspect(watching, "peer");
    await controls(watching, "Start", false);
    finish("peer");
    assert.equal((await (await expectRead(watching, peer, () => refresh(watching))).json()).outcome, "verified");
    await controls(watching, "Stop", true);

    // A delayed GET with pending must never roll back the initiating session’s final POST receipt.
    actor.set("local", turn("local", "restart"));
    mutations.set("local", deferred());
    await acting.getByRole("button", { name: "Back to containers" }).click();
    await submit(acting, await inspect(acting, "local"), "Restart");
    const restart = await actor.get("local").ready.promise;
    const racingRead = deferred();
    const racingReply = deferred();
    nextRead.set("actor" + restart.ticket, async (route, snapshot) => {
      racingRead.resolve();
      await racingReply.promise;
      await route.fulfill({ json: snapshot });
    });
    await refresh(acting);
    await racingRead.promise;
    finish("local");
    await acting.getByText("Verified by Docker", { exact: true }).first().waitFor();
    const pendingReply = acting.waitForResponse((reply) => new URL(reply.url()).pathname === receiptPath(restart));
    racingReply.resolve();
    assert.equal((await (await pendingReply).json()).outcome, "pending");
    await acting.getByRole("button", { name: "Check receipt", exact: true }).waitFor();
    await controls(acting, "Stop", true);
    assert.equal(await acting.locator(".container-receipt").getByText("Verified by Docker", { exact: true }).count(), 1);
    assert.equal(posts.length, 3);
    assert.deepEqual(errors, []);
  } finally {
    for (const mutation of mutations.values()) mutation.resolve();
    await browser?.close();
    if (manager.exitCode === null && manager.signalCode === null) {
      manager.kill();
      await once(manager, "exit");
    }
    fs.rmSync(scratch, { force: true, recursive: true });
  }
});

test("automatic discovery refreshes visible inventory and keeps grants scoped", { timeout: 60_000 }, async () => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "manager-discovery-"));
  const key = randomBytes(32).toString("hex");
  const write = (name, data) => fs.writeFileSync(path.join(root, name), data, { mode: 0o600 });
  write("key", key);
  write("fleet.toml", `[[machine]]\nid="peer"\nlocal="${root}/peer.toml"\n`);
  write("peer.toml", 'id="peer"\n[[resource]]\nid="manager"\nkind="manager"\nport=7810\n');
  write("console-preferences.json", JSON.stringify({ version: 1, refresh_seconds: 1 }));
  const manager = spawn(process.env.MANAGER_BIN, ["serve", root, "--port", "0"], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  let browser;
  try {
    const origin = await consoleUrl(manager);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    const page = await browser.newPage();
    page.setDefaultTimeout(15_000);
    let reads = 0;
    const replacement = "c".repeat(64);
    await page.route("**/api/containers", async route => {
      const first = ++reads === 1;
      await route.fulfill({ json: [{ node: "peer", group: "test", transport: "ssh", report: {
        status: "ready", partial: false, truncated: false, containers: [{
          id: first ? id : replacement, revision, name: "worker", state: "exited",
          image: "worker:test", image_id: "sha256:" + id, created_at: started, health: null,
          started_at: started, finished_at: started, actions: first ? ["start"] : [],
        }],
      } }] });
    });
    await signIn(page, origin, key);
    await nav(page, "Containers");
    const search = page.getByRole("searchbox", { name: "Search containers" });
    await search.fill("worker");
    await page.getByRole("button", { name: "Inspect worker aaaaaaaaaaaa on peer" }).waitFor();
    await page.getByRole("button", { name: "Inspect worker cccccccccccc on peer" }).waitFor();
    assert.equal(await search.inputValue(), "worker");
    assert.equal(await page.locator(".container-list").getByText("Read only").count(), 1);
    assert.equal(await page.getByRole("button", { name: "Inspect worker aaaaaaaaaaaa on peer" }).count(), 0);
    await nav(page, "Machines");
    const stopped = reads;
    await page.waitForTimeout(5500);
    assert.equal(reads, stopped);
  } finally {
    await browser?.close();
    manager.kill();
    if (manager.exitCode === null && manager.signalCode === null) await once(manager, "exit");
    fs.rmSync(root, { recursive: true, force: true });
  }
});
