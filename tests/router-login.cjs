"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const { chromium } = require("playwright");

const [manager, router, credentials] = process.argv.slice(2);
const [managerKey, passphrase, routerKey] = fs.readFileSync(credentials, "utf8").trimEnd().split("\n");

async function run() {
  const browser = await chromium.launch({
    executablePath: process.env.CHROMIUM_BIN || undefined,
    chromiumSandbox: process.env.CHROMIUM_FIXTURE_NO_SANDBOX !== "1",
  });
  try {
    for (const viewport of [{width: 1280, height: 800}, {width: 390, height: 814}]) {
      const context = await browser.newContext({viewport});
      const page = await context.newPage();
      page.setDefaultTimeout(15000);
      let redeemed = 0;
      let usedTicket;
      const leak = [];
      page.on("request", request => {
        if ((request.postData() || "").includes(routerKey)
          || request.url().includes(routerKey)
          || JSON.stringify(request.headers()).includes(routerKey)) leak.push("request");
        if (request.url() === router + "/dashboard/login/manager/redeem") {
          redeemed++;
          usedTicket = request.postData();
        }
      });
      page.on("pageerror", () => leak.push("page exception"));
      const button = name => page.getByRole("button", {name, exact: true});
      const go = async name => {
        if (!await button(name).isVisible() && await button("Menu").isVisible())
          await button("Menu").click();
        await button(name).click();
      };
      await page.goto(manager);
      await page.getByLabel("Access key").fill(managerKey);
      await button("Sign in").click();
      await page.getByRole("heading", {name: "Overview", exact: true}).waitFor();
      await go("Applications");
      const launch = page.getByRole("link", {name: /Open Model Router/});
      await launch.click();
      await page.getByText(/Unlock Vault before opening Model Router/).waitFor();
      assert.equal(redeemed, 0);
      await go("Vault");
      await page.getByLabel("Vault passphrase").fill(passphrase);
      await button("Unlock vault").click();
      await page.getByText("Vault unlocked.", {exact: true}).waitFor();
      await go("Applications");
      await Promise.all([page.waitForURL(router + "/dashboard"), launch.click()]);
      assert.equal(redeemed, 1);
      const replay = await fetch(router + "/dashboard/login/manager/redeem", {
        method: "POST",
        headers: {Origin: manager, "Content-Type": "application/x-www-form-urlencoded"},
        body: usedTicket,
      });
      assert.equal(replay.status, 401, "launch ticket was reusable");
      const status = await page.evaluate(async () => (await fetch("/dashboard/status")).status);
      assert.equal(status, 200, "Router dashboard received no authenticated session");
      const cookies = await context.cookies(router + "/dashboard");
      const session = cookies.find(cookie => cookie.name === "soulsteads_router_dashboard");
      assert(session?.httpOnly && session.secure && session.sameSite === "Strict");
      assert(!cookies.some(cookie => cookie.value.includes(routerKey)));
      assert(!page.url().includes("?") && !page.url().includes("#"));
      assert(!await page.evaluate(key => JSON.stringify([document.body.innerText,
        {...localStorage}, {...sessionStorage}]).includes(key), routerKey));
      assert.deepEqual(leak, []);
      await context.close();
    }
  } finally {
    await browser.close();
  }
}

run().then(() => console.log("PASS real Manager-to-Router Chromium launch at desktop and mobile widths"))
  .catch(error => { console.error(error); process.exitCode = 1; });
