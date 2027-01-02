// Opt-in Linux acceptance test. Requires Docker, ssh-keygen, Chromium and Playwright.
// Set ALL_PACKAGES=1 to include all eight pinned releases and their receipt checks.
// Only the generated container has a setup login. No existing SSH host is used.
"use strict";
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { createHash, randomBytes } = require("node:crypto");
const { once } = require("node:events");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { chromium } = require("playwright");

const fixture = `set -eu
export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -qqy --no-install-recommends openssh-server python3
useradd -m -s /bin/bash -g users operator
usermod -p '*' operator
install -d -m 700 -o operator -g users /home/operator/.ssh
install -m 600 -o operator -g users /tmp/setup.pub /home/operator/.ssh/authorized_keys
install -d -m 700 -o operator -g users /run/user/$(id -u operator)
mkdir -p /run/sshd
/usr/sbin/sshd -o PasswordAuthentication=no -o AuthenticationMethods=publickey -o PermitRootLogin=no -o DisableForwarding=yes -o AllowUsers=operator
`;

// Keep Docker isolated. The remote helper only sees this synthetic Engine API.
const engine = `import http.server, json, os, socketserver
uid = os.getuid()
cid = "a" * 64
time = "2026-01-01T00:00:00Z"
data = {
    "/version": {"ApiVersion": "1.44", "MinAPIVersion": "1.24"},
    "/v1.44/info": {"ID": "fixture"},
    "/v1.44/containers/json": [{"Id": cid}],
    "/v1.44/containers/" + cid + "/json": {
        "Id": cid, "Name": "/demo", "Image": "sha256:" + "b" * 64,
        "Config": {"Image": "demo:test"}, "Created": time,
        "State": {"Status": "exited", "StartedAt": time, "FinishedAt": time}
    }
}
class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args): pass
    def do_GET(self):
        body = json.dumps(data[self.path.split("?")[0]]).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
socketserver.UnixStreamServer(f"/run/user/{uid}/docker.sock", Handler).serve_forever()
`;

async function main() {
  const expected = process.env.MANAGER_HELPER_SHA256;
  assert.match(expected || "", /^[a-f0-9]{64}$/, "Provide the independently reviewed build manifest digest");
  assert(createHash("sha256").update(fs.readFileSync(process.env.MANAGER_BIN)).digest("hex") === expected,
    "Manager does not match the reviewed build");
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "manager-setup-"));
  const file = name => path.join(root, name);
  const write = (name, value) => fs.writeFileSync(file(name), value, { mode: 0o600 });
  const docker = (...args) => execFileSync("docker", args, { encoding: "utf8" }).trim();
  let container, manager, browser;
  try {
    execFileSync("ssh-keygen", ["-t", "ed25519", "-q", "-N", "", "-f", file("setup")]);
    container = docker("run", "-d", "--init", "-p", "127.0.0.1::22", "debian:trixie-slim", "sleep", "900");
    docker("cp", file("setup.pub"), container + ":/tmp/setup.pub");
    docker("exec", container, "sh", "-ec", fixture);
    docker("exec", "-d", "-u", "operator", container, "python3", "-c", engine);
    const read = name => docker("exec", container, "cat", name);
    const pin = read("/etc/ssh/ssh_host_ed25519_key.pub").split(" ").slice(0, 2).join(" ");
    const port = docker("port", container, "22/tcp").split(":").at(-1);
    const keys = () => read("/home/operator/.ssh/authorized_keys");
    const before = keys();
    const key = randomBytes(32).toString("hex");
    write("key", key);
    write("fleet.toml", `[[machine]]\nid="local"\nlocal="${file("node.toml")}"\n`);
    write("node.toml", 'id="local"\n');
    manager = spawn(process.env.MANAGER_BIN, ["serve", root, "--port", "0"], {
      stdio: ["ignore", "pipe", "inherit"],
    });
    const [line] = await once(manager.stdout, "data");
    const origin = line.toString().trim();
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM, chromiumSandbox: true });
    const page = await browser.newPage();
    page.setDefaultTimeout(60000);
    const button = (name, scope = page) => scope.getByRole("button", { name, exact: true });
    const nav = name => button(name, page.getByRole("navigation", {name:"Agent inventory"})).click();
    const dialog = page.getByRole("dialog");
    await page.goto(origin);
    await page.getByLabel("Access key").fill(key);
    await button("Sign in").click();
    await nav("Vault");
    await page.getByLabel("Vault passphrase").fill(randomBytes(24).toString("hex"));
    await button("Create vault").click();
    await button("Add credential").waitFor();
    await nav("Machines");
    await button("Add machine").click();
    for (const [field, value] of [
      ["Hostname or IP address", "127.0.0.1"], ["SSH username", "operator"], ["SSH port", port],
      ["Machine ID (must match the remote helper)", "east"], ["Trusted SSH host public key", pin],
    ]) await dialog.getByLabel(field).fill(value);
    await dialog.getByRole("checkbox").check();
    await button("Save machine", dialog).click();
    await button("Open Vault", dialog).click();
    await button("Add credential").click();
    await dialog.getByLabel("Credential name").fill("East dedicated key");
    await dialog.getByLabel("Credential type").selectOption("generate_ssh");
    await button("Save credential", dialog).click();
    await button("Review binding").click();
    await dialog.getByLabel("SSH credential").selectOption({ index: 1 });
    await dialog.getByRole("checkbox").check();
    await button("Approve SSH binding", dialog).click();
    await button("Prepare host").waitFor();
    assert.equal(keys(), before);
    const setup = async () => {
      await button("Prepare host").click();
      const discovery = dialog.getByLabel("Docker discovery");
      assert.equal(await discovery.inputValue(), "");
      await discovery.selectOption("rootless");
      await dialog.getByText("Stage optional packages").click();
      const board = dialog.getByLabel(/workboard v/);
      const service = dialog.getByLabel(/Prepare a Workboard user service/);
      assert(await service.isDisabled());
      await board.check();
      assert(!(await service.isChecked()));
      await service.check();
      await board.uncheck();
      assert(await service.isDisabled() && !(await service.isChecked()));
      await board.check();
      await service.check();
      if (process.env.ALL_PACKAGES === "1") {
        for (const product of ["messaging", "harness", "router", "gateway", "computer", "forge", "acp"]) {
          await dialog.locator("#setup-" + product).check();
        }
      }
      const input = dialog.getByLabel("SSH private key", { exact: true });
      const masked = await input.evaluate((control, value) => {
        const clipboardData = new DataTransfer();
        clipboardData.setData("text/plain", value);
        control.dispatchEvent(new ClipboardEvent("paste", {clipboardData, bubbles:true, cancelable:true}));
        return control.type === "password" && !!control.value && !control.value.includes("OPENSSH");
      }, fs.readFileSync(file("setup"), "utf8"));
      assert(masked);
      await dialog.getByLabel("I verified this host and approve the listed changes.").check();
      const result = page.waitForResponse(r => r.url() === origin + "/api/vault" && r.request().method() === "POST", {timeout: 190000});
      await button("Install restricted helper", dialog).click();
      const response = await result;
      assert.equal(response.status(), 200);
      assert(!(await response.text()).includes("PRIVATE KEY"));
      await page.getByText(/Restricted SSH inventory verified/).waitFor();
    };
    await setup();
    const unitName = "soulsteads-managed-workboard.service";
    const units = "/home/operator/.config/systemd/user";
    const unit = read(units + "/" + unitName);
    const nodeRoot = "/home/operator/.soulsteads-node";
    const installed = docker("exec", container, "sha256sum", nodeRoot + "/manager").split(" ")[0];
    assert(installed === expected, "Installed helper differs from the reviewed artifact");
    const database = nodeRoot + "/workboard/workboard.sqlite3";
    const binary = nodeRoot + "/installs/soulsteads-agent-workboard-v0.5.0/soulsteads-workboard";
    assert(unit.includes("ConditionFileIsExecutable=" + binary));
    assert(unit.includes("ConditionPathExists=" + database));
    const authorized = keys();
    assert(authorized.startsWith(before + "\nrestrict,command="));
    assert.equal(authorized.split("\n").length, 2);
    await setup();
    assert.equal(keys(), authorized);
    await nav("Containers");
    const row = page.locator(".container-list-row").filter({hasText: "demo:test"});
    await row.getByText("Read only", {exact:true}).waitFor();
    await row.getByText("Exited", {exact:true}).waitFor();
    await row.getByText("east", {exact:true}).waitFor();
    await row.getByRole("button", {name:/Inspect demo a{12} on /}).click();
    const detail = page.locator(".container-detail");
    await detail.getByText("a".repeat(64), {exact:true}).first().waitFor();
    assert.equal(await button("Start", detail).count(), 0);
    await nav("Software");
    await page.getByLabel("Machine", { exact:true }).selectOption("east");
    const products = process.env.ALL_PACKAGES === "1"
      ? ["Messaging", "Harness", "Workboard", "Forge", "Model Router", "Gateway", "ACP", "Agent Computer"]
      : ["Workboard"];
    for (const label of products) {
      const check = button("Check SSH " + label + " install");
      const card = page.locator(".software-card").filter({has:check});
      await check.click();
      await button("Review " + label + " installation").click();
      await card.getByText(/over enrolled SSH/).first().waitFor();
      await button("Confirm " + label + " installation").click();
      await page.getByText(label + " binary and receipt verified.").first().waitFor();
      await check.click();
      await card.getByText(/Installed binary matches its recorded receipt/).waitFor();
      console.log(label + " receipt verified");
    }
    assert.equal(read(units + "/" + unitName), unit);
    const reference = docker("exec", "-u", "operator", "-e", "HOME=/home/operator",
      container, binary, "--db", database, "service", "install", "--user", "--dry-run");
    assert.equal(unit.replace(/^Condition.*\n/gm, ""), reference);
    docker("exec", container, "test", "!", "-e", database);
    docker("exec", container, "test", "!", "-e", units + "/default.target.wants");
    console.log("Browser setup, restricted readback, retry, read-only Docker discovery, Workboard install and user unit comparison passed.");
  } finally {
    await browser?.close();
    if (manager?.exitCode === null) { manager.kill(); await once(manager, "exit"); }
    if (container) docker("rm", "-f", container);
    fs.rmSync(root, {recursive:true, force:true});
  }
}
main().catch(error => { console.error(error.message); process.exitCode = 1; });
