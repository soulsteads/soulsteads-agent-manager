"use strict";

// Driven by ssh_fleet.py in its disposable loopback-only namespace.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const { createHash, randomUUID } = require("node:crypto");
const path = require("node:path");
const playwright = require("playwright");

async function main() {
  const [, , root, origin] = process.argv;
  const remote = "fixture-remote";
  const local = "fixture-local";
  const engine = process.env.MANAGER_BROWSER;
  const browser = await playwright[engine].launch(engine === "chromium" ? {
    chromiumSandbox: true,
    executablePath: process.env.CHROMIUM,
  } : {});
  const file = (name) => path.join(root, name);
  const write = (name, value) => fs.writeFileSync(file(name), value, { mode: 0o600 });
  const policy = (id) => file(id === remote ? "remote.toml" : "local.toml");
  const verifyPolicy = (id) => {
    assert.match(execFileSync(process.env.MANAGER_BIN, ["check-policy", id, policy(id)], {
      encoding: "utf8",
    }), /Policy valid/);
  };
  const append = (id, stanza) => {
    const before = fs.readFileSync(policy(id), "utf8");
    fs.appendFileSync(policy(id), "\n\n" + stanza + "\n");
    assert(fs.readFileSync(policy(id), "utf8").startsWith(before));
    verifyPolicy(id);
  };
  const make = (dir, name) => {
    fs.mkdirSync(file(dir), { recursive: true });
    write(dir + "/config.yaml", "agent:\n  name: Private Configuration Decoy\n");
    write(dir + "/profile.yaml", "display_name: " + JSON.stringify(name) + "\n");
  };
  try {
    make("local-hermes", "Local Default");
    make("local-hermes/profiles/atlas", "Shared Ω Name");
    make("remote-hermes", "Remote Default");
    make("remote-hermes/profiles/atlas", "Shared Ω Name");
    make("unapproved/profiles/rogue", "Never Discovered");
    append(local, `[[hermes_root]]\nid = "user"\npath = ${JSON.stringify(file("local-hermes"))}`);

    const page = await browser.newPage({
      viewport: { width: 320, height: 740 },
      hasTouch: ["webkit", "chromium"].includes(engine),
    });
    const errors = [];
    const writes = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("request", (r) => { if (r.method() === "POST" && new URL(r.url()).pathname !== "/api/owner/legacy-login") writes.push(r.url()); });
    const button = (name) => page.getByRole("button", { name, exact: true });
    async function openHermes() {
      const menu = button("Menu");
      if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false")
        await menu.press("Enter");
      await button("Hermes").press("Enter");
    }
    const panel = page.getByRole("region", { name: "Hermes profile discovery" });
    const machine = page.getByRole("combobox", { name: "Machine", exact: true });
    const choose = () => panel.getByRole("combobox", { name: "Discovered profile", exact: true });
    const option = (name) => choose().getByRole("option", { name, exact: true });
    async function signIn() {
      await page.getByLabel("Access key").fill(fs.readFileSync(file("key"), "utf8"));
      await button("Sign in").press("Enter");
      await page.locator("#shell").waitFor({ state: "visible" });
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    }
    async function refresh() {
      await button("Refresh").press("Enter");
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
    }
    await page.goto(origin);
    await signIn();
    await openHermes();
    await machine.selectOption(remote);
    await panel.getByText("This machine has no approved discovery roots.", { exact: false }).waitFor();
    assert(await button("Add profile manually").isVisible());
    const manual = async (id, profilePath) => {
      await button("Add profile manually").press("Enter");
      await page.getByLabel("Node policy file", { exact: true }).fill(policy(remote));
      await page.getByLabel("Resource ID", { exact: true }).fill(id);
      await page.getByLabel("Profile, Home or file (optional)", { exact: true }).fill(profilePath);
    };
    const label = () => page.getByLabel("Display name (optional)", { exact: true });
    function stageAndActivate(snippet, command) {
      const active = fs.readFileSync(policy(remote), "utf8");
      const staged = policy(remote) + ".staged";
      fs.writeFileSync(staged, active + "\n\n" + snippet + "\n", { mode: 0o600 });
      const output = execFileSync("/bin/sh", ["-c", command], {
        env: { ...process.env, PATH: path.dirname(process.env.MANAGER_BIN) + ":" + process.env.PATH },
        encoding: "utf8",
      });
      assert.equal(fs.readFileSync(policy(remote), "utf8"), active);
      fs.renameSync(staged, policy(remote));
      return output;
    }
    make("manual-remote", "Off-root native name");
    await manual("manual-current", file("manual-remote"));
    await page.getByText("This helper supports display names and check-policy.", { exact: true }).waitFor();
    await label().fill("Explicit SSH Label");
    await button("Build instructions").press("Enter");
    const blocks = () => page.locator("#plan pre");
    const stagedCommand = await blocks().last().innerText();
    assert.match(stagedCommand, /check-policy fixture-remote.*\.staged/);
    assert.match(stageAndActivate(await blocks().first().innerText(), stagedCommand), /Policy valid/);
    await openHermes();
    await machine.selectOption(remote);
    await refresh();
    await page.locator("#content").getByText("Explicit SSH Label", { exact: true }).waitFor();

    const unconfigured = fs.readFileSync(policy(remote), "utf8");
    append(remote, `[[hermes_root]]\nid = "user"\npath = ${JSON.stringify(file("remote-hermes"))}`);
    await refresh();
    await option("Remote Default (default) · Discovered").waitFor({ state: "attached" });
    await option("Shared Ω Name (atlas) · Discovered").waitFor({ state: "attached" });
    assert.equal(await choose().getByRole("option").count(), 3);
    const key = fs.readFileSync(file("key"), "utf8");
    const catalog = origin + "/api/hermes/fixture-remote";
    assert.equal((await page.request.get(catalog)).status(), 401);
    const headers = { Authorization: "Bearer " + key };
    assert.equal((await page.request.get(origin + "/api/hermes/absent", { headers })).status(), 404);
    const catalogBody = await (await page.request.get(catalog, { headers })).text();
    assert.doesNotMatch(catalogBody, /\/mnt\/fixture|draft|Never Discovered|Private Configuration Decoy/);
    await choose().selectOption("atlas");
    assert(await panel.getByText("fixture-remote / user / atlas", { exact: true }).isVisible());
    const review = panel.getByText("Review policy addition", { exact: true });
    const reviewApi = "**/api/hermes/fixture-remote/user/atlas";
    const failedPreview = (route) => route.fulfill({ status: 503, body: "fixture unavailable" });
    await page.route(reviewApi, failedPreview);
    if (engine === "webkit") await review.tap();
    else await review.press("Enter");
    await panel.getByText("The policy addition is unavailable.", { exact: false }).waitFor();
    await review.press("Enter");
    await page.unroute(reviewApi, failedPreview);
    await review.press("Enter");
    const draft = await panel.getByLabel("Policy addition").inputValue();
    assert.match(draft, /remote-hermes\/profiles\/atlas/);
    assert.doesNotMatch(draft, /local-hermes|unit|control|Private Configuration Decoy/);
    append(remote, draft);
    await review.press("Enter");
    await panel.getByLabel("Policy addition").waitFor({ state: "detached" });
    await review.press("Enter");
    await panel.getByText("This profile no longer has an available addition.", { exact: false }).waitFor();
    assert.equal(await panel.getByLabel("Policy addition").count(), 0);
    await page.reload();
    await page.locator("#shell").waitFor({ state: "visible" });
    await machine.selectOption(remote);
    await option("Shared Ω Name (atlas) · Registered").waitFor({ state: "attached" });
    await choose().selectOption("atlas");
    assert(await panel.getByText("Current policy resources: user.atlas.", { exact: true }).isVisible());
    await page.locator("#content").getByText("Shared Ω Name", { exact: true }).waitFor();
    append(remote, [
      "[[resource]]", 'id = "hermes-observed-gateway"', 'kind = "hermes"',
      'unit = "fixture-hermes-gateway.service"', 'agents = ["fixture-remote.user.atlas"]',
    ].join("\n"));
    await refresh();
    await option("Shared Ω Name (atlas) · Registered").waitFor({ state: "attached" });
    await choose().selectOption("atlas");
    await panel.getByRole("button", { name: "Inspect resource fixture-remote / user.atlas", exact: true }).press("Enter");
    const linked = page.getByRole("region", { name: "Linked Hermes services", exact: true });
    await linked.getByRole("heading", { name: "hermes-observed-gateway", exact: true }).waitFor();
    assert(await linked.getByText("Unit unavailable", { exact: true }).isVisible());
    assert.equal(await linked.getByRole("button", { name: "Restart", exact: true }).count(), 0);
    const choices = page.getByRole("region", { name: "Launch choices", exact: true });
    await choices.getByText("Native terminal", { exact: true }).press("Enter");
    await choices.getByText("Approved root ID: user · Canonical profile: atlas", { exact: true }).waitFor();
    const nativeCommands = choices.locator("[data-native-hermes] pre");
    assert.equal(await nativeCommands.count(), 2);
    const recipes = [await nativeCommands.nth(0).textContent(), await nativeCommands.nth(1).textContent()];
    assert.deepEqual(recipes, [
      "HERMES_HOME='/absolute/hermes-parent' hermes --profile atlas profile",
      "HERMES_HOME='/absolute/hermes-parent' hermes --profile atlas chat",
    ]);
    assert(!recipes.some((line) => line.includes("/mnt/fixture") || line.includes("Shared Ω")));
    await choices.getByText("Direct chat", { exact: true }).press("Enter");
    assert(await choices.getByText(/does not identify a Messaging session/).isVisible());
    await choices.getByText("Home-managed profile", { exact: true }).press("Enter");
    assert(await choices.getByText("soulsteads run-hermes --help", { exact: true }).isVisible());
    await choices.getByText("Home-managed profile", { exact: true }).press("Enter");
    await choices.getByText("Direct chat", { exact: true }).press("Enter");
    await choices.getByText("Native terminal", { exact: true }).press("Enter");
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
    const prepare = () => page.getByText("Prepare registration change", { exact: true });
    const operation = () => page.getByRole("combobox", { name: "Registration change", exact: true });
    const remoteRoot = file("remote-hermes/profiles/atlas");
    const nativeLabel = fs.readFileSync(path.join(remoteRoot, "profile.yaml"), "utf8");
    const unchangedLocal = fs.readFileSync(policy(local), "utf8");
    function installOwnerEdit(recipe) {
      const active = fs.readFileSync(policy(remote), "utf8");
      const staged = policy(remote) + ".staged";
      const selected = recipe
        .replace("/absolute/private/node.toml.staged", staged)
        .replace("/absolute/private/node.toml", policy(remote));
      const lines = selected.split("\n");
      const shell = (script) => execFileSync("/bin/sh", ["-c", script], {
        env: { ...process.env, PATH: path.dirname(process.env.MANAGER_BIN) + ":" + process.env.PATH },
        encoding: "utf8",
      });
      const digest = shell(lines.slice(0, 4).join("\n")).match(/Source SHA-256: ([0-9a-f]{64})/)[1];
      assert.match(shell(lines.slice(0, 3).concat(lines[4].replace("SOURCE_SHA256", digest)).join("\n")), /Validated staged policy/);
      assert.equal(fs.readFileSync(policy(remote), "utf8"), active);
      fs.renameSync(staged, policy(remote));
      assert.equal(fs.readFileSync(policy(local), "utf8"), unchangedLocal);
      assert.equal(fs.readFileSync(path.join(remoteRoot, "profile.yaml"), "utf8"), nativeLabel);
    }
    const recipe = () => page.locator(".profile-services:not(.launch-choices) pre").textContent();
    await prepare().press("Enter");
    assert(await page.getByText("Run these commands in an authorized admin terminal on the selected SSH machine.", { exact: true }).isVisible());
    await page.getByRole("textbox", { name: "New display name" }).fill("Reviewed Remote Ω");
    installOwnerEdit(await recipe());
    await refresh();
    await page.locator("#content").getByText("Reviewed Remote Ω", { exact: true }).waitFor();
    await operation().selectOption("clear");
    installOwnerEdit(await recipe());
    await refresh();
    await page.locator("#content").getByText("Shared Ω Name", { exact: true }).waitFor();
    await operation().selectOption("remove");
    installOwnerEdit(await recipe());
    await refresh();
    await page.getByText("This resource is absent from the current inventory.", { exact: true }).waitFor();
    const afterRemoval = await (await page.request.get(origin + "/api/fleet", { headers })).json();
    const remoteAfterRemoval = afterRemoval.find((row) => row.id === remote);
    const preservedGateway = remoteAfterRemoval.resources.find((row) => row.id === "hermes-observed-gateway");
    assert.deepEqual(preservedGateway.agents, ["fixture-remote.user.atlas"]);
    assert.deepEqual(preservedGateway.actions, []);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
    await page.getByRole("button", { name: "Back to results", exact: true }).press("Enter");
    await option("Shared Ω Name (atlas) · Discovered").waitFor({ state: "attached" });
    append(remote, draft);
    await refresh();
    await option("Shared Ω Name (atlas) · Registered").waitFor({ state: "attached" });

    await machine.selectOption(local);
    await option("Local Default (default) · Discovered").waitFor({ state: "attached" });
    await option("Shared Ω Name (atlas) · Discovered").waitFor({ state: "attached" });
    let release, start;
    const wait = new Promise((resolve) => { release = resolve; });
    const started = new Promise((resolve) => { start = resolve; });
    const delayed = async (route) => {
      try {
        const response = await route.fetch();
        start();
        await wait;
        await route.fulfill({ response });
      } catch (error) {
        start();
        if (!page.isClosed()) throw error;
      }
    };
    await page.route("**/api/hermes/fixture-remote", delayed);
    try {
      await machine.selectOption(remote);
      await started;
      await machine.selectOption(local);
      await option("Local Default (default) · Discovered").waitFor({ state: "attached" });
      const response = page.waitForResponse((r) => r.url().endsWith("/api/hermes/fixture-remote"));
      release();
      await response;
      assert.equal(await option("Remote Default (default) · Discovered").count(), 0);
    } finally {
      release();
      await page.unroute("**/api/hermes/fixture-remote", delayed);
    }
    await machine.selectOption(remote);
    await option("Shared Ω Name (atlas) · Registered").waitFor({ state: "attached" });
    write("remote-hermes/profiles/atlas/profile.yaml", "display_name: Renamed Remotely\n");
    await refresh();
    await option("Renamed Remotely (atlas) · Registered").waitFor({ state: "attached" });
    fs.renameSync(file("remote-hermes/profiles/atlas"), file("remote-hermes/profiles/atlas-next"));
    await refresh();
    await option("Renamed Remotely (atlas-next) · Discovered").waitFor({ state: "attached" });
    assert(await page.locator("#content").getByText("Path missing", { exact: true }).isVisible());
    const pendingReviewPath = "**/api/hermes/fixture-remote/user/atlas-next";
    let releaseReview, startReview;
    const reviewPending = new Promise((resolve) => { releaseReview = resolve; });
    const reviewStarted = new Promise((resolve) => { startReview = resolve; });
    const delayReview = async (route) => {
      const response = await route.fetch();
      startReview();
      await reviewPending;
      await route.fulfill({ response });
    };
    await page.route(pendingReviewPath, delayReview);
    try {
      await choose().selectOption("atlas-next");
      await review.press("Enter");
      await reviewStarted;
      await machine.selectOption(local);
      await option("Local Default (default) · Discovered").waitFor({ state: "attached" });
      const delivered = page.waitForResponse((r) => r.url().endsWith("/user/atlas-next"));
      releaseReview();
      await delivered;
      assert.equal(await panel.getByLabel("Policy addition").count(), 0);
      await machine.selectOption(remote);
      await option("Renamed Remotely (atlas-next) · Discovered").waitFor({ state: "attached" });
    } finally {
      releaseReview();
      await page.unroute(pendingReviewPath, delayReview);
    }

    const newPolicy = fs.readFileSync(policy(remote), "utf8");
    fs.writeFileSync(policy(remote), unconfigured.replace('display_name = "Explicit SSH Label"\n', ''));
    write("legacy", "");
    await refresh();
    await panel.getByText("Discovery unavailable.", { exact: false }).waitFor();
    assert(await button("Add profile manually").isVisible());
    const inventory = async () => (await (await page.request.get(origin + "/api/fleet", {
      headers,
    })).json()).find((m) => m.id === remote);
    assert.equal((await inventory()).online, true, "legacy helper must still report ordinary inventory");
    await manual("manual-legacy", file("unapproved/profiles/rogue"));
    await page.getByText("This helper could not be confirmed.", { exact: false }).waitFor();
    assert(await label().isDisabled());
    await button("Build instructions").press("Enter");
    const legacySnippet = await blocks().first().innerText();
    const legacyCommand = await blocks().last().innerText();
    assert.doesNotMatch(legacySnippet, /display_name/);
    assert.match(legacyCommand, /"op":"inventory".*node .*\.staged/);
    assert.doesNotMatch(legacyCommand, /check-policy/);
    const legacyPath = path.dirname(process.env.OLD_MANAGER_BIN) + ":" + process.env.PATH;
    const active = fs.readFileSync(policy(remote), "utf8");
    fs.writeFileSync(policy(remote) + ".staged", active + "\n\n" + legacySnippet + "\n", { mode: 0o600 });
    const legacyResult = JSON.parse(execFileSync("/bin/sh", ["-c", legacyCommand], {
      env: { ...process.env, PATH: legacyPath }, encoding: "utf8",
    }));
    assert(legacyResult.resources.some((r) => r.id === "manual-legacy" && !r.actions.length));
    assert.equal(fs.readFileSync(policy(remote), "utf8"), active);
    fs.renameSync(policy(remote) + ".staged", policy(remote));
    assert((await inventory()).resources.some((r) => r.id === "manual-legacy"));
    await openHermes();
    await machine.selectOption(remote);
    fs.unlinkSync(file("legacy"));
    fs.writeFileSync(policy(remote), newPolicy);
    fs.copyFileSync(file("wrong_hosts"), file("known_hosts"));
    await refresh();
    await panel.getByText("Discovery unavailable.", { exact: false }).waitFor();
    assert.equal((await inventory()).online, false);
    fs.copyFileSync(file("right_hosts"), file("known_hosts"));
    await refresh();
    await option("Renamed Remotely (atlas-next) · Discovered").waitFor({ state: "attached" });
    assert.deepEqual(writes, []);
    if (process.env.MANAGER_SKILLSTORE_ARTIFACT) {
      const selected = process.env.MANAGER_SKILLSTORE_TARGET === "local" ? local : remote;
      const other = selected === local ? remote : local;
      const archive = file("skillstore-owner");
      fs.mkdirSync(archive, { mode: 0o700 });
      fs.mkdirSync(file("skillstore-owner/receipts"), { mode: 0o700 });
      const artifact = file("skillstore-owner/pinned-skillstore");
      fs.copyFileSync(process.env.MANAGER_SKILLSTORE_ARTIFACT, artifact, fs.constants.COPYFILE_EXCL);
      fs.chmodSync(artifact, 0o700);
      const digest = createHash("sha256").update(fs.readFileSync(artifact)).digest("hex");
      const executable = file("skillstore-owner/soulsteads-skillstore");
      const registry = file("skillstore-owner/registry");
      const ownersConfig = selected === local ? file("config") : file("home/.config");
      fs.mkdirSync(path.join(ownersConfig, "systemd/user"), { recursive: true, mode: 0o700 });
      const unit = path.join(ownersConfig, "systemd/user/soulsteads-agent-skillstore.service");
      const effects = () => [executable, registry, unit].map((entry) => fs.existsSync(entry));
      const menu = button("Menu");
      const setup = async () => {
        if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false") await menu.press("Enter");
        await button("Setup").press("Enter");
        await page.getByLabel("Task").selectOption("skillstore");
        assert.equal(await page.locator("#plan").getByRole("heading", { name: "Install Skillstore" }).count(), 1,
          "the installed Manager must render the Skillstore task: " + errors.join("; "));
      };
      await setup();
      const target = page.getByRole("combobox", { name: "Skillstore machine", exact: true });
      const installUrl = origin + "/api/skillstore-install/" + selected;
      const post = (data) => page.request.post(installUrl, { headers: { ...headers, Origin: origin }, data });
      assert.equal((await page.request.get(installUrl)).status(), 401);
      if (selected === remote) {
        const currentPolicy = fs.readFileSync(policy(remote));
        fs.writeFileSync(policy(remote), unconfigured.replace('display_name = "Explicit SSH Label"\n', ''));
        write("legacy", "");
        try {
          await target.selectOption(remote);
          await page.getByText("Installation status unavailable.", { exact: false }).waitFor();
          assert.equal(await button("Preview installation").count(), 0);
          assert.equal((await inventory()).online, true);
        } finally {
          fs.unlinkSync(file("legacy"));
          fs.writeFileSync(policy(remote), currentPolicy);
        }
      }
      await target.selectOption(other);
      await page.getByText("Installation status unavailable.", { exact: false }).waitFor();
      assert.equal(await button("Preview installation").count(), 0);
      assert.deepEqual(effects(), [false, false, false]);
      append(selected, `[[resource]]
id = "skillstore-service"
kind = "skillstore"
unit = "soulsteads-agent-skillstore.service"
port = 8765
[skillstore_install]
artifact = ${JSON.stringify(artifact)}
artifact_sha256 = "${digest}"
executable = ${JSON.stringify(executable)}
registry = ${JSON.stringify(registry)}
reviewer = "fixture-reviewer"
state = ${JSON.stringify(file("skillstore-owner/receipts"))}`);
      const enrolledPolicy = fs.readFileSync(policy(selected), "utf8");
      fs.writeFileSync(policy(selected), enrolledPolicy.replace(digest, "0".repeat(64)));
      await target.selectOption(selected);
      await page.getByText("The machine declined the request.", { exact: false }).waitFor();
      assert.equal(await button("Preview installation").count(), 0);
      assert.deepEqual(effects(), [false, false, false]);
      fs.writeFileSync(policy(selected), enrolledPolicy);
      await button("Check installation status").press("Enter");
      await button("Preview installation").waitFor();
      const preview = await (await page.request.get(installUrl + "/preview", { headers })).json();
      assert.equal(preview.outcome, "ready");
      assert.equal(preview.artifact_sha256, digest);
      assert.doesNotMatch(JSON.stringify(preview), /\/mnt\/fixture|fixture-reviewer/);
      const invalidTicket = randomUUID();
      assert.equal((await post({ revision: preview.revision, ticket: invalidTicket, executable })).status(), 422);
      assert.equal((await post({ revision: "0".repeat(64), ticket: invalidTicket })).status(), 409);
      assert.equal((await post({ revision: preview.revision, ticket: "00000000-0000-0000-0000-000000000000" })).status(), 400);
      fs.writeFileSync(policy(selected), enrolledPolicy.replace("fixture-reviewer", "fixture-revised-reviewer"));
      try {
        assert.equal((await post({ revision: preview.revision, ticket: invalidTicket })).status(), 409);
      } finally {
        fs.writeFileSync(policy(selected), enrolledPolicy);
      }
      assert.equal(await (await page.request.get(installUrl + "/latest", { headers })).json(), null);
      const view = page.locator("#plan");
      assert(await view.getByText(digest, { exact: true }).isVisible());
      const hold = async (url, respond) => {
        let release, received, completed;
        const gate = new Promise((resolve) => { release = resolve; });
        const started = new Promise((resolve) => { received = resolve; });
        const finished = new Promise((resolve) => { completed = resolve; });
        const handler = async (route) => {
          received();
          try {
            await gate;
            await respond(route);
          } finally {
            completed();
          }
        };
        await page.route(url, handler);
        return { release, started, finished, stop: async () => {
          release();
          await page.unroute(url, handler);
        } };
      };
      const previewUrl = installUrl + "/preview";
      const delayedOwner = await hold(previewUrl, (route) => route.continue());
      try {
        await button("Preview installation").press("Enter");
        await delayedOwner.started;
        await target.selectOption(other);
        await page.getByText("Installation status unavailable.", { exact: false }).waitFor();
        const latePreview = page.waitForResponse(previewUrl);
        delayedOwner.release();
        assert.equal((await latePreview).status(), 200);
        await delayedOwner.finished;
        assert.equal(await target.inputValue(), other);
        assert.equal(await button("Confirm installation").count(), 0);
        await view.getByText("Installation status unavailable.", { exact: false }).waitFor();
      } finally {
        await delayedOwner.stop();
      }

      const signedOutPreview = await hold(previewUrl, (route) => route.continue());
      try {
        await target.selectOption(selected);
        await button("Preview installation").press("Enter");
        await signedOutPreview.started;
        if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false") await menu.press("Enter");
        await button("Sign out").press("Enter");
        await page.getByLabel("Access key").waitFor();
        await signIn();
        await setup();
        await target.selectOption(other);
        const latePreview = page.waitForResponse(previewUrl);
        signedOutPreview.release();
        assert.equal((await latePreview).status(), 200);
        await view.getByText("Installation status unavailable.", { exact: false }).waitFor();
        assert.equal(await target.inputValue(), other);
        assert.equal(await button("Confirm installation").count(), 0);
      } finally {
        await signedOutPreview.stop();
      }

      const offlineFleet = await hold(origin + "/api/fleet", async (route) => {
        const response = await route.fetch();
        const inventory = await response.json();
        await route.fulfill({ json: inventory.map((machine) => machine.id === selected
          ? { ...machine, online: false, resources: [] } : machine) });
      });
      const overview = async () => {
        if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false") await menu.press("Enter");
        await button("Overview").press("Enter");
        await button("Refresh").press("Enter");
      };
      try {
        await overview();
        await offlineFleet.started;
        await setup();
        await target.selectOption(selected);
        await button("Preview installation").press("Enter");
        await button("Confirm installation").focus();
        offlineFleet.release();
        await view.getByText("Machine unavailable.", { exact: false }).waitFor();
        assert.equal(await target.inputValue(), selected);
        assert.equal(await button("Confirm installation").count(), 0);
        assert.equal(await target.evaluate((element) => document.activeElement === element), true);
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
      } finally {
        await offlineFleet.stop();
      }
      await overview();
      await page.waitForFunction(() => !document.querySelector("#refresh").disabled);

      const apps = await hold(origin + "/api/apps", (route) => route.fulfill({ status: 503 }));
      const activity = await hold(origin + "/api/history", (route) => route.fulfill({ status: 503 }));
      const previewGate = await hold(previewUrl, (route) => route.continue());
      try {
        await overview();
        await Promise.all([apps.started, activity.started]);
        await page.waitForFunction(() => !document.querySelector("#time").textContent.includes("Updating"));
        await setup();
        await target.selectOption(selected);
        await button("Preview installation").press("Enter");
        await previewGate.started;
        activity.release();
        await page.locator("#notice").getByText("activity receipts", { exact: false }).waitFor();
        assert.equal(await target.inputValue(), selected);
        assert(await view.getByText("Checking the selected machine…", { exact: true }).isVisible());
        previewGate.release();
        const confirm = button("Confirm installation");
        await confirm.focus();
        apps.release();
        await page.waitForFunction(() => !document.querySelector("#refresh").disabled);
        assert.equal(await page.getByLabel("Task").inputValue(), "skillstore");
        assert.equal(await target.inputValue(), selected);
        assert(await view.getByText(digest, { exact: true }).isVisible());
        assert.equal(await confirm.evaluate((element) => document.activeElement === element), true);
        console.log(`PASS ${engine}: ${selected} in-flight preview and focused Confirm survived unrelated 503; stale owner and offline results invalidated review`);
      } finally {
        await Promise.all([apps.stop(), activity.stop(), previewGate.stop()]);
      }
      await button("Confirm installation").waitFor();
      assert.deepEqual(effects(), [false, false, false]);
      assert.equal(writes.length, 0);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth), 320);
      let confirmed;
      let delivered;
      const discardConfirmation = async (route) => {
        if (route.request().method() !== "POST") return route.continue();
        confirmed = route.request().postDataJSON();
        const result = await route.fetch();
        delivered = { status: result.status(), body: await result.json() };
        await route.abort("failed");
      };
      await page.route(installUrl, discardConfirmation);
      try {
        const confirm = button("Confirm installation");
        await confirm.focus();
        const oldButton = await confirm.elementHandle();
        await confirm.press("Enter");
        await oldButton.evaluate((element) => element.click());
        await page.getByText("Outcome unconfirmed.", { exact: false }).waitFor();
      } finally {
        await page.unroute(installUrl, discardConfirmation);
      }
      assert.equal(delivered.status, 200);
      assert.equal(delivered.body.outcome, "verified");
      assert.equal(delivered.body.ticket, confirmed.ticket);
      assert.equal(confirmed.revision, preview.revision);
      assert.deepEqual(effects(), [true, true, true]);
      assert.equal(createHash("sha256").update(fs.readFileSync(executable)).digest("hex"), digest);
      assert.equal(fs.statSync(executable).mode & 0o777, 0o700);
      assert.equal(fs.statSync(registry).mode & 0o777, 0o700);
      assert.equal(fs.statSync(unit).mode & 0o777, 0o600);
      const unitBody = fs.readFileSync(unit, "utf8");
      assert.match(unitBody, /127\.0\.0\.1/);
      assert.match(unitBody, /--private-read/);
      assert.doesNotMatch(unitBody, /SKILLSTORE_TOKEN|Authorization/);
      assert(!fs.existsSync(path.join(ownersConfig, "systemd/user/default.target.wants/soulsteads-agent-skillstore.service")));
      await page.reload();
      await page.locator("#shell").waitFor({ state: "visible" });
      const activityMenu = button("Menu");
      if (await activityMenu.isVisible() && await activityMenu.getAttribute("aria-expanded") === "false") await activityMenu.press("Enter");
      await button("Activity").press("Enter");
      await page.locator(`details[data-ticket="${confirmed.ticket}"] summary`).press("Enter");
      await button("Open Skillstore installation").press("Enter");
      await page.getByText("Installation verified.", { exact: true }).waitFor();
      assert(await page.getByText(`Receipt: ${confirmed.ticket}`, { exact: true }).isVisible());
      assert(await button("Inspect registered Skillstore service").isVisible());
      const unknown = await (await page.request.get(installUrl + "/receipts/" + randomUUID(), { headers })).json();
      assert.equal(unknown.outcome, "unknown");
      assert.equal((await post(confirmed)).status(), 409);
      assert.equal(writes.length, 1);
      assert.equal(new URL(writes[0]).pathname, "/api/skillstore-install/" + selected);
      console.log(`PASS ${engine}: exact ${selected} opt-in, strict and inert preview, single owner install, lost response and reload readback, no start or enable, 320px`);
      // Exercise the upgrade-specific browser flow using host replies. The
      // executable replacement and stopped-service gate use Rust fixtures.
      const previousPin = digest;
      const candidate = "a".repeat(64);
      const upgradeRevision = "b".repeat(64);
      let upgraded = false;
      const upgradeRoute = async route => {
        const req = route.request();
        const address = new URL(req.url()).pathname;
        if (address.endsWith("/latest")) {
          return route.fulfill({ json: null });
        }
        const isPreview = address.endsWith("/preview");
        if (req.method() === "POST") {
          const request = req.postDataJSON();
          assert.equal(request.revision, upgradeRevision);
          upgraded = true;
        }
        return route.fulfill({json: {
          node: selected, replaces_sha256: previousPin, artifact_sha256: candidate,
          outcome: upgraded ? "verified" : "ready",
          revision: isPreview && !upgraded ? upgradeRevision : null,
          ticket: req.method() === "POST" ? req.postDataJSON().ticket : null,
          executable_verified: upgraded, registry_initialized: true, unit_present: true,
        }});
      };
      await page.route(installUrl + "**", upgradeRoute);
      try {
        await button("Check installation status").press("Enter");
        await button("Preview upgrade").press("Enter");
        await button("Confirm upgrade").waitFor();
        assert(await page.getByText(previousPin, { exact: true }).isVisible());
        assert(await page.getByText(candidate, { exact: true }).isVisible());
        assert.equal(upgraded, false);
        await button("Confirm upgrade").press("Enter");
        await page.getByText("Upgrade verified. Service remains stopped.", { exact: true }).waitFor();
        assert.equal(upgraded, true);
      } finally {
        await page.unroute(installUrl + "**", upgradeRoute);
      }

    }
    assert.deepEqual(errors, []);
    console.log(`PASS ${engine}: restricted SSH, private staging, legacy and current manual activation, fresh review, duplicate labels, late responses, remote readback, rename, unknown host and 320px`);
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
