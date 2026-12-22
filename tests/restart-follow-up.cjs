// UI integration with the real Manager frontend and routed service/inventory fixtures.
// No systemd actions or agent prompts are performed.
const { chromium } = require("playwright");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createInterface } = require("node:readline");
const { randomBytes } = require("node:crypto");
const { mkdtempSync, writeFileSync, rmSync } = require("node:fs");
const { tmpdir } = require("node:os");
const { join, resolve } = require("node:path");
const assert = require("node:assert/strict");

const base = { presence: "unconfigured", actions: [], unit: null, service: null, listening: null, revision: "read", agents: [] };
const before = {
  ...base, id: "shared-chat", kind: "messaging", unit: "shared-chat.service",
  listening: true, messaging_web_responded: true, agents: ["atlas", "scout"],
  service: { state: "active", sub: "running", pid: 100, invocation: "a".repeat(32) },
  actions: ["restart"], revision: "prior-check",
};
const after = { ...before, service: { ...before.service, pid: 101, invocation: "b".repeat(32) } };
const profile = { ...base, id: "atlas-home", kind: "home", presence: "present", agents: ["atlas"] };
const unrelated = { ...base, id: "unrelated-profile", kind: "hermes", presence: "present", agents: ["other"] };
const noControl = { ...before, id: "read-only-chat", unit: "read-only-chat.service", actions: ["check"], agents: [] };
const noObservation = { ...noControl, id: "unavailable-chat", unit: "unavailable-chat.service", service: null, actions: [] };
const machine = (resources) => [
  { id: "lab", hostname: "lab.example.test", group: "demo", transport: "local", online: true, resources: [...resources, noControl, noObservation] },
  { id: "east", hostname: "east.example.test", group: "demo", transport: "ssh", online: true, resources: [{ ...before, id: "east-chat" }] },
];

async function exercise(browser, url, key, width) {
  const page = await browser.newPage({ viewport: { width, height: 850 } });
  page.setDefaultTimeout(6000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  let snapshot = machine([before, profile, unrelated]);
  let calls = 0;
  let inventoryFails = false;
  let nextOutcome = "verified";
  let actionGate;
  let next = { ...after, messaging_web_responded: false };
  const binding = { node: "lab", resource: "shared-chat", name: "Private chat", url: "http://127.0.0.1:3420/chat", embed: false };
  await page.route("**/api/apps", r => r.fulfill({
    json: !inventoryFails && snapshot.some((m) => m.id === binding.node) ? [binding] : [],
  }));
  await page.route("**/api/fleet", (r) => inventoryFails ? r.fulfill({ status: 503 }) : r.fulfill({ json: snapshot }));
  await page.route("**/api/act", async (r) => {
    const request = r.request().postDataJSON();
    assert.deepEqual(Object.keys(request).sort(), ["action", "id", "node", "revision", "ticket"]);
    assert.deepEqual([request.node, request.id, request.action, request.revision], ["lab", "shared-chat", "restart", "prior-check"]);
    calls++;
    snapshot = machine([next, profile, unrelated]);
    await actionGate;
    await r.fulfill({ json: { outcome: nextOutcome } });
  });
  await page.goto(url);
  await page.getByLabel("Access key").fill(key);
  const button = (name) => page.getByRole("button", { name, exact: true });
  await button("Sign in").click();
  await page.locator("#shell").waitFor();
  if (await page.locator("#menu").isVisible()) await page.locator("#menu").click();
  await button("Machines").click();
  await button("Inspect machine lab").click();
  await button("View services").click();
  await page.getByRole("link", { name: "Set up service controls" }).waitFor();
  assert.equal(await page.locator("#machine").inputValue(), "lab");
  assert.equal(await page.getByRole("heading", { name: "east-chat", exact: true }).count(), 0);
  const card = (id) => page.locator(".inventory-row").filter({
    has: page.getByRole("heading", { name: id, exact: true }),
  });
  await card("read-only-chat").getByText("Service control was not offered by this machine. Check the node policy.").waitFor();
  await card("unavailable-chat").getByText("The helper could not observe this user service. Check the unit and refresh.").waitFor();
  assert.equal(await card("read-only-chat").getByRole("button", { name: "Restart", exact: true }).count(), 0);
  assert.equal(await card("unavailable-chat").getByRole("button", { name: "Restart", exact: true }).count(), 0);

  if (await page.locator("#menu").isVisible()) await page.locator("#menu").click();
  await button("Machines").click();
  await button("Inspect machine lab").click();
  inventoryFails = true;
  await button("Refresh").click();
  await page.getByText("Inventory unavailable. Resource and service states unknown.", { exact: true }).waitFor();
  await button("View services").click();
  assert.equal(await page.locator("#machine").inputValue(), "lab", "retain the shortcut's machine without an inventory option");
  assert.equal(await button("Restart").count(), 0);
  snapshot = machine([before, profile, unrelated]).filter((m) => m.id === "east");
  inventoryFails = false;
  await button("Refresh").click();
  await page.waitForFunction(() => !document.getElementById("refresh").disabled);
  assert.equal(await page.locator("#machine").inputValue(), "lab");
  assert.equal(await card("east-chat").count(), 0);
  assert.equal(await button("Restart").count(), 0);
  await page.goBack();
  await page.getByRole("heading", { name: /^Machine:/ }).waitFor();
  await button("Refresh").click();
  await page.waitForFunction(() => !document.getElementById("refresh").disabled);
  assert.equal(await page.locator("#machine option[value=lab]").count(), 0);
  await page.goForward();
  await page.getByRole("link", { name: "Set up service controls" }).waitFor();
  assert.equal(await page.locator("#machine").inputValue(), "lab", "restore the scoped Services history entry");
  assert.equal(await card("east-chat").count(), 0);
  assert.equal(await button("Restart").count(), 0);
  snapshot = machine([before, profile, unrelated]);
  await button("Refresh").click();
  await card("shared-chat").waitFor();
  assert.equal(await page.locator("#machine").inputValue(), "lab");
  assert.equal(await card("east-chat").count(), 0);
  assert.equal(calls, 0);

  const panel = page.getByRole("region", { name: "Restart follow-up" });
  const dialog = page.getByRole("dialog");
  const restart = () => button("Restart").click();
  const confirm = () => button("Confirm restart").click();
  const dismiss = () => button("Dismiss").click();
  const expectText = (where, text) => where.getByText(text, { exact: true }).waitFor();
  await restart();
  await expectText(dialog, "atlas · atlas-home");
  await expectText(dialog, "scout · No registered profile in inventory");
  assert.doesNotMatch(await dialog.innerText(), /unrelated-profile/);
  await button("Cancel").click();
  assert.equal(calls, 0);
  assert.equal(await panel.isVisible(), false);
  await restart();
  await confirm();
  await expectText(panel, "Systemd verified the restart; fresh inventory reports a running service.");
  await expectText(panel, "Messaging web: No matching response yet.");
  const heading = panel.getByRole("heading", { name: "Restart follow-up", exact: true });
  const focus = await heading.evaluate((element) => ({
    focused: document.activeElement === element,
    active: document.activeElement.tagName,
    scrollTop: window.scrollY,
  }));
  assert.equal(focus.focused, true, JSON.stringify(focus));
  const visibleHeading = await heading.boundingBox();
  assert(visibleHeading.y >= 0 && visibleHeading.y < 850, JSON.stringify(visibleHeading));
  await panel.getByText("Agent and job recovery: Not verified.", { exact: false }).waitFor();
  assert.equal(await panel.getByRole("link", { name: /Private chat/ }).getAttribute("href"), binding.url);
  assert.equal(calls, 1);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await dismiss();

  const reset = async () => {
    inventoryFails = false;
    snapshot = machine([before, profile, unrelated]);
    await button("Refresh").click();
    await restart();
  };
  await reset();
  next = { ...after, messaging_web_responded: true };
  await confirm();
  await expectText(panel, "Messaging web: Endpoint responded.");
  await dismiss();

  await reset();
  inventoryFails = true;
  await confirm();
  await expectText(panel, "Systemd verified the restart, but fresh inventory for this exact service is unavailable.");
  assert.equal(await panel.getByText("Messaging web: Endpoint responded.", { exact: true }).count(), 0);
  await dismiss();

  await reset();
  next = before;
  await confirm();
  await expectText(panel, "Systemd verified the restart, but fresh inventory no longer confirms a new running service.");
  await dismiss();

  await reset();
  next = after;
  nextOutcome = "unknown";
  await confirm();
  await expectText(panel, "Restart was not verified. Inspect the service and its Activity receipt before retrying.");
  assert.equal(calls, 5);
  await dismiss();

  await reset();
  nextOutcome = "verified";
  let releaseAction;
  actionGate = new Promise((resolve) => { releaseAction = resolve; });
  const sent = page.waitForRequest((request) => request.url().endsWith("/api/act"));
  await confirm();
  await sent;
  if (await page.locator("#menu").isVisible()) await page.locator("#menu").click();
  await button("Activity").click();
  releaseAction();
  await expectText(panel, "Systemd verified the restart; fresh inventory reports a running service.");
  assert.equal(await page.locator("#title").evaluate((element) => document.activeElement === element), true);
  assert.equal(calls, 6);
  if (await page.locator("#menu").isVisible()) await page.locator("#menu").click();
  await button("Sign out").click();
  assert.equal(await panel.isVisible(), false);
  assert.deepEqual(errors, []);
  await page.close();
}

async function main() {
  const root = mkdtempSync(join(tmpdir(), "manager-restart-"));
  const key = randomBytes(32).toString("hex");
  const write = (name, data) => writeFileSync(join(root, name), data, { mode: 0o600 });
  write("key", key);
  write("node.toml", "id='lab'\n[[resource]]\nid='console'\nkind='manager'\nport=7810\n");
  write("fleet.toml", `[[machine]]\nid='lab'\nlocal='${join(root, "node.toml")}'\n`);
  let manager, browser;
  try {
    manager = spawn(resolve(process.env.MANAGER_BIN || "target/debug/soulsteads-agent-manager"), [
      "serve", root, "--port", "0",
    ], { stdio: ["ignore", "pipe", "inherit"] });
    const [url] = await Promise.race([
      once(createInterface({ input: manager.stdout }), "line"),
      once(manager, "exit").then(([code]) => { throw Error(`Manager exited: ${code}`); }),
    ]);
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
    for (const width of [1280, 390]) await exercise(browser, url, key, width);
  } finally {
    await browser?.close();
    if (manager?.exitCode === null && manager.pid) {
      const exited = once(manager, "exit");
      manager.kill();
      await exited;
    }
    rmSync(root, { recursive: true, force: true });
  }
}
main().catch((error) => { console.error(error); process.exitCode = 1; });
