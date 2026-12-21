// Run against an installed Manager in a private Linux fixture with Node 22+ and Playwright.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { createInterface } = require("node:readline");
const { DatabaseSync } = require("node:sqlite");
const playwright = require("playwright");

const engine = process.env.MANAGER_BROWSER || "chromium";
const baseline = process.env.VISUAL_BASELINE === "1";
const output = process.env.VISUAL_OUTPUT_DIR;
const root = fs.mkdtempSync(path.join(os.tmpdir(), "manager-visual-"));
const secret = randomBytes(32).toString("hex");
const write = (file, data) => fs.writeFileSync(path.join(root, file), data, { mode: 0o600 });
const measurements = [];
let browser, manager;

function fixture() {
  write("key", secret);
  for (const [where, name] of [
    ["hermes", "Node Default"],
    ["hermes/profiles/cinder", "Shared Ω Name"],
    ["hermes/profiles/ember", "Shared Ω Name"],
  ]) {
    fs.mkdirSync(path.join(root, where), { recursive: true });
    write(where + "/config.yaml", "# synthetic profile marker\n");
    write(where + "/profile.yaml", "display_name: " + JSON.stringify(name) + "\n");
  }
  write("workboard.json", "{}\n");
  const entries = [
    { id: "workboard", kind: "workboard", path: root + "/workboard.json", agents: ["atlas"] },
    { id: "router", kind: "router", path: root + "/missing.json", agents: ["atlas-east"] },
    { id: "user.cinder", kind: "hermes", path: root + "/hermes/profiles/cinder", agents: ["cinder"] },
    ...Array.from({ length: 37 }, (_, n) => ({
      id: "tool-" + String(n + 1).padStart(2, "0"),
      kind: "home",
      agents: ["worker-" + (n + 1)],
      path: root + "/workboard.json",
    })),
  ];
  write("north.toml", [
    'id = "north"',
    '[[hermes_root]]\nid = "user"\npath = ' + JSON.stringify(root + "/hermes"),
    ...entries.map((entry) => [
      "[[resource]]", ...Object.entries(entry).map(([name, value]) => name + " = " + JSON.stringify(value)),
    ].join("\n")),
  ].join("\n\n"));
  write("fleet.toml", [
    '[[machine]]\nid = "north"\ngroup = "west"\nlocal = ' + JSON.stringify(root + "/north.toml"),
    '[[machine]]\nid = "south"\ngroup = "east"\nlocal = ' + JSON.stringify(root + "/south.toml"),
  ].join("\n\n"));
}

async function main() {
  fixture();
  manager = spawn(process.env.MANAGER_BIN, ["serve", root, "--port", "0"], {
    stdio: ["ignore", "pipe", "inherit"],
  });
  const lines = createInterface({ input: manager.stdout });
  let origin;
  try {
    [origin] = await once(lines, "line", { signal: AbortSignal.timeout(5000) });
    assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
  } finally {
    lines.close();
  }
  const inventory = await fetch(origin + "/api/fleet", { headers: { Authorization: "Bearer " + secret } });
  assert.equal(inventory.status, 200);
  const data = await inventory.json();
  assert.equal(data[0].resources.length, 40);
  assert.equal(data[1].online, false);
  const db = new DatabaseSync(path.join(root, "activity.db"));
  const insert = db.prepare("INSERT INTO activity (ticket, time, node, id, revision, action, outcome) VALUES (?, ?, ?, ?, ?, ?, ?)");
  for (const [index, outcome] of ["passed", "failed", "unknown"].entries()) {
    insert.run("00000000-0000-4000-8000-" + String(index).padStart(12, "0"),
      1730000000 + index, "north", "workboard", "a".repeat(64), "check", outcome);
  }
  db.close();

  browser = await playwright[engine].launch(engine === "chromium" ? {
    executablePath: process.env.CHROMIUM,
    chromiumSandbox: true,
  } : {});
  for (const [width, height] of [[1440, 900], [768, 900], [390, 844], [320, 740], [320, 400]]) {
    const context = await browser.newContext({ viewport: { width, height }, hasTouch: width < 500 && engine !== "firefox" });
    try {
      await journey(context, origin, width, height);
    } finally {
      await context.close();
    }
  }
  if (output) fs.writeFileSync(path.join(output, "measurements.json"), JSON.stringify({
    engine,
    browser: browser.version(),
    measurements,
  }, null, 2) + "\n");
  console.log(`PASS: ${engine} ${browser.version()}, desktop/tablet/phone/short UI; scoped Hermes read, recovery, no POSTs or errors`);
}

async function journey(context, origin, width, height) {
  const page = await context.newPage();
  page.setDefaultTimeout(6500);
  const posts = [], errors = [];
  page.on("pageerror", (error) => errors.push(String(error)));
  await context.route("**/*", (route) => {
    const request = route.request();
    if (request.method() === "POST" && new URL(request.url()).pathname !== "/api/owner/legacy-login") posts.push(new URL(request.url()).pathname);
    return new URL(request.url()).origin === origin ? route.continue() : route.abort();
  });
  const button = (name) => page.getByRole("button", { name, exact: true });
  const inspect = (name) => page.getByRole("button", { name, exact: true }).first();
  const content = page.locator("#content");
  const toggle = page.getByRole("button", { name: /^Filters(?: \(\d+\))?$/ });
  const menu = button("Menu");
  const focus = (locator) => locator.evaluate((element) => element === document.activeElement);
  const ready = () => page.waitForFunction(() => !document.querySelector("#refresh").disabled);
  const capture = async (name, action) => {
    const snapshot = await page.evaluate(() => ({
      viewport: [innerWidth, innerHeight],
      pageWidth: document.documentElement.scrollWidth,
      chromeHeight: document.querySelector("#shell aside").getBoundingClientRect().height,
      scrollY,
      headingFocusVisible: document.querySelector("#title").matches(":focus-visible"),
      palette: {
        background: getComputedStyle(document.documentElement).backgroundColor,
        foreground: getComputedStyle(document.documentElement).color,
      },
    }));
    if (action) snapshot.action = await action.boundingBox();
    measurements.push({ name, ...snapshot });
    assert.equal(snapshot.pageWidth, width, name + " has horizontal overflow");
    if (output) await page.screenshot({ path: path.join(output, `${name}-${width}x${height}.png`) });
    return snapshot;
  };
  async function navigate(name) {
    if (await menu.isVisible() && await menu.getAttribute("aria-expanded") === "false") {
      if (width === 390 && engine !== "firefox") await menu.tap();
      else await menu.press("Enter");
    }
    await button(name).press("Enter");
    assert(await focus(page.locator("#title")), "the current view heading receives focus");
  }
  async function refresh() {
    await button("Refresh").press("Enter");
    await ready();
  }

  await page.goto(origin);
  const key = page.getByLabel("Access key");
  assert.equal(await key.getAttribute("type"), "password");
  const login = await capture("login", button("Sign in"));
  if (!baseline) {
    assert(login.action.y + login.action.height <= height);
    const icon = page.locator('link[rel="icon"]');
    assert.equal(await icon.getAttribute("href"), "/mark.svg");
    const response = await page.request.get(origin + "/mark.svg");
    assert.equal(response.status(), 200);
    assert.match(response.headers()["content-type"], /^image\/svg\+xml\b/);
    const matchesMasthead = await page.evaluate(({ icon, readme }) => {
      const parse = (source) => new DOMParser().parseFromString(source, "image/svg+xml");
      const drawing = (group) => Array.from(group.querySelectorAll("*"), (shape) => [
        shape.localName,
        Array.from(shape.attributes, ({ name, value }) => [name, value]).sort(),
      ]);
      const readmeMark = parse(readme).querySelector('g[transform="translate(787 26) scale(3.5)"]');
      return JSON.stringify(drawing(parse(icon).documentElement)) === JSON.stringify(drawing(readmeMark));
    }, {
      icon: await response.text(),
      readme: fs.readFileSync(path.join(__dirname, "../assets/masthead.svg"), "utf8"),
    });
    assert(matchesMasthead, "the installed favicon must use the README mark");
    const mark = page.locator("#signin .mark");
    assert.equal(await mark.evaluate((image) => image.naturalWidth), 32);
  }
  if (width === 320 && height === 400) {
    await key.focus();
    await capture("login-focused", key);
    assert(await focus(key));
    if (!baseline) assert.equal(await key.evaluate((element) => getComputedStyle(element).fontSize), "16px");
    return;
  }
  if (width === 1440) {
    await key.fill("synthetic-invalid-key");
    await key.press("Enter");
    await page.getByText("Access key not accepted.", { exact: true }).waitFor();
    assert(await focus(key));
    const failure = await capture("login-refused", button("Sign in"));
    if (!baseline) assert(Math.abs(login.action.y - failure.action.y) <= 1);
  }
  await key.fill(secret);
  if (width === 1440) await button("Sign in").click();
  else await key.press("Enter");
  await page.locator("#shell").waitFor();
  await ready();
  const overview = await capture("overview", inspect("Inspect machine south"));
  if (!baseline && width < 500) {
    assert(overview.chromeHeight <= 66);
    assert(overview.action.y + overview.action.height <= height);
    assert(overview.action.height >= 44);
    await menu.press("Enter");
    assert.equal(await menu.getAttribute("aria-expanded"), "true");
    await capture("mobile-menu");
    await button("Agents").press("Escape");
    assert(await focus(menu));
    assert.equal(await menu.getAttribute("aria-expanded"), "false");
    await toggle.press("Enter");
  }
  if (width === 320) {
    const group = page.getByRole("combobox", { name: "Group", exact: true });
    await group.selectOption("west");
    if (!baseline) {
      await group.press("Escape");
      assert.equal(await toggle.getAttribute("aria-expanded"), "false");
      assert(await focus(toggle));
      assert.equal(await toggle.textContent(), "Filters (1)");
      await capture("filters-active");
    }
    await button("Clear filters").press("Enter");
    assert(await focus(page.locator("#query")));
    await page.getByRole("button", { name: "Next page", exact: true }).press("Enter");
    await content.getByText("37–41 of 41", { exact: true }).waitFor();
    await page.getByRole("button", { name: "Previous page", exact: true }).press("Enter");
  }
  await navigate("Agents");
  const agents = await capture("agents", inspect("Inspect agent atlas"));
  if (!baseline && width < 500) assert(agents.action.y + agents.action.height <= height);
  await inspect("Inspect agent atlas").press("Enter");
  await capture("agent-detail");
  await button("Back to agents").press("Enter");
  await inspect("Inspect agent atlas").waitFor();
  assert(await focus(inspect("Inspect agent atlas")));
  await navigate("Machines");
  await capture("machines");
  await navigate("Hermes");
  const machine = page.getByRole("combobox", { name: "Machine", exact: true });
  await machine.selectOption("north");
  const panel = page.getByRole("region", { name: "Hermes profile discovery" });
  const profile = panel.getByRole("combobox", { name: "Discovered profile" });
  for (const option of ["Shared Ω Name (cinder) · Registered", "Shared Ω Name (ember) · Discovered"])
    await profile.getByRole("option", { name: option, exact: true }).waitFor({ state: "attached" });
  if (!baseline) {
    assert.deepEqual(await profile.locator("optgroup").evaluateAll((groups) => groups.map((group) => group.label)),
      ["Already registered", "Available to register"]);
  }
  await profile.selectOption("cinder");
  await panel.getByText("Current policy resources: user.cinder.", { exact: true }).waitFor();
  await capture("hermes-registered");
  if (!baseline) {
    const registered = panel.getByRole("button", { name: "Inspect resource north / user.cinder" });
    await registered.waitFor();
    if (width === 320) {
      await registered.focus();
      await capture("hermes-registered-inspection", registered);
    }
  }
  await profile.selectOption("ember");
  const review = panel.getByText("Review policy addition", { exact: true });
  const previewApi = "**/api/hermes/north/user/ember";
  if (width === 320 && !baseline) {
    const offline = (route) => route.fulfill({ status: 503 });
    await page.route(previewApi, offline);
    await review.press("Enter");
    const failure = panel.getByText("The policy addition is unavailable.", { exact: false });
    await failure.scrollIntoViewIfNeeded();
    assert(await focus(review));
    await capture("hermes-review-unavailable");
    await review.press("Enter");
    await page.unroute(previewApi, offline);
  }
  await review.press("Enter");
  const draft = panel.getByLabel("Policy addition");
  assert.match(await draft.inputValue(), /id = "user\.ember"/);
  await capture("hermes-available");
  if (width < 500) {
    await draft.scrollIntoViewIfNeeded();
    await capture("hermes-policy-addition", draft);
  }

  await navigate("Activity");
  const receipt = content.locator("summary").first();
  await receipt.press("Enter");
  await capture("activity-receipt");
  assert(await focus(receipt));
  await navigate("Setup");
  await capture("setup", button("Build instructions"));
  await page.getByRole("combobox", { name: "Task", exact: true }).selectOption("hermes");
  await page.getByLabel("Machine ID", { exact: true }).fill("north");
  await page.getByText("This helper supports display names and check-policy.", { exact: true }).waitFor();
  await page.getByLabel("Profile, Home or file (optional)", { exact: true }).fill("/srv/hermes/profiles/ember");
  await button("Build instructions").press("Enter");
  await page.locator("#plan pre").first().waitFor();
  await page.locator("#plan").scrollIntoViewIfNeeded();
  await capture("setup-instructions");
  if (!baseline && width === 390) {
    await page.emulateMedia({ colorScheme: "dark" });
    await navigate("Overview");
    await capture("overview-dark");
    await navigate("Activity");
    await capture("activity-dark");
    await page.emulateMedia({ colorScheme: "light" });
  }
  await navigate("Overview");
  const query = page.locator("#query");
  assert.equal(await page.locator("#machine").inputValue(), "north");
  await button("Clear filters").press("Enter");
  await query.fill("no matches for this query");
  await content.getByText("No matching resources reported.", { exact: true }).waitFor();
  await capture("overview-empty");
  await query.fill("");
  await page.route("**/api/fleet", (route) => route.fulfill({ status: 503 }));
  await refresh();
  await page.locator("#notice").filter({ hasText: "Unavailable: agent inventory." }).waitFor();
  await capture("overview-unavailable");
  await page.unroute("**/api/fleet");
  await refresh();
  await inspect("Inspect machine south").waitFor();
  if (!baseline && width === 768) {
    await page.evaluate(() => { document.documentElement.style.fontSize = "30px"; });
    await capture("overview-text-200");
    await navigate("Setup");
    await capture("setup-text-200");
    await page.evaluate(() => { document.documentElement.style.fontSize = ""; });
  }
  if (await menu.isVisible()) await menu.press("Enter");
  await button("Sign out").press("Enter");
  assert(await focus(key));
  assert.deepEqual(posts, baseline ? [] : ["/api/owner/logout"]);
  assert.deepEqual(errors, []);
}

main().catch((error) => { console.error(error); process.exitCode = 1; }).finally(async () => {
  try {
    await browser?.close();
    if (manager && manager.exitCode === null && manager.signalCode === null) {
      const exit = once(manager, "exit", { signal: AbortSignal.timeout(5000) });
      manager.kill();
      await exit;
    }
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
