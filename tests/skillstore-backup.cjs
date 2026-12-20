"use strict";

const assert = require("node:assert/strict");
const { createHash, randomUUID } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const playwright = require("playwright");

const [root, origin] = process.argv.slice(2);
const engine = process.env.MANAGER_BROWSER || "chromium";
const output = process.env.MANAGER_OUTPUT;
const viewport = { width: Number(process.env.MANAGER_WIDTH), height: Number(process.env.MANAGER_HEIGHT) };
const entry = "Back up skills to Skillstore";
const archive = (location) => `/api/skillstore-backup/fixture-${location}/user/atlas/archive`;
const button = (target, name) => target.getByRole("button", { name, exact: true });
const visible = (target) => target.waitFor({ state: "visible" });
const hidden = (target) => target.waitFor({ state: "hidden" });
const timeout = 15000;
let accessKey;

async function screenshot(page, name, fullPage = true) {
  if (fullPage) await page.evaluate(() => window.scrollTo(0, 0));
  await page.screenshot({ path: path.join(output, name + ".png"), fullPage, animations: "disabled" });
}

async function layout(page, name, target) {
  const bounds = await page.evaluate(() => ({
    document: document.documentElement.scrollWidth,
    viewport: document.documentElement.clientWidth,
    sideScroll: window.scrollX,
  }));
  assert.equal(bounds.document, bounds.viewport, `${name}: document overflow`);
  assert.equal(bounds.sideScroll, 0, `${name}: horizontal scroll`);
  if (target) {
    const rect = await target.boundingBox();
    assert(rect && rect.x >= 0 && rect.x + rect.width <= bounds.viewport + 1, `${name}: control fits viewport`);
    assert(rect.height >= 42, `${name}: touch target height`);
  }
}

async function focusIs(locator) {
  await locator.evaluate((element) => {
    if (document.activeElement !== element) throw new Error("Expected element to have keyboard focus");
  });
}

async function nav(page, label) {
  const menu = button(page, "Menu");
  if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false") await menu.click();
  await button(page, label).click();
}

async function signIn(page) {
  const response = await page.goto(origin);
  assert.equal(response.status(), 200);
  assert.equal(new URL(response.url()).origin, origin);
  await page.getByLabel("Access key").fill(accessKey);
  await button(page, "Sign in").click();
  await visible(page.locator("#shell"));
}

async function openDiscovery(page, location, fromSetup = false, profileId = "atlas") {
  if (fromSetup) {
    await nav(page, "Setup");
    await button(page, entry).click();
  } else await nav(page, "Hermes");
  const region = page.getByRole("region", { name: "Hermes profile discovery" });
  const machine = page.getByRole("combobox", { name: "Machine", exact: true });
  await machine.selectOption("fixture-" + location);
  const profile = region.getByRole("combobox", { name: "Discovered profile", exact: true });
  await profile.locator(`option[value=${profileId}]`).waitFor({ state: "attached" });
  await profile.selectOption(profileId);
  await visible(region.getByText(`fixture-${location} / user / ${profileId}`, { exact: true }));
  if (profileId !== "atlas") return region;
  const open = button(region, entry);
  await visible(open);
  await open.click();
  const view = page.locator(".skillstore-backup");
  await visible(view.getByRole("heading", { name: entry }));
  for (const value of [`fixture-${location}`, "user", "atlas", location === "local" ? "Local machine" : "Attached via SSH"]) {
    await visible(view.getByText(value, { exact: true }));
  }
  const destination = view.getByRole("combobox", { name: "Private destination", exact: true });
  await visible(destination);
  assert.equal(await destination.inputValue(), "archive");
  return view;
}

async function preview(view, location) {
  await button(view, "Preview skills").click();
  await visible(view.getByRole("heading", { name: "Skill preview", exact: true }));
  const list = view.getByRole("list", { name: "Discovered skills" });
  for (const name of ["chosen", "declined", "second"]) {
    await visible(list.getByRole("checkbox", { name: `Select ${location}-${name}`, exact: true }));
  }
  return list;
}

async function delayNext(page, pathName) {
  let allow;
  let seen;
  const release = new Promise((resolve) => { allow = resolve; });
  const arrived = new Promise((resolve) => { seen = resolve; });
  await page.route(origin + pathName, async (route) => {
    const reply = await route.fetch({ maxRedirects: 0 });
    seen(reply);
    await release;
    await route.fulfill({ response: reply });
  }, { times: 1 });
  return { arrived, release: allow };
}

async function checkProjection(page, location) {
  const reply = await page.waitForResponse((response) =>
    new URL(response.url()).pathname === archive(location) + "/preview" && response.ok(),
  );
  const payload = await reply.json();
  const serialized = JSON.stringify(payload);
  for (const marker of [accessKey, "/mnt/fixture", "credential", "registry", "binding_revision", "transport_revision"]) {
    assert(!serialized.includes(marker), "Preview exposed an out-of-scope value");
  }
  assert(Object.keys(payload).every((key) => ["review", "items"].includes(key)));
  return payload;
}

async function stalePreview(page) {
  const first = await openDiscovery(page, "local", true);
  const delayed = await delayNext(page, archive("local") + "/preview");
  await button(first, "Preview skills").click();
  assert.equal((await delayed.arrived).status(), 200);
  await button(first, "Back").click();
  await hidden(first);
  const next = await openDiscovery(page, "local");
  const current = checkProjection(page, "local");
  await preview(next, "local");
  await current;
  const selected = next.getByRole("checkbox", { name: "Select local-chosen", exact: true });
  await selected.focus();
  await page.keyboard.press("Space");
  const completed = page.waitForResponse((response) => response.url() === origin + archive("local") + "/preview");
  delayed.release();
  await completed;
  await focusIs(selected);
  assert(await selected.isChecked(), "a closed preview cannot replace or clear the current selection");
  return next;
}

async function selectedNames(page) {
  // Read the open dialog directly. Firefox's Playwright locator evaluateAll
  // can crash the content process in this isolated runner.
  return page.evaluate(() => Array.from(
    document.querySelectorAll(".skillstore-backup-dialog[open] ul > li"), (item) => item.textContent,
  ));
}

async function confirm(view, page, location, mode) {
  const chooser = view.getByRole("checkbox", { name: `Select ${location}-chosen`, exact: true });
  const review = button(view, "Review private backup");
  if (mode === "keyboard") {
    await chooser.focus();
    if (!await chooser.isChecked()) await page.keyboard.press("Space");
    await review.focus();
    await page.keyboard.press("Enter");
  } else {
    await chooser.tap();
    await review.tap();
  }
  const dialog = view.getByRole("dialog", { name: "Confirm private backup" });
  await visible(dialog);
  await focusIs(button(dialog, "Cancel"));
  for (const key of [`fixture-${location}`, "user", "atlas", "archive"]) {
    await visible(dialog.getByText(key, { exact: true }));
  }
  await visible(dialog.getByRole("list", { name: "Selected skills" }));
  assert.deepEqual(await selectedNames(page), [`${location}-chosen`]);
  await visible(dialog.getByText("Save 1 private initial revision to Skillstore.", { exact: true }));
  await visible(dialog.getByText(/this backup replaces that skill’s retry on its earlier ticket/i));
  await layout(page, "confirmation", button(dialog, "Save private backup"));
  return dialog;
}

async function receipt(view, location) {
  await visible(view.getByRole("heading", { name: "Skillstore backup receipt", exact: true }));
  const result = view.getByRole("list", { name: "Per-skill backup results" });
  await visible(result.getByText(`${location}-chosen`, { exact: true }));
  await visible(result.getByText("Backed up", { exact: true }));
  assert.equal(await result.getByRole("listitem").count(), 1);
  const ticket = await view.locator(".skillstore-backup-ticket code").innerText();
  assert.match(ticket, /^[0-9a-f-]{36}$/);
  return ticket;
}

async function activityReceipt(page, view, ticket) {
  // This path starts with a new browser context and uses the Activity receipt row.
  await nav(page, "Activity");
  const details = page.locator(`details[data-ticket="${ticket}"]`);
  await details.locator("summary").click();
  const action = button(details, "Open Skillstore backup");
  await visible(action);
  await action.click();
  const recovered = await receipt(view, "local");
  assert.equal(recovered, ticket);
}

async function assertReceipt(page, location, ticket) {
  const response = await page.request.get(origin + archive(location) + "/receipts/" + ticket,
    { headers: { Authorization: "Bearer " + accessKey }, maxRedirects: 0 });
  assert.equal(response.status(), 200);
  const data = await response.json();
  assert.equal(data.status, "complete");
  assert.equal(data.ticket, ticket);
  assert.deepEqual(data.items.map((item) => [item.name, item.status, item.initial_revision]), [
    [`${location}-chosen`, "saved", 1],
  ]);
}

async function localJourney(page) {
  const view = await stalePreview(page);
  const all = button(view, "Select all eligible");
  const clear = button(view, "Clear selection");
  const review = button(view, "Review private backup");
  const list = view.getByRole("list", { name: "Discovered skills" });
  await all.click();
  assert.equal(await list.locator("input:checked").count(), 3);
  await clear.click();
  assert.equal(await list.locator("input:checked").count(), 0);
  assert(await review.isDisabled());
  await focusIs(all);
  const chosenRow = list.getByRole("listitem").filter({ hasText: "local-chosen" });
  const firstDigest = chosenRow.locator("summary");
  await firstDigest.click();
  await visible(chosenRow.getByText(/^sha256:[0-9a-f]{64}$/));
  await page.evaluate(() => { document.documentElement.style.fontSize = "200%"; });
  await layout(page, "enlarged preview", button(view, "Select all eligible"));
  await screenshot(page, "local-enlarged-preview");
  await page.evaluate(() => { document.documentElement.style.fontSize = ""; });
  await firstDigest.click();
  await layout(page, "local preview", review);
  await screenshot(page, "local-preview");
  const first = await confirm(view, page, "local", "keyboard");
  await page.keyboard.press("Escape");
  await hidden(first);
  await focusIs(review);
  assert(await list.getByRole("checkbox", { name: "Select local-chosen" }).isChecked());

  const delayed = await delayNext(page, "/api/history");
  await button(page, "Refresh").click();
  assert.equal((await delayed.arrived).status(), 200);
  const dialog = await confirm(view, page, "local", "keyboard");
  const finish = page.waitForResponse((response) => response.url() === origin + "/api/history");
  delayed.release();
  await finish;
  await focusIs(button(dialog, "Cancel"));
  await screenshot(page, "local-confirm", false);
  await page.keyboard.press("Tab");
  await focusIs(button(dialog, "Save private backup"));
  await page.keyboard.press("Enter");
  const ticket = await receipt(view, "local");
  await layout(page, "local receipt", button(view, "Refresh receipt"));
  await assertReceipt(page, "local", ticket);
  await screenshot(page, "local-receipt");
  return ticket;
}

async function reapprovalJourney(page) {
  const view = await openDiscovery(page, "local");
  const list = await previewAfterSave(view);
  const select = list.getByRole("checkbox", { name: "Select local-second", exact: true });
  await select.check();
  await button(view, "Review private backup").click();
  const modal = view.getByRole("dialog", { name: "Confirm private backup" });
  await visible(modal);
  const marker = path.join(root, "discard-save");
  fs.writeFileSync(marker, "", { mode: 0o600, flag: "wx" });
  try {
    await button(modal, "Save private backup").click();
    const results = view.getByRole("list", { name: "Per-skill backup results" });
    await visible(results.getByText("Unconfirmed", { exact: true }));
    await visible(view.getByText("Some results are unconfirmed. Check Skillstore before reviewing the same selection again.", { exact: true }));
    assert.equal(await button(view, "Review same selection again").count(), 0,
      "reapproval requires explicit exact readback");
  } finally {
    fs.unlinkSync(marker);
  }
  const ticket = await view.locator(".skillstore-backup-ticket code").innerText();
  await button(view, "Check Skillstore receipt").click();
  const review = button(view, "Review same selection again");
  await visible(review);
  const postReadbackStatus = await view.locator(".skillstore-backup-status").innerText();
  await screenshot(page, "local-checked-unknown");
  await review.click();
  await visible(view.getByRole("heading", { name: "Same selection review", exact: true }));
  const candidates = view.getByRole("list", { name: "Discovered skills" });
  assert.equal(await candidates.getByRole("listitem").count(), 1);
  await visible(candidates.getByText("local-second", { exact: true }));
  await button(view, "Review private backup").click();
  await visible(modal);
  await visible(modal.getByRole("list", { name: "Selected skills" }));
  assert.deepEqual(await selectedNames(page), ["local-second"]);
  const pathToAttempt = origin + archive("local") + "/receipts/" + ticket;
  let deferred;
  let posts = 0;
  await page.route(pathToAttempt + "/reapprove", async route => {
    deferred = route.request().postDataJSON();
    posts++;
    await route.fulfill({status: 503});
  }, {times: 1});
  await button(modal, "Save private backup").click();
  await visible(view.getByText(/save acknowledgement is unconfirmed/i));
  const oldReceipt = page.waitForResponse(reply => reply.url() === pathToAttempt);
  await button(view, "Refresh receipt").click();
  assert.equal((await (await oldReceipt).json()).last_attempt, ticket);
  await visible(view.getByText(/save acknowledgement is unconfirmed/i));
  assert.equal(await button(view, "Review same selection again").count(), 0);
  assert.equal(await button(view, "Check Skillstore receipt").count(), 0);
  const response = await page.request.post(pathToAttempt + "/reapprove", {
    headers: {Authorization: "Bearer " + accessKey, Origin: origin}, data: deferred,
  });
  assert.equal(response.status(), 200);
  assert.equal((await response.json()).last_attempt, deferred.attempt);
  await button(view, "Refresh receipt").click();
  const results = view.getByRole("list", { name: "Per-skill backup results" });
  await visible(results.getByText("Backed up", { exact: true }));
  assert.equal(posts, 1, "the browser never resends a reapproval");
  await visible(results.getByText("local-second", { exact: true }));
  assert.equal(await view.locator(".skillstore-backup-ticket code").innerText(), ticket);
  await screenshot(page, "local-reapproved");
  return postReadbackStatus;
}

async function previewAfterSave(view) {
  await button(view, "Preview skills").click();
  await visible(view.getByRole("heading", { name: "Skill preview", exact: true }));
  const list = view.getByRole("list", { name: "Discovered skills" });
  const covered = list.getByRole("listitem").filter({ hasText: "local-chosen" });
  await visible(covered.getByText("Already backed up", { exact: true }));
  assert.equal(await covered.getByRole("checkbox").count(), 0);
  return list;
}

async function remoteJourney(page) {
  const sibling = await openDiscovery(page, "remote", false, "sibling");
  assert.equal(await button(sibling, entry).count(), 0, "unenrolled sibling has no backup trigger");
  const view = await openDiscovery(page, "remote");
  const projection = checkProjection(page, "remote");
  await preview(view, "remote");
  await projection;
  await layout(page, "remote preview", button(view, "Review private backup"));
  await screenshot(page, "remote-dark-preview");
  if (engine === "chromium") {
    const cdp = await page.context().newCDPSession(page);
    try {
      await cdp.send("Emulation.setPageScaleFactor", { pageScaleFactor: 2 });
      const scale = await page.evaluate(() => visualViewport.scale);
      assert.equal(scale, 2, "touch browser reaches 200% zoom");
      await layout(page, "zoomed remote preview");
    } finally {
      await cdp.send("Emulation.setPageScaleFactor", { pageScaleFactor: 1 });
      await cdp.detach();
    }
  }
  const dialog = await confirm(view, page, "remote", "touch");
  let posts = 0;
  let originalStatus;
  const archiveURL = origin + archive("remote");
  await page.route(archiveURL, async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    posts += 1;
    const response = await route.fetch({ maxRedirects: 0 });
    originalStatus = response.status();
    await route.abort("failed");
  });
  await button(dialog, "Save private backup").tap();
  await visible(view.getByText(/Save acknowledgement is unconfirmed/i));
  assert.equal(originalStatus, 200, "actual backend accepted the write before the browser lost acknowledgement");
  assert.equal(posts, 1);
  assert.equal(await button(view, "Review same selection again").count(), 0);
  await screenshot(page, "remote-uncertain-acknowledgement");
  await button(view, "Refresh receipt").tap();
  const ticket = await receipt(view, "remote");
  assert.equal(posts, 1, "refresh does not reissue the backup POST");
  await assertReceipt(page, "remote", ticket);
  await screenshot(page, "remote-dark-receipt");
}

async function sessionInvalidation(page) {
  const view = await openDiscovery(page, "remote");
  const delayed = await delayNext(page, archive("remote") + "/preview");
  await button(view, "Preview skills").tap();
  assert.equal((await delayed.arrived).status(), 200);
  await nav(page, "Sign out");
  await hidden(view);
  await visible(page.getByLabel("Access key"));
  const completed = page.waitForResponse((reply) => reply.url() === origin + archive("remote") + "/preview");
  delayed.release();
  await completed;
  assert.equal(await button(view, "Review private backup").count(), 0);
  await page.getByLabel("Access key").fill(accessKey);
  await button(page, "Sign in").click();
  await visible(page.locator("#shell"));
  await hidden(view);
}

async function isolation(browser, options, errors) {
  const context = await browser.newContext({ viewport, ...options });
  await context.route("**/*", (route) =>
    new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
  const page = await context.newPage();
  page.setDefaultTimeout(timeout);
  page.on("pageerror", (error) => errors.push(error.message));
  return { page, context };
}

async function laterAttemptRegression(browser, scenario) {
  const partial = scenario === "later-partial";
  const delayedSuccess = scenario === "later-delayed-success";
  const superseded = scenario === "later-superseded";
  const sourceChanged = scenario === "later-source-changed";
  const mixed = scenario === "later-mixed";
  const first = await isolation(browser, {colorScheme: "light"}, []);
  const second = await isolation(browser, {colorScheme: "light"}, []);
  const discardAll = path.join(root, "discard-save");
  const discardOne = path.join(root, "discard-save-name");
  const changedSkill = mixed ? "remote-second" : "remote-chosen";
  const resource = path.join(root, "remote-hermes/profiles/atlas/skills/authored", changedSkill, "references/result.md");
  const original = superseded || sourceChanged || mixed ? fs.readFileSync(resource) : null;
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  try {
    const a = first.page;
    await signIn(a);
    const va = await openDiscovery(a, "remote");
    await preview(va, "remote");
    await va.getByRole("checkbox", {name: "Select remote-chosen"}).check();
    if (partial || mixed) await va.getByRole("checkbox", {name: "Select remote-second"}).check();

    async function save(view) {
      await button(view, "Review private backup").click();
      await button(view.getByRole("dialog", {name: "Confirm private backup"}), "Save private backup").click();
    }
    async function review(view) {
      await button(view, "Check Skillstore receipt").click();
      await button(view, "Review same selection again").click();
      await visible(view.getByRole("heading", {name: "Same selection review"}));
    }
    const endpoint = origin + archive("remote");
    fs.writeFileSync(discardAll, "", {mode: 0o600, flag: "wx"});
    const initial = a.waitForResponse(r => r.url() === endpoint && r.request().method() === "POST");
    await save(va);
    const old = await (await initial).json();
    assert.equal(old.status, "unconfirmed");
    const route = endpoint + "/receipts/" + old.ticket;
    const retry = route + "/reapprove";
    await review(va);

    let captured;
    const aAccepted = new Promise(resolve => { captured = resolve; });
    let firstBody;
    let firstPosts = 0;
    await a.route(retry, async request => {
      firstPosts++;
      firstBody = request.request().postDataJSON();
      const accepted = await request.fetch({maxRedirects: 0});
      const state = await accepted.json();
      assert.equal(accepted.status(), 200);
      assert.equal(state.status, "unconfirmed");
      assert.equal(state.last_attempt, firstBody.attempt);
      fs.unlinkSync(discardAll);
      captured();
      if (delayedSuccess) {
        await waiting;
        await request.fulfill({response: accepted});
      } else {
        await request.fulfill({status: 503});
      }
    });
    await save(va);
    await aAccepted;
    const warning = /save acknowledgement is unconfirmed/i;
    if (delayedSuccess) await visible(va.getByText("Backup requested. Waiting for the receipt…", {exact: true}));
    else await visible(va.getByText(warning));

    const b = second.page;
    const bookmark = new URL(origin);
    bookmark.search = new URLSearchParams({
      view: "activity", backup_node: "fixture-remote", backup_root: "user",
      backup_profile: "atlas", backup_destination: "archive", backup_ticket: old.ticket,
    }).toString();
    await b.goto(bookmark.toString());
    await b.getByLabel("Access key").fill(accessKey);
    await button(b, "Sign in").click();
    const vb = b.locator(".skillstore-backup");
    await review(vb);
    if (partial) fs.writeFileSync(discardOne, "remote-second", {mode: 0o600, flag: "wx"});
    if (superseded) fs.writeFileSync(discardAll, "", {mode: 0o600, flag: "wx"});
    if (sourceChanged || mixed) fs.writeFileSync(resource, "Package changed after the new review.\n");
    const bSaved = b.waitForResponse(r => r.url() === retry && r.request().method() === "POST");
    await save(vb);
    const response = await bSaved;
    assert.equal(response.status(), 200);
    let newer = await response.json();
    assert.notEqual(newer.last_attempt, firstBody.attempt);
    assert.equal(newer.status, partial || superseded ? "unconfirmed" : "complete");
    if (sourceChanged || mixed) {
      assert.equal(newer.items.find(item => item.name === changedSkill).status, "source_changed");
      await visible(vb.getByText("Source changed", {exact: true}));
    }
    if (superseded) {
      fs.unlinkSync(discardAll);
      await visible(vb.getByText("Unconfirmed", {exact: true}));
      await button(vb, "Check Skillstore receipt").click();
      await visible(button(vb, "Review same selection again"));
      fs.writeFileSync(resource, "Fresh reviewed content for the replacement package.\n");
      await button(vb, "Back").click();
      const replacement = await openDiscovery(b, "remote");
      await preview(replacement, "remote");
      await replacement.getByRole("checkbox", {name: "Select remote-chosen"}).check();
      const saved = b.waitForResponse(r => r.url() === endpoint && r.request().method() === "POST");
      await save(replacement);
      const successor = await (await saved).json();
      assert.equal(successor.items[0].status, "saved");
      fs.writeFileSync(path.join(root, "later-expected-resource"), fs.readFileSync(resource), {mode: 0o600});
      const archived = await b.request.get(route, {headers: {Authorization: "Bearer " + accessKey}});
      newer = await archived.json();
      assert.equal(newer.status, "superseded");
      assert.equal(newer.items[0].superseded_by, successor.ticket);
    } else if (!sourceChanged) {
      await visible(vb.getByText("Backed up", {exact: true}));
    }

    const primaryResult = superseded ? "Superseded" : sourceChanged ? "Source changed" : "Backed up";
    if (delayedSuccess) {
      const reread = a.waitForResponse(r => r.url() === route && r.request().method() === "GET");
      release();
      assert.deepEqual(await (await reread).json(), newer);
    } else {
      for (let i = 0; i < 2; i++) {
        const reread = a.waitForResponse(r => r.url() === route && r.request().method() === "GET");
        await button(va, "Refresh receipt").click();
        assert.deepEqual(await (await reread).json(), newer);
        await visible(va.getByText(primaryResult, {exact: true}));
        if (partial) {
          await visible(va.getByText("Unconfirmed", {exact: true}));
          await visible(va.getByText(warning));
          assert.equal(await button(va, "Check Skillstore receipt").count(), 0);
          assert.equal(await button(va, "Review same selection again").count(), 0);
          await visible(button(vb, "Check Skillstore receipt"));
        } else {
          const finalStatus = superseded ? /a later backup replaced this ticket’s retry/i : /each skill has a final outcome/i;
          await visible(va.getByText(/original save acknowledgement was unavailable/i));
          await visible(va.getByText(finalStatus));
          assert.equal(await va.getByText(warning).count(), 0);
          assert.equal(await button(va, "Check Skillstore receipt").count(), 0);
          assert.equal(await button(va, "Review same selection again").count(), 0);
          if (mixed) await visible(va.getByText("Source changed", {exact: true}));
          if (sourceChanged) assert.equal(await va.getByText("Backed up", {exact: true}).count(), 0);
        }
      }
    }
    await visible(va.getByText(primaryResult, {exact: true}));
    if (delayedSuccess) assert.equal(await va.getByText(/original save acknowledgement was unavailable/i).count(), 0);
    assert.equal(firstPosts, 1);
    const replay = await a.request.post(retry, {
      headers: {Authorization: "Bearer " + accessKey, Origin: origin}, data: firstBody,
    });
    assert.equal(replay.status(), 409);
    fs.writeFileSync(path.join(root, "later-attempts"),
      [old.ticket, firstBody.attempt, newer.last_attempt].join("\n"), {mode: 0o600});
    await screenshot(a, scenario);
    console.log("PASS two-tab receipt " + scenario);
  } finally {
    release();
    for (const marker of [discardAll, discardOne]) if (fs.existsSync(marker)) fs.unlinkSync(marker);
    if (original) fs.writeFileSync(resource, original);
    await first.context.close();
    await second.context.close();
  }
}

async function preadmissionRegression(browser, scenario) {
  const errors = [];
  const {page, context} = await isolation(browser, {colorScheme: "light"}, errors);
  const api = origin + archive("remote");
  const disposition = "x-manager-backup-disposition";
  const config = path.join(root, "ssh_config");
  const offline = config + ".offline";
  const delayed = scenario === "late-unmarked";
  const stripped = scenario === "offline-new-unmarked-lookup";
  const existing = scenario === "offline-existing";
  let restored = false;
  try {
    if (existing) {
      const ticket = fs.readFileSync(path.join(root, "historical-ticket"), "utf8").trim();
      await page.addInitScript((value) => {
        Object.defineProperty(globalThis.crypto, "randomUUID", {value: () => value, configurable: true});
      }, ticket);
    }
    await signIn(page);
    const view = await openDiscovery(page, "remote");
    await button(view, "Preview skills").click();
    await visible(view.getByRole("checkbox", {name: "Select remote-chosen"}));
    const dialog = await confirm(view, page, "remote", "keyboard");
    let sent;
    let posts = 0;
    let reads = 0;
    page.on("request", r => {
      if (r.url() === api && r.method() === "POST") posts++;
      if (r.url().startsWith(api + "/receipts/") && r.method() === "GET") reads++;
    });
    if (delayed) {
      await page.route(api, async route => {
        sent = route.request().postDataJSON();
        // Simulate an intermediary reply that precedes completion of the actual request.
        await route.fulfill({status: 409});
      }, {times: 1});
    } else {
      fs.renameSync(config, offline);
      if (stripped) await page.route(api + "/receipts/*", async route => {
        const genuine = await route.fetch({maxRedirects: 0});
        assert.equal(genuine.status(), 404);
        assert.equal(genuine.headers()[disposition], "receipt-absent");
        // A generic 404 from a proxy cannot dismiss the ticket.
        await route.fulfill({status: 404});
      }, {times: 1});
    }
    const posted = page.waitForResponse(r => r.url() === api && r.request().method() === "POST");
    await button(dialog, "Save private backup").click();
    const status = await posted;
    assert.equal(status.status(), delayed ? 409 : 503);
    assert.equal(status.headers()[disposition], delayed ? undefined : "not-admitted");

    if (existing) {
      await visible(view.getByText("Backed up", {exact: true}));
      await visible(view.getByText("remote-second", {exact: true}));
      assert.equal(reads, 1);
    } else if (delayed || stripped) {
      await visible(view.getByText(/save acknowledgement is unconfirmed/i));
      assert.equal(reads, delayed ? 0 : 1);
      assert.equal(await button(view, "Preview skills").count(), 0);
      const read = page.waitForResponse(r => r.url().startsWith(api + "/receipts/"));
      await button(view, "Refresh receipt").click();
      const absent = await read;
      assert.equal(absent.status(), 404);
      assert.equal(absent.headers()[disposition], "receipt-absent");
      if (delayed) {
        await visible(view.getByText(/save acknowledgement is unconfirmed/i));
        assert.equal(await button(view, "Preview skills").count(), 0);
        const effect = await context.request.post(api, {
          headers: {Authorization: "Bearer " + accessKey, Origin: origin}, data: sent,
        });
        assert.equal(effect.status(), 200);
        await button(view, "Refresh receipt").click();
        await visible(view.getByText("Backed up", {exact: true}));
        assert.equal(await view.locator(".skillstore-backup-ticket code").innerText(), sent.ticket);
      }
    }
    if (!delayed && !existing) {
      await visible(view.getByText(/refused this backup before creating a receipt/i));
      assert.equal(reads, stripped ? 2 : 1);
      assert.equal(await button(view, "Refresh receipt").count(), 0);
      await visible(button(view, "Check approved destinations"));
      fs.renameSync(offline, config);
      restored = true;
      await button(view, "Check approved destinations").click();
      await button(view, "Preview skills").click();
      await visible(view.getByRole("checkbox", {name: "Select remote-chosen"}));
    }
    assert.equal(posts, 1, "the browser never resends a confirmation");
    assert.deepEqual(errors, []);
    await screenshot(page, scenario);
    console.log("PASS browser " + scenario);
  } finally {
    if (!delayed && !restored && fs.existsSync(offline)) fs.renameSync(offline, config);
    await context.close();
  }
}

async function recoveryRegression(browser, scenario) {
  const errors = [];
  const {page, context} = await isolation(browser, {colorScheme: "light"}, errors);
  try {
    const view = page.locator(".skillstore-backup");
    if (scenario === "reject-stale-review") {
      await signIn(page);
      await openDiscovery(page, "local");
      await preview(view, "local");
      const dialog = await confirm(view, page, "local", "keyboard");
      const policy = path.join(root, "local.toml");
      const prior = fs.readFileSync(policy, "utf8");
      const replacement = prior.replace(/binding_id = "[0-9a-f-]+"/, 'binding_id = "' + randomUUID() + '"');
      assert.notEqual(prior, replacement);
      fs.writeFileSync(policy, replacement);
      try {
        const api = origin + archive("local");
        const posted = page.waitForResponse(r => r.url() === api && r.request().method() === "POST");
        const lookedUp = page.waitForResponse(r => r.url().startsWith(api + "/receipts/") && r.request().method() === "GET");
        await button(dialog, "Save private backup").click();
        assert.equal((await posted).status(), 409);
        assert.equal((await lookedUp).status(), 404);
        await visible(view.getByText(/refused this backup before creating a receipt/i));
        assert.equal(await button(view, "Refresh receipt").count(), 0);
        assert.equal(await view.getByText(/acknowledgement is unconfirmed/i).count(), 0);
        await screenshot(page, "rejected-stale-review");
        await button(view, "Preview skills").click();
        await visible(view.getByRole("checkbox", {name: "Select local-chosen"}));
      } finally {
        fs.writeFileSync(policy, prior);
      }
    } else if (scenario === "existing-ticket" || scenario === "recorded-refusal") {
      const existing = scenario === "existing-ticket";
      const location = existing ? "remote" : "local";
      const name = location + "-second";
      let ticket;
      if (existing) {
        ticket = fs.readFileSync(path.join(root, "historical-ticket"), "utf8").trim();
        await page.addInitScript((value) => {
          Object.defineProperty(globalThis.crypto, "randomUUID", { configurable: true, value: () => value });
        }, ticket);
      }
      await signIn(page);
      await openDiscovery(page, location);
      await button(view, "Preview skills").click();
      await view.getByRole("checkbox", {name: "Select " + name}).check();
      await button(view, "Review private backup").click();
      const dialog = view.getByRole("dialog", {name: "Confirm private backup"});
      const saved = page.waitForResponse(r => r.url() === origin + archive(location) && r.request().method() === "POST");
      const connector = path.join(root, "connector-bin", "soulsteads-skillstore");
      if (!existing) fs.chmodSync(connector, 0o400);
      try {
        await button(dialog, "Save private backup").click();
        assert.equal((await saved).status(), existing ? 409 : 200);
        await visible(view.getByText(existing ? "Backed up" : "Refused", {exact: true}));
        assert.equal(await view.getByText(/acknowledgement is unconfirmed/i).count(), 0);
        const retained = view.locator(".skillstore-backup-ticket code");
        if (existing) assert.equal(await retained.innerText(), ticket);
        else assert.match(await retained.innerText(), /^[0-9a-f-]{36}$/);
        await screenshot(page, scenario);
      } finally {
        if (!existing) fs.chmodSync(connector, 0o500);
      }
    } else {
      const historical = fs.readFileSync(path.join(root, "historical-ticket"), "utf8").trim();
      const url = new URL(origin);
      url.search = new URLSearchParams({
        view: "activity", backup_node: "fixture-remote", backup_root: "user",
        backup_profile: "atlas", backup_destination: "archive", backup_ticket: historical,
      }).toString();
      let reads = 0;
      let writes = 0;
      page.on("request", r => {
        if (r.url() === origin + archive("remote") + "/receipts/" + historical && r.method() === "GET") reads++;
        if (r.method() === "POST" && r.url().includes("/api/skillstore-backup/")) writes++;
      });
      if (scenario === "removed-bookmark-offline") {
        await page.route(origin + "/api/history", route => route.fulfill({status: 503}));
        await page.route(origin + "/api/fleet", route => route.fulfill({json: [
          {id: "fixture-remote", group: "", transport: "local", online: false, resources: []},
        ]}));
      }
      await page.goto(url.toString());
      await page.getByLabel("Access key").fill(accessKey);
      await button(page, "Sign in").click();
      await visible(view.getByText("Backed up", {exact: true}));
      await visible(view.getByText("Attached via SSH", {exact: true}));
      assert.equal(await page.locator("#notice").isVisible(), false);
      assert.equal(await view.locator(".skillstore-backup-ticket code").innerText(), historical);
      assert.equal(reads, 1);
      assert.equal(writes, 0);
      assert.equal(await button(view, "Check Skillstore receipt").count(), 0);
      assert.equal(await button(view, "Review same selection again").count(), 0);
      await screenshot(page, scenario);
    }
    assert.deepEqual(errors, []);
    console.log("PASS browser " + scenario);
  } finally {
    await context.close();
  }
}

async function main() {
  accessKey = fs.readFileSync(path.join(root, "key"), "utf8").trim();
  assert.equal(new URL(origin).hostname, "127.0.0.1");
  const browser = await playwright[engine].launch(engine === "chromium" ? {
    chromiumSandbox: true, executablePath: process.env.CHROMIUM,
  } : {});
  try {
    let sandboxAttested = false;
    if (engine === "chromium") {
      const sandbox = await browser.newPage({ viewport });
      await sandbox.goto("chrome://sandbox");
      const state = await sandbox.locator("body").innerText();
      assert.match(state, /Seccomp-BPF sandbox\s+Yes/);
      assert.match(state, /adequately sandboxed/i);
      sandboxAttested = true;
      await sandbox.close();
    }
    const scenario = process.env.MANAGER_BACKUP_SCENARIO;
    if (["later-terminal", "later-partial", "later-delayed-success", "later-superseded",
      "later-source-changed", "later-mixed"].includes(scenario)) {
      await laterAttemptRegression(browser, scenario);
      return;
    }
    if (["offline-new", "offline-new-unmarked-lookup", "offline-existing", "late-unmarked"].includes(scenario)) {
      await preadmissionRegression(browser, scenario);
      return;
    }
    if (["reject-stale-review", "existing-ticket", "recorded-refusal", "removed-bookmark", "removed-bookmark-offline"].includes(scenario)) {
      await recoveryRegression(browser, scenario);
      return;
    }
    const errors = [];
    if (scenario === "browser-restart") {
      const before = JSON.parse(fs.readFileSync(path.join(output, "browser.json"), "utf8"));
      assert.equal(before.engine, engine);
      assert.deepEqual(before.viewport, viewport);
      assert.match(before.localTicket, /^[0-9a-f-]{36}$/);
      const restarted = await isolation(browser, { colorScheme: "light" }, errors);
      await signIn(restarted.page);
      await activityReceipt(restarted.page, restarted.page.locator(".skillstore-backup"), before.localTicket);
      await assertReceipt(restarted.page, "local", before.localTicket);
      await screenshot(restarted.page, "after-manager-restart");
      await restarted.context.close();
      assert.deepEqual(errors, [], "browser page errors after Manager restart");
      fs.writeFileSync(path.join(output, "browser-restart.json"), JSON.stringify({
        engine, version: browser.version(), viewport, sandboxAttested, reopenedHistoricalReceipt: true,
      }, null, 2) + "\n");
      console.log(`PASS ${engine} ${viewport.width}×${viewport.height}: exact Activity receipt reopened after Manager restart`);
      return;
    }
    const local = await isolation(browser, { colorScheme: "light" }, errors);
    await signIn(local.page);
    const servedAssets = {};
    for (const file of ["skillstore-backup.js", "skillstore-backup.css"]) {
      const response = await local.page.request.get(origin + "/" + file, { maxRedirects: 0 });
      assert.equal(response.status(), 200);
      servedAssets[file] = createHash("sha256").update(await response.body()).digest("hex");
    }
    const ticket = await localJourney(local.page);
    await local.context.close();
    const fresh = await isolation(browser, { colorScheme: "light" }, errors);
    await signIn(fresh.page);
    await activityReceipt(fresh.page, fresh.page.locator(".skillstore-backup"), ticket);
    await screenshot(fresh.page, "local-reopened-activity");
    const postReadbackStatus = await reapprovalJourney(fresh.page);
    await fresh.context.close();
    const remote = await isolation(browser, { colorScheme: "dark", hasTouch: true }, errors);
    await signIn(remote.page);
    await remoteJourney(remote.page);
    await sessionInvalidation(remote.page);
    await remote.context.close();
    assert.deepEqual(errors, [], "browser page errors");
    fs.writeFileSync(path.join(output, "browser.json"), JSON.stringify({
      engine, version: browser.version(), viewport, sandboxAttested, servedAssets, localTicket: ticket, postReadbackStatus,
      coverage: ["setup", "discovery", "unenrolled sibling", "exact local and SSH selection", "readback after lost HTTP acknowledgement",
        "explicit registry readback and immutable reapproval", "stale preview and session invalidation", "late Activity refresh", "keyboard", "touch", "light", "dark", "enlarged text", ...(engine === "chromium" ? ["200% touch zoom"] : []), "fresh-session Activity receipt"],
    }, null, 2) + "\n");
    console.log(`PASS ${engine} ${browser.version()} ${viewport.width}×${viewport.height}: installed Manager backup and exact receipt journeys`);
  } finally {
    await browser.close();
  }
}

main().catch((error) => {
  const message = accessKey ? error.message.split(accessKey).join("[redacted]") : error.message;
  console.error(message);
  process.exitCode = 1;
});
