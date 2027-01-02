// Local, synthetic policies only. No service manager or installed agent is needed.
// Run with absolute MANAGER_BIN, CHROMIUM and NODE_PATH (Playwright).
const assert = require("node:assert/strict");
const { spawn, execFileSync } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const { createServer } = require("node:http");
const { messagingIngress } = require("./messaging_ingress.cjs");
const os = require("node:os");
const path = require("node:path");
const { createInterface } = require("node:readline");
const { test } = require("node:test");
const playwright = require("playwright");

async function consoleUrl(manager) {
  const lines = createInterface({ input: manager.stdout });
  try {
    const [url] = await once(lines, "line", {
      signal: AbortSignal.timeout(5000),
    });
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    return url;
  } finally {
    lines.close();
  }
}

async function stop(manager) {
  if (manager.exitCode !== null || manager.signalCode !== null || !manager.pid)
    return;
  manager.kill();
  try {
    await once(manager, "exit", { signal: AbortSignal.timeout(3000) });
  } catch (error) {
    if (error.name !== "AbortError") throw error;
    manager.kill("SIGKILL");
    await once(manager, "exit", { signal: AbortSignal.timeout(3000) });
  }
}

async function withFleet(run, { scale = false, messagingBin = null, fresh = false, chatShortcut = false } = {}) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "sam-agents-"));
  const cwd = process.cwd();
  const key = randomBytes(32).toString("hex");
  const write = (file, body) =>
    fs.writeFileSync(path.join(root, file), body, { mode: 0o600 });
  const policy = (id, resources) =>
    write(
      `${id}.toml`,
      [
        `id = ${JSON.stringify(id)}`,
        ...resources.map((resource) =>
          [
            "[[resource]]",
            ...Object.entries(resource).map(
              ([name, value]) => `${name} = ${JSON.stringify(value)}`,
            ),
          ].join("\n"),
        ),
      ].join("\n"),
    );
  const app = createServer((_req, res) =>
    res.end("Synthetic native application"),
  );
  let manager, browser, messaging, ingress;
  try {
    app.listen(0, "127.0.0.1");
    await once(app, "listening");
    const port = app.address().port;
    const appUrl = `http://127.0.0.1:${port}/`;
    const closed = createServer().listen(0, "127.0.0.1");
    await once(closed, "listening");
    const closedPort = closed.address().port;
    await new Promise((resolve) => closed.close(resolve));
    const tls = Boolean(messagingBin && process.env.MANAGER_MESSAGING_NGINX);
    const messagingUrl = messagingBin ? `${tls ? "https" : "http"}://127.0.0.1:${closedPort}/` : appUrl;
    let messagingKey;
    if (messagingBin) {
      const work = path.join(root, "workspace");
      const state = path.join(root, "messaging-state");
      for (const dir of [work, state, path.join(state, "research"), path.join(state, "build")])
        fs.mkdirSync(dir, { mode: 0o700 });
      // Messaging locks the manifest directory. Manager needs its own root for the journal.
      const manifest = path.join(root, "messaging", "messaging.json");
      fs.mkdirSync(path.dirname(manifest), { mode: 0o700 });
      const witness = path.join(root, "backend-invoked");
      const backend = path.join(root, "unwanted-backend");
      write("unwanted-backend", `#!/bin/sh\n: > "${witness}"\nexit 3\n`);
      fs.chmodSync(backend, 0o700);
      write(path.relative(root, manifest), JSON.stringify({
        stateDir: state,
        agents: ["research", "build"].map((id) => ({ id, config: { acp: { command: backend, args: [] } } })),
        privateWorkspace: {
          directory: work, owner: "fixture", origin: messagingUrl.slice(0, -1),
          browserLogin: true, agents: ["research", "build"],
        },
      }));
      const env = { HOME: root, PATH: "/usr/bin:/bin", TOKIO_WORKER_THREADS: "2" };
      messagingKey = execFileSync(messagingBin, ["workspace", "issue-key", "--directory", work], {
        cwd: root, env, encoding: "utf8",
      }).trim();
      execFileSync(messagingBin, ["--check-config", "--config", manifest], { cwd: root, env });
      messaging = spawn(messagingBin, ["--serve", "--config", manifest],
        { cwd: root, env, stdio: "ignore" });
      if (tls) ingress = messagingIngress(root, work, closedPort, process.env.MANAGER_MESSAGING_NGINX, env);
      for (let attempt = 0; attempt < 40; attempt++) {
        try {
          if (ingress ? await ingress.ready() : (await fetch(messagingUrl + "login")).ok) break;
        } catch {}
        assert(messaging.exitCode === null && (!ingress || ingress.child.exitCode === null) && attempt < 39,
          "Messaging fixture did not start");
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
    }
    const present = path.join(root, "present");
    const missing = path.join(root, "missing");
    const unreadable = path.join(root, "unsupported-marker");
    for (const dir of [present, missing, unreadable]) fs.mkdirSync(dir);
    fs.mkdirSync(path.join(unreadable, "openclaw.json"));
    for (const file of ["openclaw.json", "config.yaml", "soulsteads.json"])
      write(`present/${file}`, "synthetic marker");
    write("key", key);
    const unit = () => `sam-fixture-${randomBytes(8).toString("hex")}.service`;
    const oc = (id, fields) => ({ id, kind: "openclaw", ...fields });
    const support = (id, kind, agents, listener = port) => ({ id, kind, port: listener, agents });
    const east = [
      oc("atlas", {
        path: present,
        unit: `atlas-${unit()}`,
        cli: "/usr/bin/true",
      }),
      oc("shared-openclaw", { unit: unit(), agents: ["atlas", "other"] }),
      oc("direct-root", { path: present, unit: unit() }),
      oc("missing-root", {
        path: missing,
        agents: ["ghost"],
        cli: "/usr/bin/true",
      }),
      oc("ghost", { unit: unit() }),
      oc("unavailable-root", { path: unreadable }),
      oc("open-probe", { port }),
      oc("closed-probe", { port: closedPort }),
      { id: "hermes-unit", kind: "hermes", unit: unit(), agents: ["ghost"] },
      {
        id: "generic-gateway",
        kind: "gateway",
        unit: unit(),
        agents: ["ghost"],
      },
      { id: "hermes-root", kind: "hermes", path: present, agents: ["ghost"] },
      {
        id: "hermes-explicit",
        kind: "hermes",
        unit: unit(),
        agents: ["ghost"],
      },
      { id: "home-atlas", kind: "home", path: present, agents: ["atlas"] },
      support("chat", "messaging", ["atlas"], messagingBin ? closedPort : port),
      support("model-router", "router", ["atlas"]),
      support("atlas-similar", "messaging", ["atlas-test"]),
      ...Array.from({ length: scale ? 62 : 0 }, (_, i) => ({
        id: `lab-resource-${String(i).padStart(2, "0")}`,
        kind: "router",
        path: path.join(present, "config.yaml"),
        agents: [`runner-${i}`],
      })),
    ];
    policy("east", east);
    policy("west", [
      oc("west-root", { path: present, agents: ["atlas"] }),
      oc("west-ghost", { unit: unit(), agents: ["ghost"] }),
      support("work", "workboard", ["atlas"]),
      support("skills", "skillstore", ["atlas", "atlas"]),
      support("west-gateway", "gateway", ["atlas"]),
      support("atlas", "router", []),
      support("case-decoy", "router", ["Atlas"]),
    ]);
    policy("idle", [support("unassigned", "skillstore", [])]);
    write(
      "fleet.toml",
      ["east", "west", "offline", "idle"]
        .map(
          (id) =>
            `[[machine]]\nid = "${id}"\ngroup = "${id === "east" || id === "offline" ? "production" : "lab"}"\nlocal = ${JSON.stringify(path.join(root, id + ".toml"))}`,
        )
        .concat(
          `[[app]]\nnode = "east"\nresource = "chat"\nname = "Atlas Chat"\nurl = "${messagingUrl}"\nembed = ${!messagingBin && !chatShortcut}`,
          chatShortcut ? 'chat_agents = { atlas = "build" }' : "",
        )
        .join("\n"),
    );
    if (fresh) {
      policy("local", [{ id: "console", kind: "manager", port }]);
      write("fleet.toml", `[[machine]]\nid = "local"\nlocal = ${JSON.stringify(path.join(root, "local.toml"))}\n`);
    }
    const bin = process.env.MANAGER_BIN;
    assert(
      path.isAbsolute(bin ?? ""),
      "set MANAGER_BIN to the absolute Manager binary path",
    );
    assert(
      path.isAbsolute(process.env.CHROMIUM ?? ""),
      "set CHROMIUM to the absolute Chromium path",
    );
    process.chdir(root);
    manager = spawn(bin, ["serve", root, "--port", "0"], {
      stdio: ["ignore", "pipe", "inherit"],
      env: {
        HOME: root,
        PATH: "/usr/bin:/bin",
        XDG_RUNTIME_DIR: root,
        DBUS_SESSION_BUS_ADDRESS: `unix:path=${root}/no-session-bus`,
        DBUS_SYSTEM_BUS_ADDRESS: `unix:path=${root}/no-system-bus`,
      },
    });
    const url = await consoleUrl(manager);
    const engine = process.env.MANAGER_BROWSER || "chromium";
    browser = await playwright[engine].launch({
      ...(engine === "chromium" ? {
        executablePath: process.env.CHROMIUM,
        chromiumSandbox: true,
      } : {}),
      env: { HOME: root, PATH: "/usr/bin:/bin", TMPDIR: "/proc/self/cwd" },
    });
    const page = await browser.newPage({
      viewport: { width: 360, height: 760 },
      ignoreHTTPSErrors: tls,
    });
    page.setDefaultTimeout(4000);
    const errors = [];
    page.on("pageerror", (error) => errors.push(error));
    await page.route("**/*", (route) =>
      [url, new URL(appUrl).origin, new URL(messagingUrl).origin].includes(
        new URL(route.request().url()).origin,
      )
        ? route.continue()
        : route.abort(),
    );
    await page.goto(url);
    const showMenu = async () => {
      const menu = page.getByRole("button", { name: "Menu", exact: true });
      if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false")
        await menu.click();
    };
    const showFilters = async () => {
      const toggle = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
      if (await toggle.isVisible() && await toggle.getAttribute("aria-expanded") === "false")
        await toggle.click();
    };
    const click = async (name) => {
      if (await page.locator("#navigation").getByText(name, { exact: true }).count()) await showMenu();
      await page.getByRole("button", { name, exact: true }).click();
    };
    await page.getByLabel("Access key").fill(key);
    await click("Sign in");
    await page
      .getByRole("heading", { name: "Overview", exact: true })
      .waitFor();
    await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    const content = page.locator("#content");
    const heading = (name) => page.getByRole("heading", { name, exact: true });
    const card = (id, scope) => {
      const cards = content.locator(".card").filter({ has: heading(id) });
      return scope
        ? cards.filter({ has: page.getByText(scope, { exact: true }) })
        : cards;
    };
    const noOverflow = async () =>
      assert(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth,
        ),
        "page must fit the narrow viewport",
      );
    const read = async (endpoint) => {
      const response = await page.request.get(`${url}/api/${endpoint}`, {
        headers: { Authorization: `Bearer ${key}` },
      });
      assert.equal(response.status(), 200);
      return response.json();
    };
    const loseWestPolicy = () =>
      fs.renameSync(
        path.join(root, "west.toml"),
        path.join(root, "west-offline.toml"),
      );
    function updateChat(state) {
      if (state === "offline") fs.unlinkSync(path.join(root, "east.toml"));
      else if (state === "removed") policy("east", east.filter((r) => r.id !== "chat"));
      else if (state === "missing") policy("east", east.map((r) => r.id === "chat"
        ? { ...r, path: path.join(missing, "chat-config.json") }
        : r));
      else policy("east", east);
    }
    await run({
      page,
      click,
      showMenu,
      showFilters,
      content,
      heading,
      card,
      noOverflow,
      read,
      loseWestPolicy,
      updateChat,
      fixtureRoot: root,
      messagingUrl,
      messagingKey,
      write,
      validatePolicy: (node) => execFileSync(bin, ["check-policy", node, path.join(root, node + ".toml")], { encoding: "utf8" }),
    });
    assert.deepEqual(errors, [], "uncaught page errors");
  } finally {
    try {
      if (browser) await browser.close();
    } finally {
      try {
        for (const child of [manager, ingress?.child, messaging].filter(Boolean)) await stop(child);
      } finally {
        await new Promise((resolve) => app.close(resolve));
        process.chdir(cwd);
        fs.rmSync(root, { recursive: true, force: true });
      }
    }
  }
}

test("first-run Agents offers setup without mislabeling filtered or unavailable inventory", async () => {
  await withFleet(async ({ page, click, showFilters, content, heading, noOverflow, fixtureRoot, write }) => {
    for (const width of [360, 1280]) {
      await page.setViewportSize({ width, height: 760 });
      await click("Overview");
      await heading("Manager is running. Add your first team tool.").waitFor();
      await click("Register Workboard");
      await heading("Setup").waitFor();
      assert.equal(await page.getByLabel("Machine registration").inputValue(), "existing");
      assert.equal(await page.getByLabel("Machine ID").inputValue(), "local");
      assert.equal(await page.locator('select[name="kind"]').inputValue(), "workboard");
      assert.equal(await page.getByLabel("Resource ID").inputValue(), "team-board");
      assert.equal(await page.getByLabel("Loopback TCP port").inputValue(), "7878");
      assert.equal(await page.getByLabel("Native web URL (optional)").inputValue(), "http://127.0.0.1:7878/");
      await click("Agents");
      const firstRun = heading("No agents registered yet");
      await firstRun.waitFor();
      await noOverflow();
      await click("Open setup guide");
      await heading("Setup").waitFor();
      assert.equal(await page.locator("#title").evaluate((title) => title === document.activeElement), true);
      await click("Agents");
      await click("Open Machines");
      await heading("local").waitFor();
      await page.getByRole("button", { name: "Add machine", exact: true }).waitFor();
      await click("Agents");
      await showFilters();
      const query = page.getByLabel("Search inventory");
      await query.fill("not-an-agent");
      await content.getByText("No matching agents reported.", { exact: true }).waitFor();
      assert.equal(await firstRun.count(), 0);
      await query.fill("");
      await firstRun.waitFor();
    }

    fs.unlinkSync(path.join(fixtureRoot, "local.toml"));
    await click("Refresh");
    await content.getByText("1 machine in scope is unavailable. Agent IDs on that machine are unknown.", { exact: true }).waitFor();
    assert.equal(await heading("No agents registered yet").count(), 0);

    write("local.toml", `id = "local"\n[[resource]]\nid = "first-agent"\nkind = "home"\npath = ${JSON.stringify(path.join(fixtureRoot, "present"))}\n`);
    await click("Refresh");
    await heading("first-agent").waitFor();
    assert.equal(await heading("No agents registered yet").count(), 0);
  }, { fresh: true });
});

test(
  "OpenClaw keeps roots, units and probes scoped to the reporting machine",
  { timeout: 30000 },
  async () => {
    await withFleet(
      async ({ page, click, showMenu, showFilters, content, heading, card, noOverflow }) => {
        await showMenu();
        assert.equal(
          await page
            .getByRole("button", { name: "OpenClaw", exact: true })
            .count(),
          1,
          "missing OpenClaw navigation",
        );
        await click("OpenClaw");
        assert.equal(
          await content
            .getByRole("heading", { name: "State roots", exact: true })
            .count(),
          2,
        );
        assert.match(
          await content.innerText(),
          /offline.*Inventory unavailable.*states unknown/i,
        );
        const east = await card("atlas", "east").innerText();
        assert.match(east, /Path present/);
        assert.match(east, /Unit unavailable/);
        assert.match(
          east,
          /Linked OpenClaw service: shared-openclaw · Unavailable/,
        );
        assert.match(east, /Multiple service links/);
        const direct = await card("direct-root").innerText();
        assert.match(direct, /Path present/);
        assert.match(direct, /Unit unavailable/);
        assert.doesNotMatch(
          direct,
          /No linked OpenClaw service|Multiple service links/,
        );
        assert(await heading("idle").isVisible());
        assert.match(
          await content.innerText(),
          /No OpenClaw entries reported on this machine/,
        );
        assert.match(
          await card("west-root").innerText(),
          /No linked OpenClaw service/,
        );
        const missing = await card("missing-root").innerText();
        assert.match(missing, /Path missing/);
        assert.match(missing, /No linked OpenClaw service/);
        assert.doesNotMatch(missing, /Linked OpenClaw service:/);
        assert.equal(
          await card("missing-root")
            .getByRole("button", { name: "Check" })
            .count(),
          0,
        );
        assert.match(
          await card("unavailable-root").innerText(),
          /Path unavailable/,
        );
        assert.match(
          await card("ghost", "east").innerText(),
          /Unit unavailable/,
        );
        assert.match(await card("open-probe").innerText(), /TCP open/);
        assert.match(await card("closed-probe").innerText(), /TCP unavailable/);
        assert.equal(await heading("generic-gateway").count(), 0);
        assert.equal(await heading("hermes-unit").count(), 0);
        await page.getByLabel("Search inventory").fill("atlas-sam-fixture-");
        assert.equal(await heading("atlas").count(), 1);
        assert.equal(await heading("shared-openclaw").count(), 1);
        await page.getByLabel("Search inventory").fill("");
        await showFilters();
        await page.getByLabel("Machine", { exact: true }).selectOption("west");
        assert.equal(await heading("atlas").count(), 0);
        assert.equal(await heading("west-root").count(), 1);
        assert.doesNotMatch(await content.innerText(), /offline.*unavailable/i);
        await noOverflow();
        await page.getByLabel("Machine", { exact: true }).selectOption("");
        await click("Hermes");
        await content.getByText("How Manager links services", { exact: true }).press("Enter");
        assert.match(
          await content.innerText(),
          /Only Hermes services \(kind="hermes"\) can link to profiles/,
        );
        assert.match(
          await card("hermes-root").innerText(),
          /Linked Hermes service: hermes-explicit · Unavailable/,
        );
        assert.equal(await heading("shared-openclaw").count(), 0);
        await click("Services");
        assert(
          await card("generic-gateway")
            .getByText("Gateway", { exact: true })
            .isVisible(),
        );
      },
    );
  },
);

test(
  "Inspect agent shows exact logical IDs across machines, independent of list filters",
  { timeout: 30000 },
  async () => {
    await withFleet(
      async ({
        page,
        click,
        showFilters,
        content,
        heading,
        card,
        noOverflow,
        read,
        loseWestPolicy,
      }) => {
        const machine = page.getByLabel("Machine", { exact: true });
        const product = page.getByLabel("Product", { exact: true });
        const query = page.getByLabel("Search inventory");
        await click("Agents");
        await showFilters();
        await machine.selectOption("east");
        await product.selectOption("openclaw");
        await query.fill("atlas");
        assert.equal(await heading("west-root").count(), 0);
        const inspect = page.getByRole("button", {
          name: "Inspect agent atlas",
          exact: true,
        });
        assert.equal(
          await inspect.count(),
          1,
          "missing exact-ID agent drilldown",
        );
        await inspect.click();
        assert.match(
          await page.locator("#scope").innerText(),
          /^All machines$/i,
        );
        assert(
          await heading("Agent: atlas").evaluate(
            (e) => e === document.activeElement,
          ),
        );
        assert.match(await content.innerText(), /exact logical ID/i);
        assert.match(
          await content.innerText(),
          /Inventory unavailable\s+offline.*unknown/i,
        );
        assert.equal(await machine.isVisible(), false);
        assert.equal(await product.isVisible(), false);
        assert.equal(await query.isVisible(), false);
        assert.deepEqual(
          (await content.locator(".card h3").allTextContents()).sort(),
          [
            "atlas",
            "chat",
            "home-atlas",
            "model-router",
            "shared-openclaw",
            "skills",
            "west-gateway",
            "west-root",
            "work",
          ],
        );
        assert.match(await card("atlas", "east").innerText(), /OpenClaw/);
        assert.match(await card("home-atlas").innerText(), /Agent Home/);
        assert.match(await card("west-root").innerText(), /west · atlas/);
        await noOverflow();

        await card("chat")
          .getByRole("button", { name: "Open Atlas Chat" })
          .click();
        await page
          .getByRole("dialog", { name: "Atlas Chat · east / chat" })
          .waitFor();
        await page
          .frameLocator('iframe[title="Atlas Chat"]')
          .getByText("Synthetic native application")
          .waitFor();
        await click("Close app");
        await card("atlas", "east")
          .getByRole("button", { name: "Check", exact: true })
          .click();
        await page
          .getByRole("dialog", { name: "Check east / atlas?" })
          .waitFor();
        await click("Cancel");
        assert.deepEqual(await read("history"), []);
        await card("atlas", "east")
          .getByRole("button", { name: "Check", exact: true })
          .click();
        await click("Confirm check");
        await page.getByText(/^east \/ atlas · check: passed/).waitFor();
        assert.deepEqual(
          (await read("history")).map(({ node, id, action, outcome }) => ({
            node,
            id,
            action,
            outcome,
          })),
          [{ node: "east", id: "atlas", action: "check", outcome: "passed" }],
        );
        assert.equal(
          await heading("west-root").count(),
          1,
          "refresh after action preserves inspection",
        );
        await click("Back to agents");
        await inspect.waitFor();
        assert.equal(await machine.inputValue(), "east");
        assert.equal(await product.inputValue(), "openclaw");
        assert.equal(await query.inputValue(), "atlas");
        assert(
          await inspect.evaluate((button) => button === document.activeElement),
        );
        await click("Clear filters");
        await page
          .getByRole("button", { name: "Inspect agent Atlas", exact: true })
          .click();
        assert.deepEqual(await content.locator(".card h3").allTextContents(), [
          "case-decoy",
        ]);
        loseWestPolicy();
        await click("Refresh");
        await content
          .getByText("No matching resources reported for this ID.")
          .waitFor();
        assert(await heading("Agent: Atlas").isVisible());
        assert.match(
          await content.innerText(),
          /Inventory unavailable\s+offline, west.*unknown|Inventory unavailable\s+west, offline.*unknown/i,
        );
        assert.equal(await heading("case-decoy").count(), 0);
        await click("Back to agents");
        await heading("Atlas").waitFor({ state: "hidden" });
        assert(
          await page
            .getByRole("heading", { name: "Agents", exact: true })
            .evaluate((b) => b === document.activeElement),
        );
        await inspect.click();
        await click("Services");
        await showFilters();
        assert(await machine.isVisible());
        await click("Agents");
        assert.equal(
          await page
            .getByRole("button", { name: "Back to agents", exact: true })
            .count(),
          0,
        );
      },
    );
  },
);

test(
  "Inventory triage pages across reporting hosts and keeps approved routes across Back and reload",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, showFilters, content, heading, noOverflow, read }) => {
      await page.setViewportSize({ width: 320, height: 740 });
      await content.getByText("1–36 of 87", { exact: true }).waitFor();
      assert.equal(await content.locator(".card").count(), 36);
      await page.getByRole("button", { name: "Next page" }).press("Enter");
      await content.getByText("37–72 of 87", { exact: true }).waitFor();
      assert.equal(await content.locator(".card").count(), 36);
      await noOverflow();
      await showFilters();
      const group = page.getByRole("combobox", { name: "Group" });
      const query = page.getByRole("searchbox");
      await group.selectOption("production");
      await page.getByRole("button", { name: "View unavailable machines" }).press("Enter");
      await content.getByRole("button", { name: "Inspect machine offline" }).press("Enter");
      await heading("Machine: offline").waitFor();
      assert.match(await content.innerText(), /Resource and service states unknown/);
      assert.doesNotMatch(page.url(), /offline|production|east/);
      await page.goBack();
      await showFilters();
      assert.equal(await group.inputValue(), "production");
      assert.equal(await page.getByRole("combobox", { name: "Inventory findings" }).inputValue(), "offline");
      await click("Clear filters");
      await click("Agents");
      await query.fill("atlas-test");
      await page.getByRole("button", { name: "Inspect agent atlas-test" }).press("Enter");
      await heading("Agent: atlas-test").waitFor();
      assert.doesNotMatch(page.url(), /atlas|token|ticket/);
      await page.goBack();
      assert.equal(await query.inputValue(), "atlas-test");
      assert.equal(await page.getByRole("button", { name: "Inspect agent atlas-test" }).evaluate(
        (button) => button === document.activeElement,
      ), true);
      await page.reload();
      await page.locator("#shell").waitFor({ state: "visible" });
      await heading("Agents").waitFor();
      assert.equal(await query.inputValue(), "");
      assert.deepEqual(await read("history"), []);
      await noOverflow();
    }, { scale: true });
  },
);

test(
  "Partial fetch failures preserve available views and policy removal differs from offline or missing",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, content, card, updateChat, read }) => {
      const refresh = async () => {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      };
      const open = () => page.getByRole("button", { name: "Open Atlas Chat", exact: true });
      const binding = () => card("Atlas Chat");
      await click("Applications");
      assert(await open().isVisible());
      updateChat("offline");
      await refresh();
      assert(await binding().getByText("Inventory unavailable", { exact: true }).isVisible());
      assert(await open().isVisible());
      updateChat("removed");
      await refresh();
      assert(await binding().getByText("Resource absent", { exact: true }).isVisible());
      assert.equal(await open().count(), 0);
      updateChat("offline");
      await refresh();
      assert(await binding().getByText("Resource absent at last report", { exact: true }).isVisible());
      assert.equal(await open().count(), 0);
      updateChat("missing");
      await refresh();
      assert(await binding().getByText("Resource reported", { exact: true }).isVisible());
      assert(await open().isVisible());
      await click("Overview");
      await page.getByRole("button", { name: /^Path findings/ }).press("Enter");
      assert(await card("chat").getByText("Path missing", { exact: true }).isVisible());
      await click("Clear filters");

      const unavailable = (route) => route.fulfill({ status: 503, body: "fixture unavailable" });
      await page.route("**/api/history", unavailable);
      await refresh();
      assert(await page.getByText("Unavailable: activity receipts. Refresh to check again.", { exact: true }).isVisible());
      await click("Applications");
      assert(await open().isVisible());
      await click("Activity");
      assert(await content.getByText("Activity receipts unavailable.", { exact: true }).isVisible());
      await page.unroute("**/api/history", unavailable);
      await page.route("**/api/fleet", unavailable);
      await refresh();
      await click("Applications");
      assert(await open().isVisible());
      await click("Overview");
      assert(await content.getByText("No current observations.", { exact: true }).isVisible());
      assert.equal(await content.getByRole("button", { name: "Check", exact: true }).count(), 0);
      await page.unroute("**/api/fleet", unavailable);
      await refresh();
      assert(await card("chat").isVisible());
      assert.deepEqual(await read("history"), []);

      await page.route("**/api/apps", (route) => route.fulfill({ status: 401 }));
      await refresh();
      await page.getByText("Access key not accepted.", { exact: true }).waitFor();
      assert.equal(await page.locator("#content").textContent(), "");
    });
  },
);

test(
  "Native recovery stays usable while inventory is pending and service status does not authorize a job",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, showFilters, content, card, read }) => {
      const observations = await read("fleet");
      const east = observations.find((m) => m.id === "east");
      const unit = east.resources.find((r) => r.id === "shared-openclaw");
      unit.service = {
        state: "active", sub: "running", pid: 1234, invocation: "f".repeat(32),
        uptime_seconds: 45, restarts: 0, unit_file_state: "enabled",
      };
      unit.actions = ["restart"];
      const syntheticReceipts = [
        {
          ticket: "00000000-0000-4000-8000-000000000001",
          time: 1730000000, node: "east", id: unit.id, revision: unit.revision,
          action: "restart", outcome: "unknown",
        },
      ];
      const writes = [];
      page.on("request", (request) => {
        if (request.method() === "POST") writes.push(request.url());
      });
      let unblock;
      const pending = new Promise((resolve) => { unblock = resolve; });
      await page.route("**/api/fleet", async (route) => {
        await pending;
        await route.fulfill({ json: observations });
      });
      await page.route("**/api/history", (route) => route.fulfill({ json: syntheticReceipts }));
      await click("Refresh");
      try {
        await click("Applications");
        assert(await page.getByRole("button", { name: "Open Atlas Chat", exact: true }).isVisible());
        assert(await page.getByText("Updating inventory…", { exact: true }).isVisible());
        await click("Activity");
        await showFilters();
        await page.getByRole("combobox", { name: "Outcome" }).selectOption("unknown");
        await content.getByText("Inspect the current target and owning application before retrying.", { exact: true }).waitFor();
        assert.match(page.url(), /view=activity.*outcome=unknown/);
      } finally {
        unblock();
      }
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      await page.getByText("Receipt", { exact: true }).press("Enter");
      await page.getByRole("link", { name: /^Atlas Chat · east \/ chat/ }).waitFor();
      assert(await content.getByText("Recovery links use current registrations.", { exact: true }).isVisible());
      await click("Inspect current target");
      await card("shared-openclaw").getByRole("button", { name: "Restart", exact: true }).press("Enter");
      const confirm = page.getByRole("dialog", { name: "Restart east / shared-openclaw?" });
      assert.match(await confirm.innerText(), /Registered agent IDs: atlas, other/);
      assert.match(await confirm.innerText(), /Inventory cannot establish active jobs/);
      const recovery = confirm.getByRole("link", { name: /^Atlas Chat · east \/ chat/ });
      assert.equal(await recovery.getAttribute("target"), "_blank");
      await click("Cancel");
      await confirm.waitFor({ state: "hidden" });
      await page.evaluate(() => {
        const now = Date.now();
        Date.now = () => now + 90_000;
      });
      await card("shared-openclaw").getByRole("button", { name: "Restart", exact: true }).press("Enter");
      assert.match(await page.locator("#notice").innerText(), /Refresh the inventory before acting/);
      assert.equal(await confirm.count(), 0);
      assert.deepEqual(writes, []);
      assert.deepEqual(await read("history"), []);
    });
  },
);

test(
  "Agent inventory naming reaches navigation, search, and setup",
  { timeout: 15000 },
  async () => {
    await withFleet(async ({ page, click, showMenu }) => {
      const oldTerm = /\bfleet\b/gi;
      const check = async () => {
        const visible = await page.locator("body").innerText();
        assert.doesNotMatch(visible.replaceAll("fleet.toml", ""), oldTerm);
        const labels = await page.locator("[aria-label]:visible").evaluateAll((elements) =>
          elements.map((e) => e.getAttribute("aria-label")).join("\n"),
        );
        assert.doesNotMatch(labels, oldTerm);
      };
      await showMenu();
      assert(await page.getByRole("navigation", { name: "Agent inventory" }).isVisible());
      assert(await page.getByRole("searchbox", { name: "Search inventory" }).isVisible());
      for (const view of ["Overview", "Hermes", "OpenClaw", "Agents", "Machines", "Services", "Applications", "Activity", "Setup"]) {
        await click(view);
        await check();
      }
    });
  },
);

test(
  "An open Activity receipt retains disclosure, scroll, and keyboard focus after inventory completes",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, content, read }) => {
      const inventory = await read("fleet");
      const removedChat = structuredClone(inventory);
      const east = removedChat.find((m) => m.id === "east");
      east.resources = east.resources.filter((r) => r.id !== "chat");
      const receipt = (n, id = "shared-openclaw") => ({
        ticket: `00000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
        time: 1730000000 + n, node: "east", id, revision: "a".repeat(64),
        action: "restart", outcome: "unknown",
      });
      const history = Array.from({ length: 12 }, (_, i) => receipt(12 - i));
      await page.route("**/api/history", (route) => route.fulfill({ json: history }));
      await click("Activity");
      const focused = (locator) => locator.evaluate((e) => e === document.activeElement);
      let watched;
      for (const [status, data] of [[200, inventory], [503, null], [200, removedChat]]) {
        let release;
        const wait = new Promise((resolve) => { release = resolve; });
        const pending = (route) => wait.then(() => status === 200
          ? route.fulfill({ json: data })
          : route.fulfill({ status, body: "fixture unavailable" }));
        await page.route("**/api/fleet", pending);
        try {
          await click("Refresh");
          await page.getByText("Updating inventory…", { exact: true }).waitFor();
          watched = content.locator("details").filter({ hasText: history[6].ticket });
          await watched.locator("summary").waitFor();
          if (!(await watched.evaluate((d) => d.open))) await watched.locator("summary").press("Enter");
          const inspect = watched.getByRole("button", { name: "Inspect current target" });
          await inspect.focus();
          await inspect.evaluate((e) => e.scrollIntoView({ block: "center" }));
          const offset = await inspect.evaluate((e) => e.getBoundingClientRect().top);
          release();
          await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
          assert(await watched.evaluate((d) => d.open));
          assert(await focused(inspect));
          const newOffset = await inspect.evaluate((e) => e.getBoundingClientRect().top);
          assert(Math.abs(newOffset - offset) <= 1, `Receipt shifted from ${offset} to ${newOffset}`);
          assert.equal(await watched.getByRole("link", { name: /^Atlas Chat ·/ }).count(), data === inventory ? 1 : 0);
        } finally {
          release();
          await page.unroute("**/api/fleet", pending);
        }
      }
      const other = content.locator("details").filter({ hasText: history[5].ticket }).locator("summary");
      let release;
      const wait = new Promise((resolve) => { release = resolve; });
      const completion = (route) => wait.then(() => route.fulfill({ json: inventory }));
      await page.route("**/api/fleet", completion);
      try {
        await click("Refresh");
        await page.getByText("Updating inventory…", { exact: true }).waitFor();
        await other.focus();
        release();
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
        assert(await focused(other));
        assert(await watched.evaluate((d) => d.open));
      } finally {
        release();
        await page.unroute("**/api/fleet", completion);
      }
      assert.deepEqual(await read("history"), []);
    });
  },
);

test(
  "Hermes manual setup and selected-machine discovery append to existing policies and read back names",
  { timeout: 40000 },
  async () => {
    await withFleet(async ({ page, click, content, read, noOverflow, fixtureRoot, write, validatePolicy }) => {
      const makeProfile = (dir, name) => {
        fs.mkdirSync(path.join(fixtureRoot, dir), { recursive: true });
        write(dir + "/config.yaml", "agent:\n  name: ForbiddenConfigName\n");
        write(dir + "/profile.yaml", "display_name: " + JSON.stringify(name) + "\n");
      };
      makeProfile("manual", "Private off-root label");
      makeProfile("east-hermes", "East Default");
      makeProfile("east-hermes/profiles/atlas", "Shared Ω Name");
      makeProfile("west-hermes/profiles/atlas", "Shared Ω Name");
      makeProfile("unapproved", "Never Discover Me");
      const policyPath = (id) => path.join(fixtureRoot, id + ".toml");
      const add = (id, fragment) => {
        const before = fs.readFileSync(policyPath(id), "utf8");
        fs.appendFileSync(policyPath(id), "\n\n" + fragment + "\n");
        assert(fs.readFileSync(policyPath(id), "utf8").startsWith(before));
        assert.match(validatePolicy(id), /Policy valid/);
      };
      const requests = [];
      page.on("request", (r) => requests.push([r.method(), new URL(r.url()).pathname]));
      const machine = page.getByRole("combobox", { name: "Machine", exact: true });
      const panel = page.getByRole("region", { name: "Hermes profile discovery" });
      const options = () => panel.getByRole("combobox", { name: "Discovered profile" });
      const refresh = async () => {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      };
      await click("Hermes");
      assert.deepEqual(requests.filter(([, endpoint]) => endpoint.startsWith("/api/hermes/")), []);
      await machine.selectOption("east");
      await panel.getByText("This machine has no approved discovery roots.", { exact: false }).waitFor();
      await click("Add profile manually");
      assert.equal(await page.getByLabel("Machine ID", { exact: true }).inputValue(), "east");
      await page.getByText("This helper supports display names and check-policy.", { exact: true }).waitFor();
      await page.getByLabel("Node policy file", { exact: true }).fill(policyPath("east"));
      await page.getByLabel("Resource ID", { exact: true }).fill("manual-profile");
      await page.getByLabel("Profile, Home or file (optional)", { exact: true }).fill(path.join(fixtureRoot, "manual"));
      await page.getByLabel("Display name (optional)", { exact: true }).fill("Reviewed Manual");
      await click("Build instructions");
      const manual = await page.locator("#plan pre").first().innerText();
      assert(!manual.startsWith('id = "east"'));
      assert.match(manual, /display_name = "Reviewed Manual"/);
      assert.match(await page.locator("#plan pre").last().innerText(), /check-policy east/);
      add("east", manual);
      await click("Hermes");
      await refresh();
      await content.getByText("Reviewed Manual", { exact: true }).waitFor();
      assert.equal(await content.getByText("Private off-root label", { exact: true }).count(), 0);

      for (const node of ["east", "west"]) {
        add(node, `[[hermes_root]]\nid = "user"\npath = ${JSON.stringify(path.join(fixtureRoot, node + "-hermes"))}`);
      }
      await refresh();
      await options().getByRole("option", { name: "East Default (default) · Discovered" }).waitFor({ state: "attached" });
      assert.deepEqual(requests.filter(([, endpoint]) => endpoint === "/api/hermes/west"), []);
      await panel.getByRole("searchbox", { name: "Search Hermes profiles" }).fill("Shared Ω");
      assert.equal(await options().getByRole("option").count(), 2);
      await options().selectOption("atlas");
      await panel.getByText("east / user / atlas", { exact: true }).waitFor();
      await panel.getByText("Review policy addition", { exact: true }).press("Enter");
      const addition = await panel.getByLabel("Policy addition", { exact: true }).inputValue();
      assert.match(addition, /id = "user.atlas"/);
      assert.match(addition, /east-hermes\/profiles\/atlas/);
      assert.doesNotMatch(addition, /unit|control|Never Discover Me|ForbiddenConfigName/);
      add("east", addition);
      await page.reload();
      await page.locator("#shell").waitFor({ state: "visible" });
      await machine.selectOption("east");
      await options().getByRole("option", { name: "Shared Ω Name (atlas) · Registered" }).waitFor({ state: "attached" });
      await options().selectOption("atlas");
      assert(await panel.getByText("Current policy resources: user.atlas.", { exact: true }).isVisible());
      await content.getByText("Shared Ω Name", { exact: true }).waitFor();
      const east = (await read("fleet")).find((m) => m.id === "east");
      const registered = east.resources.find((r) => r.id === "user.atlas");
      assert.deepEqual(registered.actions, []);
      assert(east.resources.some((r) => r.id === "chat"));
      await click("Applications");
      assert(await page.getByRole("button", { name: "Open Atlas Chat", exact: true }).isVisible());
      await click("Hermes");
      await machine.selectOption("west");
      await options().getByRole("option", { name: "Shared Ω Name (atlas) · Discovered" }).waitFor({ state: "attached" });
      await options().selectOption("atlas");
      assert(await panel.getByText("west / user / atlas", { exact: true }).isVisible());
      await machine.selectOption("east");
      await options().getByRole("option", { name: "Shared Ω Name (atlas) · Registered" }).waitFor({ state: "attached" });
      write("east-hermes/profiles/atlas/profile.yaml", "display_name: Brighter Atlas\n");
      await refresh();
      await options().getByRole("option", { name: "Brighter Atlas (atlas) · Registered" }).waitFor({ state: "attached" });
      fs.renameSync(path.join(fixtureRoot, "east-hermes/profiles/atlas"), path.join(fixtureRoot, "east-hermes/profiles/atlas-next"));
      await refresh();
      await options().getByRole("option", { name: "Brighter Atlas (atlas-next) · Discovered" }).waitFor({ state: "attached" });
      assert(await content.getByText("Path missing", { exact: true }).count() > 0);
      assert.deepEqual(requests.filter(([method]) => method === "POST"), []);
      assert.deepEqual(await read("history"), []);
      await page.setViewportSize({ width: 320, height: 740 });
      await noOverflow();
    });
  },
);

test(
  "Manual Hermes capability belongs to the current machine and setup alone performs no action",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, read }) => {
      const requests = [];
      page.on("request", (r) => requests.push([r.method(), new URL(r.url()).pathname]));
      let release, entered;
      const pending = new Promise((resolve) => { release = resolve; });
      const began = new Promise((resolve) => { entered = resolve; });
      await page.route("**/api/hermes/east", async (route) => {
        entered();
        await pending;
        await route.fulfill({ json: { node: "east", roots: [], labels: {} } });
      });
      await page.route("**/api/hermes/west", (route) => route.fulfill({ status: 503 }));
      try {
        await click("Setup");
        await page.getByLabel("Task").selectOption("hermes");
        await began;
        const node = page.getByLabel("Machine ID", { exact: true });
        const display = page.getByLabel("Display name (optional)", { exact: true });
        assert(await display.isDisabled());
        await node.fill("west");
        await page.getByText("This helper could not be confirmed.", { exact: false }).waitFor();
        const loaded = page.waitForResponse((r) => r.url().endsWith("/api/hermes/east"));
        release();
        await loaded;
        assert(await display.isDisabled());
        await page.getByLabel("Node policy file", { exact: true }).fill("/srv/node.toml");
        await page.getByLabel("Resource ID", { exact: true }).fill("atlas");
        await page.getByLabel("Profile, Home or file (optional)", { exact: true }).fill("/srv/hermes/profiles/atlas");
        await click("Build instructions");
        assert.doesNotMatch(await page.locator("#plan").innerText(), /display_name|check-policy/);
        assert.match(await page.locator("#plan").innerText(), /"op":"inventory","node":"west"/);
        await node.fill("east");
        await page.getByText("This helper supports display names and check-policy.", { exact: true }).waitFor();
        await display.fill("Atlas Display");
        await click("Build instructions");
        assert.match(await page.locator("#plan").innerText(), /display_name = "Atlas Display"/);
        await node.fill("west");
        await page.getByText("This helper could not be confirmed.", { exact: false }).waitFor();
        await click("Build instructions");
        assert.doesNotMatch(await page.locator("#plan").innerText(), /Atlas Display|display_name|check-policy/);
        assert(requests.every(([method]) => method === "GET"));
        assert.deepEqual(await read("history"), []);
      } finally {
        release();
      }
    });
  },
);

test(
  "Hermes profile inspection exposes only exact local unit grants and every affected profile before confirmation",
  { timeout: 35000 },
  async () => {
    await withFleet(async ({ page, click, content, card, noOverflow, read, fixtureRoot, validatePolicy }) => {
      const policy = path.join(fixtureRoot, "east.toml");
      const present = JSON.stringify(path.join(fixtureRoot, "present"));
      fs.appendFileSync(policy, [
        "", "", "[[resource]]", 'id = "constructor"', 'kind = "hermes"',
        `path = ${present}`, 'agents = ["ghost"]',
        "", "[[resource]]", 'id = "manual-second"', 'kind = "hermes"',
        `path = ${present}`, 'agents = ["ghost"]', 'display_name = "Shared Label"', "",
      ].join("\n"));
      assert.match(validatePolicy("east"), /Policy valid/);
      const native = await read("hermes/east");
      assert.equal(Object.hasOwn(native.labels, "constructor"), false);
      assert.equal(native.labels["manual-second"], "Shared Label");
      const report = await read("fleet");
      const east = report.find((m) => m.id === "east");
      const west = report.find((m) => m.id === "west");
      const shared = east.resources.find((r) => r.id === "hermes-unit");
      const second = east.resources.find((r) => r.id === "hermes-explicit");
      const profile = east.resources.find((r) => r.id === "hermes-root");
      shared.agents = ["ghost", "ghost", "unregistered-member"];
      shared.actions = ["restart"];
      shared.service = {
        state: "active", sub: "running", pid: 1234, invocation: "a".repeat(32),
        restarts: 0, unit_file_state: "enabled", uptime_seconds: 60,
      };
      const extra = (id, agents, presence = "present") => ({
        ...profile, id, agents, presence, service: null, actions: [],
      });
      east.resources.push(extra("same-name-no-link", ["Ghost"]));
      west.resources.push({ ...shared, id: "remote-decoy" }, extra("remote-profile", ["ghost"]));
      const names = { "hermes-root": "Shared Label", "manual-second": "Shared Label" };
      let release, arrived;
      const pending = new Promise((resolve) => { release = resolve; });
      const requested = new Promise((resolve) => { arrived = resolve; });
      let hold = false;
      let unavailable = false;
      await page.route("**/api/fleet", (route) => route.fulfill({ json: report }));
      await page.route("**/api/hermes/east", async (route) => {
        if (hold) {
          arrived();
          await pending;
        }
        if (unavailable) return route.fulfill({ status: 503 });
        await route.fulfill({ json: { node: "east", roots: [], labels: names } });
      });
      const writes = [];
      page.on("request", (r) => { if (r.method() === "POST") writes.push(r.url()); });
      try {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
        await click("Hermes");
        await page.getByRole("button", { name: "Inspect resource east / hermes-root", exact: true }).press("Enter");
        await content.getByRole("heading", { name: "Linked Hermes services", exact: true }).waitFor();
        const services = content.getByRole("region", { name: "Linked Hermes services" });
        await services.getByText("Multiple linked units.", { exact: false }).waitFor();
        assert(await card(shared.id).isVisible());
        assert(await card(second.id).isVisible());
        assert.equal(await card("generic-gateway").count(), 0);
        assert.equal(await card("remote-decoy").count(), 0);
        assert.equal(await card(second.id).getByRole("button", { name: "Restart" }).count(), 0);
        assert(await services.getByText("A running service does not establish", { exact: false }).isVisible());
        await card(profile.id).getByText("Shared Label", { exact: true }).waitFor();
        hold = true;
        await card(shared.id).getByRole("button", { name: "Restart", exact: true }).press("Enter");
        const dialog = page.getByRole("dialog", { name: "Restart east / hermes-unit?" });
        const confirm = dialog.getByRole("button", { name: "Confirm restart", exact: true });
        await requested;
        assert(await confirm.isDisabled());
        assert(await dialog.getByText("unregistered-member · No registered profile in inventory", { exact: true }).isVisible());
        release();
        await dialog.getByText("Shared Label · manual-second · Agent IDs: ghost", { exact: true }).waitFor();
        assert(await dialog.getByText("Shared Label · hermes-root · Agent IDs: ghost", { exact: true }).isVisible());
        assert.equal(await dialog.getByText("Shared Label · manual-second · Agent IDs: ghost", { exact: true }).count(), 1);
        assert(await dialog.getByText("constructor · Agent IDs: ghost", { exact: true }).isVisible());
        assert.doesNotMatch(await dialog.innerText(), /\[native code\]|function Object/);
        assert.doesNotMatch(await dialog.innerText(), /same-name-no-link|remote-profile|remote-decoy/);
        await page.waitForFunction(() => !document.querySelector("#go").disabled);
        await page.setViewportSize({ width: 320, height: 740 });
        await noOverflow();
        await click("Cancel");
        unavailable = true;
        await card(shared.id).getByRole("button", { name: "Restart", exact: true }).press("Enter");
        await dialog.getByText("Profile names unavailable. Review the exact registered IDs above.", { exact: true }).waitFor();
        assert(await dialog.getByText("manual-second · Agent IDs: ghost", { exact: true }).isVisible());
        assert(await dialog.getByText("constructor · Agent IDs: ghost", { exact: true }).isVisible());
        assert.doesNotMatch(await dialog.innerText(), /Shared Label|\[native code\]/);
        await noOverflow();
        await click("Cancel");
        unavailable = false;
        hold = true;
        let releaseLate, requestedLate;
        const late = new Promise((resolve) => { releaseLate = resolve; });
        const lateStarted = new Promise((resolve) => { requestedLate = resolve; });
        const lateRoute = async (route) => {
          requestedLate();
          await late;
          await route.fulfill({ json: { node: "east", roots: [], labels: { constructor: "Late Name" } } });
        };
        const ownerPath = "**/api/hermes/east";
        await page.route(ownerPath, lateRoute);
        try {
          await card(shared.id).getByRole("button", { name: "Restart", exact: true }).press("Enter");
          await lateStarted;
          await click("Cancel");
          await page.goBack();
          await content.getByRole("heading", { name: "Registered profiles and services" }).waitFor();
          await page.getByRole("button", { name: "Inspect resource west / remote-profile", exact: true }).press("Enter");
          const westTitle = content.getByRole("heading", { name: "Machine: west", exact: true });
          await westTitle.waitFor();
          const lateResponse = page.waitForResponse((response) => response.url().endsWith("/api/hermes/east"));
          releaseLate();
          await lateResponse;
          assert.equal(await dialog.count(), 0);
          assert(await westTitle.isVisible());
          assert.doesNotMatch(await content.innerText(), /Late Name/);
        } finally {
          releaseLate();
          await page.unroute(ownerPath, lateRoute);
        }
        assert.deepEqual(writes, []);
        assert.deepEqual(await read("history"), []);
        await page.goBack();
        await content.getByRole("heading", { name: "Registered profiles and services" }).waitFor();
        await page.getByRole("button", { name: "Inspect resource east / same-name-no-link", exact: true }).press("Enter");
        assert(await content.getByText("No registered same-machine Hermes unit links", { exact: false }).isVisible());
      } finally {
        release();
      }
    });
  },
);

test(
  "Hermes profile owner can stage a label change, clear it, and remove only its registration",
  { timeout: 45000 },
  async () => {
    await withFleet(async ({ page, click, content, fixtureRoot, write, read, noOverflow }) => {
      const source = path.join(fixtureRoot, "east.toml");
      const stage = source + ".staged";
      const original = fs.readFileSync(source, "utf8");
      const base = path.join(fixtureRoot, "owner-profile");
      fs.mkdirSync(base);
      write("owner-profile/config.yaml", "# confidential fixture marker");
      write("owner-profile/profile.yaml", "display_name: Native Owner Name\n");
      fs.appendFileSync(source, `\n\n# keep registration annotation\n[[resource]]\nid = "owner-profile"\nkind = "hermes"\npath = ${JSON.stringify(base)}\nagents = ["ghost"]\n[[hermes_root]]\nid = "review"\npath = ${JSON.stringify(base)}\n`);
      const apps = await read("apps");
      const labeledApps = (route) => route.fulfill({ json: [
        ...apps, { node: "east", resource: "owner-profile", name: "Owner application", url: "http://127.0.0.1:8/" },
      ] });
      await page.route("**/api/apps", labeledApps);
      const writes = [];
      page.on("request", (r) => { if (r.method() === "POST") writes.push(r.url()); });
      const refresh = async () => {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      };
      const owner = () => content.getByRole("heading", { name: "owner-profile", exact: true });
      const prepare = () => content.getByText("Prepare registration change", { exact: true });
      await click("Hermes");
      await refresh();
      await page.getByRole("button", { name: "Inspect resource east / owner-profile", exact: true }).press("Enter");
      await owner().waitFor();
      await prepare().press("Enter");
      assert(await content.getByText("Review these application bindings before removal: Owner application.", { exact: true }).isVisible());
      const command = () => content.locator(".profile-services:not(.launch-choices) pre").textContent();
      function activate(recipe) {
        const before = fs.readFileSync(source, "utf8");
        const env = { ...process.env, PATH: path.dirname(process.env.MANAGER_BIN) + ":" + process.env.PATH };
        const shell = (line) => execFileSync("/bin/sh", ["-c", line], { env, encoding: "utf8" });
        const selected = recipe
          .replace("/absolute/private/node.toml.staged", stage)
          .replace("/absolute/private/node.toml", source);
        const lines = selected.split("\n");
        const digest = shell(lines.slice(0, 4).join("\n")).match(/Source SHA-256: ([0-9a-f]{64})/)[1];
        assert.match(shell(lines.slice(0, 3).concat(lines[4].replace("SOURCE_SHA256", digest)).join("\n")), /Validated staged policy/);
        assert.equal(fs.readFileSync(source, "utf8"), before);
        fs.renameSync(stage, source);
        assert(fs.readFileSync(source, "utf8").startsWith(original));
        assert.equal(fs.readFileSync(path.join(base, "config.yaml"), "utf8"), "# confidential fixture marker");
      }
      const op = () => content.getByRole("combobox", { name: "Registration change", exact: true });
      const label = content.getByRole("textbox", { name: "New display name" });
      const expectedLabel = `- Owner's "Review" Ω`;
      await label.fill(expectedLabel);
      let release, requested;
      const pending = new Promise((resolve) => { release = resolve; });
      const asked = new Promise((resolve) => { requested = resolve; });
      const failingApps = async (route) => {
        requested();
        await pending;
        await route.fulfill({ status: 503 });
      };
      await page.route("**/api/apps", failingApps);
      try {
        await click("Refresh");
        await asked;
        assert(await label.isVisible());
        assert.equal(await label.inputValue(), expectedLabel);
        assert(await page.evaluate(() => {
          const input = document.querySelector('#content input[data-policy-field="name"]');
          if (!input || !input.getClientRects().length) return false;
          input.focus();
          input.setSelectionRange(2, 7);
          return document.activeElement === input && input.selectionStart === 2 && input.selectionEnd === 7;
        }));
        release();
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
        assert.equal(await label.inputValue(), expectedLabel);
        assert(await label.evaluate((input) => document.activeElement === input && input.selectionStart === 2 && input.selectionEnd === 7));
        assert(await content.getByText("Application bindings could not be checked.", { exact: false }).isVisible());
      } finally {
        release();
        await page.unroute("**/api/apps", failingApps);
      }
      await refresh();
      await content.getByText("Review these application bindings before removal: Owner application.", { exact: true }).waitFor();
      assert.equal(await label.inputValue(), expectedLabel);
      activate(await command());
      await refresh();
      await content.getByText(expectedLabel, { exact: true }).waitFor();

      await op().selectOption("clear");
      activate(await command());
      await refresh();
      await owner().waitFor();
      await content.getByText("Native Owner Name", { exact: true }).waitFor();
      assert.equal((await read("hermes/east")).labels["owner-profile"], "Native Owner Name");
      await op().selectOption("remove");
      await page.setViewportSize({ width: 320, height: 740 });
      await noOverflow();
      if (process.env.MANAGER_D2_SCREENSHOT)
        await content.locator(".profile-services:not(.launch-choices)").last().screenshot({ path: process.env.MANAGER_D2_SCREENSHOT });
      activate(await command());
      await refresh();
      assert(await content.getByText("This resource is absent from the current inventory.", { exact: true }).isVisible());
      const discovered = (await read("hermes/east")).roots.find((root) => root.id === "review").profiles[0];
      assert.equal(discovered.display_name, "Native Owner Name");
      assert.deepEqual(discovered.registered, []);
      assert.equal(discovered.can_register, true);
      assert((await read("fleet")).find((m) => m.id === "east").resources.some((r) => r.id === "hermes-unit"));
      assert.equal(await prepare().count(), 0);
      assert.deepEqual(writes, []);
      assert.deepEqual(await read("history"), []);
    });
  },
);

test(
  "Hermes registration removal uses the unfiltered owner count and drafts never travel across targets",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, content, fixtureRoot, write }) => {
      const profile = JSON.stringify(path.join(fixtureRoot, "present"));
      for (const machine of ["east", "west"]) {
        write(machine + ".toml", `id = "${machine}"\n[[resource]]\nid = "same"\nkind = "hermes"\npath = ${profile}\n`);
      }
      const refresh = async () => {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      };
      const inspect = async (machine) => {
        await page.getByRole("button", { name: `Inspect resource ${machine} / same`, exact: true }).press("Enter");
        await content.getByText("Prepare registration change", { exact: true }).press("Enter");
      };
      const remove = () => content.getByRole("option", { name: "Remove registration", exact: true });
      const name = () => content.getByRole("textbox", { name: "New display name", exact: true });
      await refresh();
      await click("Hermes");
      await inspect("east");
      assert(await remove().evaluate(option => option.disabled));
      assert(await content.getByText("This is the machine's only registered resource.", { exact: false }).isVisible());
      assert.doesNotMatch(await content.locator(".profile-services:not(.launch-choices) pre").textContent(), /--remove/);
      await name().fill("East private draft");
      await page.getByRole("button", { name: "Back to results", exact: true }).press("Enter");
      await inspect("west");
      assert.equal(await name().inputValue(), "");
      assert(await remove().evaluate(option => option.disabled));
      fs.appendFileSync(path.join(fixtureRoot, "west.toml"),
        `\n[[resource]]\nid="other-product"\nkind="home"\npath=${profile}\n`);
      await refresh();
      assert(await remove().evaluate(option => !option.disabled));
      await content.getByRole("combobox", { name: "Registration change", exact: true }).selectOption("remove");
      assert.match(await content.locator(".profile-services:not(.launch-choices) pre").textContent(), /stage-hermes-registration west "\$policy" same .*--remove/);
    });
  },
);

test(
  "Launch choices keep exact Messaging sign-in separate from owner terminal recipes",
  { timeout: 35000 },
  async () => {
    const messagingBin = process.env.MANAGER_MESSAGING_BIN || null;
    await withFleet(async ({ page, click, content, noOverflow, showFilters, fixtureRoot, messagingUrl, messagingKey, read }) => {
      const writes = [];
      page.on("request", (request) => { if (request.method() === "POST") writes.push(request.url()); });
      const region = () => content.getByRole("region", { name: "Launch choices", exact: true });
      const choice = (name) => region().getByText(name, { exact: true });
      await page.setViewportSize({ width: 320, height: 740 });
      await click("Setup");
      await page.getByLabel("Task").selectOption("launch");
      assert(await content.getByRole("heading", { name: "Native terminal" }).isVisible());
      assert(await content.getByRole("heading", { name: "Direct chat" }).isVisible());
      assert(await content.getByRole("heading", { name: "Home-managed profile" }).isVisible());
      await click("View Messaging services");
      await page.getByRole("button", { name: "Inspect resource east / chat", exact: true }).press("Enter");
      assert(await region().getByText("east / chat", { exact: true }).isVisible());
      await choice("Direct chat").press("Enter");
      if (messagingKey) {
        const popupReady = page.waitForEvent("popup");
        await region().getByRole("link", { name: /^Open Atlas Chat/ }).press("Enter");
        const popup = await popupReady;
        assert.equal(new URL(popup.url()).origin, new URL(messagingUrl).origin);
        assert.notEqual(new URL(page.url()).origin, new URL(messagingUrl).origin);
        await popup.getByLabel("Workspace access key", { exact: true }).waitFor();
        assert(await popup.getByRole("heading", { name: "Sign in", exact: true }).isVisible());
        // The HTTP fixture can verify navigation and login presentation. Some engines
        // correctly reject the owner's Secure session cookie over loopback HTTP.
        if (new URL(messagingUrl).protocol === "https:") {
          // Set the viewport on the loaded login page. The sign-in redirect
          // replaces its execution context before the authenticated page renders.
          await popup.setViewportSize({ width: 320, height: 740 });
          await popup.getByLabel("Workspace access key", { exact: true }).fill(messagingKey);
          const signed = popup.waitForResponse((response) =>
            new URL(response.url()).pathname === "/login" && response.request().method() === "POST");
          await popup.getByRole("button", { name: "Sign in", exact: true }).click();
          assert.equal((await signed).status(), 303);
          const agents = popup.getByRole("button", { name: "Agents", exact: true });
          const research = popup.getByRole("button", { name: "research", exact: true });
          try {
            await agents.or(research).first().waitFor({ timeout: 6500 });
          } catch (error) {
            error.message += ` (Messaging path: ${new URL(popup.url()).pathname}, title: ${await popup.title()})`;
            throw error;
          }
          if (!(await research.isVisible())) await agents.click();
          await research.waitFor();
          assert.deepEqual(await popup.evaluate(() => [innerWidth, innerHeight]), [320, 740]);
          await popup.getByRole("button", { name: "build", exact: true }).press("Enter");
          await popup.locator("#detail-heading").getByText("build", { exact: true }).waitFor();
          const chat = await popup.request.get(messagingUrl + "api/agents/build/chat");
          assert.equal(chat.status(), 200);
          assert.equal((await chat.json()).id, null);
          const cookies = (await popup.context().cookies(messagingUrl))
            .map(({ secure, httpOnly, sameSite }) => ({ secure, httpOnly, sameSite }));
          assert(cookies.some((cookie) =>
            cookie.secure && cookie.httpOnly && cookie.sameSite === "Strict"));
          assert(!fs.existsSync(path.join(fixtureRoot, "backend-invoked")));
        }
        await popup.close();
        // The opener is the only live page after closing the separate Workspace tab.
        // Avoid the browser driver's platform-specific window activation RPC.
        assert.deepEqual(page.context().pages(), [page]);
        assert(await region().getByText("east / chat", { exact: true }).isVisible());
        assert(await region().getByText("Direct chat", { exact: true }).evaluate((summary) => summary.parentElement.open));
      } else {
        assert(await region().getByRole("link", { name: /^Open Atlas Chat/ }).isVisible());
      }
      await choice("Native terminal").press("Enter");
      assert(await region().getByText("soulsteads run-native CLIENT", { exact: true }).isVisible());
      await choice("Home-managed profile").press("Enter");
      assert(await region().getByText('soulsteads run "$home" --dry-run', { exact: true }).isVisible());
      await noOverflow();
      await click("Services");
      await page.getByRole("button", { name: "Inspect resource east / atlas-similar", exact: true }).press("Enter");
      await choice("Direct chat").press("Enter");
      assert(await region().getByText("No application is bound to this Messaging resource.", { exact: true }).isVisible());
      assert.equal(await region().getByText("Open Atlas Chat", { exact: false }).count(), 0);

      await click("Hermes");
      await showFilters();
      await page.getByRole("combobox", { name: "Machine", exact: true }).selectOption("east");
      const profileInspect = page.getByRole("button", { name: "Inspect resource east / hermes-root", exact: true });
      await profileInspect.click();
      await region().getByText("east / hermes-root", { exact: true }).waitFor();
      await choice("Native terminal").press("Enter");
      assert(await region().getByText("hermes profile list", { exact: true }).isVisible());
      assert.equal(await region().getByText(/hermes --profile/).count(), 0);
      await choice("Direct chat").press("Enter");
      assert(await region().getByText(/does not identify a Messaging session/).isVisible());
      assert.equal(await region().getByText("Open Atlas Chat", { exact: false }).count(), 0);
      await choice("Home-managed profile").press("Enter");
      assert(await region().getByText("soulsteads run-hermes --help", { exact: true }).isVisible());
      await noOverflow();
      assert.deepEqual(writes, []);
      assert.deepEqual(await read("history"), []);
    }, { messagingBin });
  },
);

test(
  "Same-target launch disclosures retain keyboard focus and revoke stale app links",
  { timeout: 30000 },
  async () => {
    await withFleet(async ({ page, click, content, read, noOverflow }) => {
      await page.setViewportSize({ width: 320, height: 740 });
      await click("Overview");
      await page.getByRole("button", { name: "Inspect resource east / chat", exact: true }).press("Enter");
      const section = content.getByRole("region", { name: "Launch choices", exact: true });
      const direct = section.getByText("Direct chat", { exact: true });
      const native = section.getByText("Native terminal", { exact: true });
      const link = section.getByRole("link", { name: /^Open Atlas Chat/ });
      let release, called;
      const pending = new Promise((resolve) => { release = resolve; });
      const sent = new Promise((resolve) => { called = resolve; });
      const fail = async (route) => {
        called();
        await pending;
        await route.fulfill({ status: 503 });
      };
      const endpoint = "**/api/apps";
      const refresh = async () => {
        await click("Refresh");
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      };
      await page.route(endpoint, fail);
      try {
        await click("Refresh");
        await sent;
        await direct.press("Enter");
        await section.getByText("Checking current application bindings…", { exact: true }).waitFor();
        assert.equal(await link.count(), 0);
        await native.press("Enter");
        release();
        await section.getByText("Application bindings unavailable. Refresh before choosing a chat.", { exact: true }).waitFor();
        assert(await direct.evaluate((summary) => summary.parentElement.open));
        assert(await native.evaluate((summary) => summary.parentElement.open && summary === document.activeElement));
        assert.equal(await link.count(), 0);
      } finally {
        release();
        await page.unroute(endpoint, fail);
      }
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      await refresh();
      await link.waitFor();
      // Preserve an exact link focus on successful readback, then revoke it
      // after focusing during an independent inventory response.
      await link.focus();
      const binding = await read("apps");
      let releaseFleet, observeFleet;
      const request = new Promise((resolve) => { observeFleet = resolve; });
      const held = new Promise((resolve) => { releaseFleet = resolve; });
      const fleetEndpoint = "**/api/fleet";
      const holdFleet = async (route) => {
        observeFleet();
        await held;
        await route.continue();
      };
      await page.route(fleetEndpoint, holdFleet);
      await page.route(endpoint, (route) => route.fulfill({ json: binding }));
      try {
        await click("Refresh");
        await request;
        await link.focus();
        releaseFleet();
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
        assert(await link.evaluate((node) => node === document.activeElement));
      } finally {
        releaseFleet();
        await page.unroute(fleetEndpoint, holdFleet);
        await page.unroute(endpoint);
      }
      await page.route(endpoint, (route) => route.fulfill({ json: [] }));
      await link.focus();
      await page.evaluate(() => document.querySelector("#refresh").click());
      await section.getByText("No application is bound to this Messaging resource.", { exact: true }).waitFor();
      assert.equal(await link.count(), 0);
      // Fleet and history can still replace the summary after the apps reply.
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      assert(await direct.evaluate((summary) => summary.parentElement.open && summary === document.activeElement));
      assert(await native.evaluate((summary) => summary.parentElement.open));
      await noOverflow();
      assert.deepEqual(await read("history"), []);
    });
  },
);

test("agent chat links use current exact bindings and explicit Workspace IDs", { timeout: 45000 }, async () => {
  const messagingBin = process.env.MANAGER_MESSAGING_BIN || null;
  await withFleet(async ({ page, click, card, content, noOverflow, messagingUrl, messagingKey, fixtureRoot, updateChat }) => {
    const workspace = { node: "east", resource: "chat", name: "Atlas Chat", url: messagingUrl,
      embed: false, chat_agents: { atlas: "build" } };
    const refresh = async () => {
      await click("Refresh");
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    };
    await refresh();
    await click("Agents");
    const shortcut = card("atlas").getByRole("link", { name: /^Open chat for atlas / });
    assert.equal(await shortcut.count(), 1);
    assert.equal(await shortcut.getAttribute("href"), messagingUrl + "#agent-build");
    assert.equal(await shortcut.getAttribute("rel"), "noopener noreferrer");
    assert.equal(await shortcut.getAttribute("target"), "_blank");
    assert.equal(await card("Atlas").getByRole("link").count(), 0);
    await noOverflow();
    if (messagingKey) {
      const ready = page.waitForEvent("popup");
      await shortcut.click();
      const popup = await ready;
      await popup.getByLabel("Workspace access key").fill(messagingKey);
      assert.equal(new URL(popup.url()).hash, "#agent-build");
      await popup.getByRole("button", { name: "Sign in", exact: true }).click();
      await popup.locator("#detail-heading").getByText("build", { exact: true }).waitFor();
      assert.equal(await popup.evaluate(() => window.opener), null);
      assert(!fs.existsSync(path.join(fixtureRoot, "backend-invoked")));
      await popup.close();
    }
    const bindings = [workspace, { ...workspace, resource: "model-router" }, { ...workspace, node: "west" },
      { ...workspace, name: "Second", url: "https://second.invalid/", chat_agents: {} }];
    await page.route("**/api/apps", route => route.fulfill({ json: bindings }));
    await refresh();
    assert.equal(await card("atlas").getByRole("link").count(), 2);
    await card("atlas").getByText(/Open chat · Atlas Chat/).waitFor();
    await card("atlas").getByText(/Open Workspace · Second/).waitFor();
    await noOverflow();
    await page.getByRole("button", { name: "Inspect agent atlas", exact: true }).click();
    await content.getByRole("link", { name: /^Open chat for atlas / }).waitFor();
    updateChat("removed");
    await refresh();
    assert.equal(await content.getByRole("link", { name: /^Open (chat|Workspace) for atlas / }).count(), 0);
  }, { messagingBin, chatShortcut: true });
});

test("linked app widgets use reported targets and load a frame only on request", { timeout: 35000 }, async () => {
  await withFleet(async ({ page, click, card, messagingUrl, noOverflow, loseWestPolicy }) => {
    const bindings = [
      { node: "west", resource: "work", name: "My board", url: "https://board.example/", embed: false },
      { node: "east", resource: "model-router", name: "Metrics", url: messagingUrl, embed: true },
      { node: "west", resource: "model-router", name: "Wrong machine", url: messagingUrl, embed: false },
    ];
    let requests = 0;
    page.on("request", request => {
      if ([messagingUrl, "https://board.example/"].includes(request.url())) requests++;
    });
    await page.route("**/api/apps", route => route.fulfill({ json: bindings }));
    const refresh = async () => {
      await click("Refresh");
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    };
    await refresh();
    await click("Agents");
    await card("atlas").getByRole("button", { name: "Apps (2)" }).click();
    const widgets = page.getByRole("region", { name: "Linked applications" });
    assert.equal(await widgets.getByRole("article").count(), 2);
    assert.equal(await widgets.getByText("Wrong machine").count(), 0);
    const board = widgets.getByRole("link", { name: "Open My board ↗" });
    assert.equal(await board.getAttribute("href"), "https://board.example/");
    assert.equal(await board.getAttribute("rel"), "noopener noreferrer");
    await widgets.getByText("TCP open").first().waitFor();
    assert.equal(requests, 0);
    await noOverflow();
    await widgets.getByRole("button", { name: "View in Manager · Metrics" }).click();
    const frame = page.locator("#frame iframe");
    await page.frameLocator("#frame iframe").getByText("Synthetic native application").waitFor();
    assert.equal(requests, 1);
    assert.equal(await frame.getAttribute("referrerpolicy"), "no-referrer");
    assert.equal(await frame.getAttribute("sandbox"), "allow-scripts allow-same-origin allow-forms allow-downloads");
    assert.equal(await page.locator("#external").getAttribute("href"), messagingUrl);
    await click("Close app");
    await frame.waitFor({ state: "detached" });
    loseWestPolicy();
    await refresh();
    assert.equal(await widgets.getByRole("article").count(), 1);
    assert.equal(await board.count(), 0);
    assert.equal(requests, 1);
  });
});
