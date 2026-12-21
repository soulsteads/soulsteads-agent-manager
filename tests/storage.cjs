"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const playwright = require("playwright");

const root = process.argv[2];
const origin = process.argv[3];
const artifact = process.env.STORAGE_OUTPUT;
const engine = process.env.STORAGE_BROWSER || "chromium";
const key = fs.readFileSync(path.join(root, "key"), "utf8");
const hostPins = path.join(root, "known_hosts");
const correctPin = fs.readFileSync(hostPins, "utf8");
const wrongPin = correctPin.split(" ")[0] + " " +
  fs.readFileSync(path.join(root, "client.pub"), "utf8").trim().split(" ").slice(0, 2).join(" ") + "\n";
let browser;
const sampleSizes = [[1440,900],[768,900],[390,844],[320,740]];
const outcomes = [];
function deferred() {
  let resolve;
  const promise = new Promise(settle => { resolve = settle; });
  return { promise, resolve };
}
async function run([width,height]) {
  const context = await browser.newContext({ viewport: {width,height}, hasTouch: width <= 390 && engine !== "firefox" });
  const page = await context.newPage();
  page.setDefaultTimeout(7500);
  const problems = [];
  const writes = [];
  page.on("pageerror", error => problems.push(error.message));
  page.on("request", request => {
    if (request.method() === "POST" && new URL(request.url()).pathname !== "/api/owner/legacy-login") writes.push(new URL(request.url()).pathname);
  });
  const button = (name) => page.getByRole("button", {name, exact:true});
  const heading = (name) => page.getByRole("heading", {name, exact:true});
  const storage = page.getByRole("region", {name:"Storage", exact:true});
  const group = storage.getByRole("combobox", {name:"Group", exact:true});
  const machine = storage.getByRole("combobox", {name:"Machine", exact:true});
  const sort = storage.getByRole("combobox", {name:"Sort by", exact:true});
  const local = storage.locator('article[data-disk="fixture-local/data"]');
  const remote = storage.locator('article[data-disk="fixture-remote/application"]');
  const checkButton = button("Check storage");
  const search = storage.getByRole("searchbox", {name:"Filesystem", exact:true});
  const longMachine = "fixture-remote-west-region-primary-storage-and-workspace-host";
  const focused = (control) => control.evaluate(element => element === document.activeElement);
  async function holdResponse(url, run, status) {
    const started = deferred(), release = deferred();
    const hold = async (route) => {
      const response = status ? {status} : {response: await route.fetch()};
      started.resolve();
      await release.promise;
      await route.fulfill(response);
    };
    await page.route(url, hold);
    try {
      await run(started.promise, release.resolve);
    } finally {
      release.resolve();
      await page.unroute(url, hold);
    }
  }
  async function navigate(name, touch = false) {
    const menu = button("Menu");
    if (await menu.isVisible()) {
      if (touch) await menu.tap(); else await menu.press("Enter");
    }
    if (touch) await button(name).tap();
    else if (width === 1440) await button(name).click();
    else await button(name).press("Enter");
    await heading(name).waitFor();
  }
  async function capture(label, extra = {}) {
    const documentWidth = await page.evaluate(() => document.documentElement.scrollWidth);
    assert.equal(documentWidth, width, label + " should not overflow");
    if (artifact) await page.screenshot({path:path.join(artifact, `${label}-${width}x${height}.png`)});
    outcomes.push({label, width, height, documentWidth, ...extra});
  }
  async function selectedLabel(control, expected) {
    const dimensions = await control.evaluate(select => {
      const css = getComputedStyle(select);
      const ctx = document.createElement("canvas").getContext("2d");
      ctx.font = `${css.fontWeight} ${css.fontSize} ${css.fontFamily}`;
      const text = select.selectedOptions[0].text;
      const textWidth = ctx.measureText(text).width;
      const available = select.clientWidth - parseFloat(css.paddingInlineStart) - parseFloat(css.paddingInlineEnd);
      return {text, textWidth, available};
    });
    assert.equal(dimensions.text, expected);
    assert(dimensions.textWidth <= dimensions.available,
      `${expected} needs ${dimensions.textWidth}px of ${dimensions.available}px available`);
    return dimensions;
  }
  async function check() {
    await checkButton.press("Enter");
    await checkButton.waitFor();
  }
  try {
    if (width === 320) {
      await page.route("**/api/storage", async route => {
        const response = await route.fetch();
        const rows = await response.json();
        rows.push({id: longMachine, checked_at: Date.now(), volumes: [], transport: "ssh", reachable: true});
        await route.fulfill({response, json: rows});
      }, {times: 1});
    }
    await page.goto(origin);
    await page.getByLabel("Access key").fill(key);
    await button("Sign in").press("Enter");
    await heading("Overview").waitFor();
    await navigate("Storage", width === 390 && engine !== "firefox");
    await remote.getByText("Critical", {exact:true}).waitFor();
    await local.getByText("Also enrolled as Workspace alias", {exact:true}).waitFor();
    assert.equal(await storage.getByRole("heading", {name:"Workspace alias",exact:true}).count(),0);
    await storage.getByText("Last checked", {exact:false}).first().waitFor();
    const rectangle = await remote.boundingBox();
    const gauge = await remote.locator(".disk-bar").boundingBox();
    assert(gauge.y + gauge.height < height, "first filesystem gauge should fit in the first viewport");
    assert.equal(await storage.getByText("Archive mount", {exact:true}).count(),1);
    assert.equal(await storage.locator('article[data-disk="fixture-local/archive"] .disk-bar').count(),0);
    assert(!/\/volumes\/|identity|definition/.test(await storage.innerText()));
    await capture("storage", {firstCardY:rectangle.y, firstGaugeBottom:gauge.y + gauge.height});

    if (width <= 390) {
      const defaults = [await selectedLabel(group, "All groups"),
        await selectedLabel(machine, "All"), await selectedLabel(sort, "Pressure")];
      await machine.selectOption("fixture-remote");
      await remote.waitFor();
      assert.equal(await local.count(), 0);
      const selectedMachine = await selectedLabel(machine, "fixture-remote");
      await capture("selected-pressure", {labels: [selectedMachine, defaults[2]]});
      await sort.selectOption("machine");
      await machine.focus();
      await page.keyboard.press("Tab");
      assert(await focused(search));
      await page.keyboard.press("Tab");
      assert(await focused(sort));
      const selectedSort = await selectedLabel(sort, "Machine name");
      await capture("selected-machine-name", {labels: [selectedMachine, selectedSort]});
      await machine.selectOption("");
      assert.equal(await local.count(), 1);
      assert.match(await storage.locator(".disk-results article").first().getAttribute("data-disk"), /^fixture-local\//);
      await sort.selectOption("pressure");
      assert.equal(await storage.locator(".disk-results article").first().getAttribute("data-disk"), "fixture-remote/application");
      if (width === 320) {
        await machine.selectOption(longMachine);
        const scope = page.locator("#scope");
        assert.equal(await scope.innerText(), longMachine);
        assert(await scope.evaluate(node => {
          const range = document.createRange();
          range.selectNodeContents(node);
          const lines = [...range.getClientRects()];
          return lines.length > 1 && lines.every(rect => rect.left >= 0 && rect.right <= innerWidth);
        }), "the full scope should wrap visibly at 320px");
        await capture("selected-long-machine");
        await machine.selectOption("");
      }
    }

    await group.selectOption("servers");
    await remote.waitFor();
    assert.equal(await local.count(),0);
    await machine.selectOption("fixture-remote");
    assert.match(await page.locator("#scope").innerText(), /servers \/ fixture-remote/);
    await group.selectOption("workstations");
    await local.waitFor();
    assert.equal(await remote.count(),0);
    assert.equal(await machine.inputValue(),"");
    const history = local.locator("summary").first();
    await history.press("Enter");
    await local.getByText("Recorded readings", {exact:false}).waitFor();
    assert(await history.evaluate(e => e === document.activeElement));
    await history.scrollIntoViewIfNeeded();
    await capture("history");
    const readings = local.getByText("Recorded readings", {exact:false});
    await readings.press("Enter");
    await local.getByRole("list").waitFor();
    assert((await local.getByRole("listitem").count()) >= 3);
    await history.press("Enter");

    if (width === 320) {
      await group.selectOption("servers");
      const remoteCheck = "**/api/storage/fixture-remote";
      const checking = button("Checking…");
      const checkCount = writes.length;
      await holdResponse(remoteCheck, async (started, release) => {
        const position = await checkButton.boundingBox();
        await checkButton.press("Enter");
        await started;
        assert(await focused(checking));
        assert.equal(await checking.getAttribute("aria-disabled"), "true");
        assert.equal((await checking.boundingBox()).x, position.x);
        await page.keyboard.press("Enter");
        await page.keyboard.press("Space");
        assert(await focused(checking));
        await capture("check-pending-focus");
        release();
        await checkButton.waitFor();
        assert(await focused(checkButton));
      });
      assert.equal(writes.length, checkCount + 1, "pending Check should submit only once");

      await holdResponse(remoteCheck, async (started, release) => {
        await checkButton.press("Enter");
        await started;
        await group.selectOption("workstations");
        await local.waitFor();
        await search.focus();
        release();
        await checkButton.waitFor();
        assert(await focused(search));
        assert.equal(await remote.count(),0);
        assert.equal(await group.inputValue(),"workstations");
      });

      await group.selectOption("servers");
      const historyUrl = "**/api/storage/fixture-remote/application/history";
      const remoteSummary = remote.locator("summary").first();
      const retry = remote.getByRole("button", {name:"Retry history", exact:true});
      const unavailable = remote.getByText("History unavailable.", {exact:true});
      const recorded = remote.getByText("Recorded readings", {exact:false});
      async function failHistory() {
        const failure = route => route.fulfill({status:503});
        await page.route(historyUrl, failure);
        try {
          await remoteSummary.press("Enter");
          await retry.waitFor();
        } finally {
          await page.unroute(historyUrl, failure);
        }
      }
      await failHistory();
      await holdResponse(historyUrl, async (started, release) => {
        const retryNode = await retry.elementHandle();
        await retry.press("Enter");
        await started;
        assert(await focused(retry));
        assert.equal(await retry.getAttribute("aria-disabled"), "true");
        release();
        await unavailable.waitFor();
        assert(await retryNode.evaluate(element => element === document.activeElement));
        await retryNode.dispose();
        await capture("history-retry-focus");
      }, 503);
      await retry.press("Enter");
      await recorded.waitFor();
      assert(await focused(remoteSummary));
      await capture("history-recovered-focus");

      await remoteSummary.press("Enter");
      await check();
      await failHistory();
      await holdResponse(historyUrl, async (started, release) => {
        await retry.press("Enter");
        await started;
        await search.focus();
        release();
        await recorded.waitFor();
        assert(await focused(search));
      });
      await remoteSummary.press("Enter");

      await group.selectOption("servers");
      try {
        fs.writeFileSync(hostPins, wrongPin, {mode:0o600});
        await check();
        await remote.getByText("Last known", {exact:true}).waitFor();
        assert.equal(await remote.getByText("Critical", {exact:true}).count(),0);
        assert(await remote.locator(".disk-bar").isVisible());
        await page.evaluate(() => window.scrollTo(0,0));
        await capture("offline");
      } finally {
        fs.writeFileSync(hostPins, correctPin, {mode:0o600});
      }
      await check();
      await remote.getByText("Critical", {exact:true}).waitFor();
      await page.emulateMedia({colorScheme:"dark"});
      await page.evaluate(() => window.scrollTo(0,0));
      await capture("dark");
      await page.emulateMedia({colorScheme:"light"});
      await button("Set up storage").press("Enter");
      await heading("Setup").waitFor();
      await page.getByText("3 · Validate and check storage", {exact:true}).waitFor();
      assert.match(await page.locator("#plan pre").innerText(), /\[\[storage\]\]/);
      await capture("enrollment");
      await page.goBack();
      await heading("Storage").waitFor();
      assert.equal(await group.inputValue(),"servers");
      await navigate("Machines");
      await button("Inspect machine fixture-local").press("Enter");
      await button("View storage").press("Enter");
      assert.equal(await machine.inputValue(),"fixture-local");
      assert.equal(await remote.count(),0);
    }
    assert(writes.every(url => /^\/api\/storage\/(fixture-local|fixture-remote)$/.test(url)));
    assert.deepEqual(problems,[]);
  } finally {
    await context.close();
  }
}
async function firstVisit() {
  const page = await browser.newPage({ viewport: {width:320,height:740} });
  const posted = [];
  page.on("request", request => {
    if (request.method() === "POST" && new URL(request.url()).pathname !== "/api/owner/legacy-login") posted.push(new URL(request.url()).pathname);
  });
  const button = name => page.getByRole("button", {name,exact:true});
  await page.goto(origin);
  await page.getByLabel("Access key").fill(key);
  await button("Sign in").press("Enter");
  await button("Refresh").waitFor();
  assert.deepEqual(posted,[]);
  await button("Menu").press("Enter");
  await button("Storage").press("Enter");
  await page.getByText("Check complete", {exact:false}).waitFor();
  await page.getByRole("heading", {name:"Agent workspaces",exact:true}).waitFor();
  await page.getByRole("heading", {name:"Application data",exact:true}).waitFor();
  assert.deepEqual(posted.sort(),["/api/storage/fixture-local","/api/storage/fixture-remote"]);
  await page.close();
  console.log("PASS Storage first visit automatically checked each enrolled machine once without a separate click");
}
async function main() {
  browser = await playwright[engine].launch(engine === "chromium" ?
    {executablePath:process.env.CHROMIUM, chromiumSandbox:true} : {});
  if (process.env.STORAGE_FIRST_VISIT === "1") {
    await firstVisit();
    return;
  }
  for (const size of sampleSizes) await run(size);
  if (artifact) fs.writeFileSync(path.join(artifact,"browser.json"), JSON.stringify({engine, version:browser.version(), outcomes},null,2));
  console.log("PASS Storage", engine, browser.version(), "four widths, scopes, keyboard, history, actual helper loss/readback, dark mode and no service actions");
}
main().catch(error=>{console.error(error);process.exitCode=1;}).finally(async()=>{
  await browser?.close();
});
