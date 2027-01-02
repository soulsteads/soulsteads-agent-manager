"use strict";
(() => {
  const $ = (id) => document.getElementById(id);
  // This hint selects a transport. The service validates the listener,
  // request origin, isolated cookie and per-window binding independently.
  const desktop = location.protocol === "http:" && location.hostname === "127.0.0.1"
    && Number(location.port) >= 1024 && navigator.userAgent.endsWith(" SoulsteadsDesktop/manager");
  const credentials = desktop ? "same-origin" : "omit";
  async function desktopDeadline(operation) {
    const controller = new AbortController();
    let timer;
    const timeout = new Promise((_, reject) => {
      timer = setTimeout(() => {
        reject(new Error("Manager request timed out"));
        controller.abort();
      }, 5000);
    });
    try { return await Promise.race([operation(controller.signal), timeout]); }
    finally { clearTimeout(timer); }
  }
  const desktopBinding = value => typeof value === "string" && /^desktop\.[a-f0-9]{64}$/.test(value);
  function authHeaders(token) {
    const scheme = desktop && desktopBinding(token) ? "DesktopSession" : "Bearer";
    return {
      ...(desktop ? { "X-Soulsteads-Desktop": "1" } : {}),
      ...(token ? { Authorization: `${scheme} ${token}` } : {}),
    };
  }
  const names = {
    manager: "Agent Manager",
    home: "Agent Home",
    messaging: "Messaging",
    router: "Model Router",
    gateway: "Gateway",
    harness: "Agent Harness",
    runtime: "Other agent runtime",
    forge: "Agent Forge",
    workboard: "Workboard",
    skillstore: "Skillstore",
    acp: "ACP",
    computer: "Agent Computer",
    "chat-connector": "Chat Connector",
    "skillstore-rust": "Skillstore Rust beta",
    hermes: "Hermes",
    hindsight: "Hindsight",
    mcp: "MCP server",
    openclaw: "OpenClaw",
  };
  const navSections = {
    "Start": ["Overview", "Dashboard", "Settings", "Team access", "Product settings", "Setup"],
    "Inventory": ["Agents", "Machines", "Storage", "Containers", "Services", "MCP Registry", "Software", "Applications"],
    "Runtimes": ["Hermes", "OpenClaw"],
    "Operations": ["Activity", "Vault"],
  };
  const tabs = Object.values(navSections).flat();
  const views = tabs.map((name) => name.toLowerCase().replaceAll(" ", "-"));
  const mcpTransports = { stdio: "stdio", "streamable-http": "Streamable HTTP", sse: "SSE (legacy)" };
  const serviceStates = ["Running", "Stopped", "Failed", "Unavailable", "Other", "No unit"];
  const outcomes = ["pending", "unknown", "refused", "failed", "verified", "passed", "superseded", "complete"];
  const findings = {
    "": "All results",
    attention: "Need attention",
    offline: "Inventory unavailable",
    unit: "Unit findings",
    path: "Path findings",
    tcp: "TCP findings",
    messagingWeb: "Messaging web findings",
    hindsightHealth: "Hindsight readiness findings",
  };
  const filters = ["query", "group", "machine", "product", "finding", "serviceState", "outcome"];
  let pageSize = 36, autoRefreshSeconds = 0, preferencesLoaded = false;
  const runtimeViews = {
    "Hermes": {
      kind: "hermes",
      root: "profile",
      roots: "Profiles",
      setup: "Use hermes-plan on each machine to draft a local policy.",
    },
    "OpenClaw": {
      kind: "openclaw",
      root: "state root",
      roots: "State roots",
      setup: 'Register kind="openclaw" entries in each node policy.',
      note: "Path status checks for the openclaw.json marker, not configuration validity. TCP probes report connectivity, not application health.",
      showEmptyMachines: true,
    },
  };
  let session = 0,
    key = "",
    fleet = [],
    apps = [],
    receipts = [],
    available = {},
    tab = "Overview",
    inspectedAgent = null,
    inspectedMachine = null,
    busy = false,
    readAt = 0,
    intent = null;
  let pageNumber = 1;
  const routeMemory = new Map();
  const absentBindings = new Set();
  const remoteSshInstalls = new Map();
  let softwareAuditPanel = null;
  const sources = { fleet: "Agent inventory", apps: "application bindings", history: "activity receipts" };
  const loading = new Set();
  let discovery = null;
  let inspectedHermes = null;
  let policyDraft = null;
  let launchView = null;
  let setupDefaults = null;
  let refreshSetup = null;
  let settingsDirty = () => false;
  let productSettingsCleanup = null;
  const unsavedSettings = () => tab === "Settings" ? settingsDirty() : tab === "Product settings" && Boolean(productSettingsCleanup?.dirty());
  window.addEventListener("beforeunload", event => {
    if (unsavedSettings()) { event.preventDefault(); event.returnValue = ""; }
  });
  let routeIndex = 0;
  let nextRoute = 0;
  const cap = (x) => x.charAt(0).toUpperCase() + x.slice(1);
  function el(tag, text, cls) {
    const e = document.createElement(tag);
    if (text != null) e.textContent = text;
    if (cls) e.className = cls;
    return e;
  }
  function box(cls, ...nodes) {
    const e = el("div", null, cls);
    e.append(...nodes);
    return e;
  }
  function btn(label, fn, cls) {
    const b = el("button", label, cls);
    b.onclick = fn;
    return b;
  }
  const badge = (label, tone = "") => el("span", label, "badge " + tone);
  const text = (x) => el("p", x);
  const number = new Intl.NumberFormat();
  let vaultSession = "";
  let vaultDeadline = 0;
  let vaultTimer = 0;
  let vaultPage = 0;
  const vault = window.ManagerVault?.create($("view-vault"), {
    api: requestVault,
    refreshFleet: refreshVaultInventory,
  });
  const backupContainer = $("view-skillstore-backup");
  let backupScope = null;
  let requestedBackup = null;
  let backupOpener = null;
  const backup = window.ManagerSkillstoreBackup?.create(backupContainer, {
    async api(route, body) {
      const current = session;
      try {
        return await api(route, body);
      } catch (error) {
        if (session === current && error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
        throw error;
      }
    },
    onClose() {
      const opener = backupOpener;
      const hasReceipt = Boolean(backupScope?.ticket);
      closeBackup();
      updateRoute(hasReceipt);
      render();
      if (opener?.isConnected) opener.focus();
      else focusContent();
    },
    onReceiptRoute(destination, ticket) {
      backupScope = { ...backupScope, destination, ticket };
      updateRoute();
    },
    onActivity() {
      navigate("Activity");
      focusContent();
      void refresh();
    },
  });
  let storageSelection = null;
  const storage = storageView($("storage"), async (route, body) => {
    const current = session;
    try {
      return await api(route, body);
    } catch (error) {
      if (session === current && error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      throw error;
    }
  }, () => {
    navigate("Setup", () => { setupDefaults = { kind: "storage" }; });
    focusContent();
  }, (scope) => {
    $("scope").textContent = scope || "All machines";
    saveRoute();
  }, hostLabel);
  let requestedContainer = null;
  const containers = containerView($("containers"), {
    hostLabel,
    async api(route, body) {
      const current = session;
      try {
        return await api(route, body);
      } catch (error) {
        if (session === current && error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
        throw error;
      }
    },
    select(target, focus) {
      requestedContainer = target;
      updateRoute(focus);
      containers.show(target, focus);
    },
    scope(value) { $("scope").textContent = value; },
    setup() {
      navigate("Setup", () => { setupDefaults = { kind: "docker" }; });
      focusContent();
    },
    activity() {
      navigate("Activity");
      focusContent();
      void refresh();
    },
  });
  function expand(id, open) {
    $(id).setAttribute("aria-expanded", String(open));
  }
  function updateFilters() {
    const options = filters.slice(1).map($).filter((field) => !field.hidden);
    const active = options.filter((field) => field.value).length;
    $("filterToggle").textContent = active ? `Filters (${active})` : "Filters";
    $("resetFilters").hidden = !active && !$("query").value;
  }
  function directory(cards, labels = []) {
    const list = box("inventory-list");
    if (labels.length) {
      const heading = box("inventory-head", ...labels.map((label) => el("span", label)));
      heading.setAttribute("aria-hidden", "true");
      list.append(heading);
    }
    list.append(...cards);
    return list;
  }
  function labelField(field, label) {
    const wrapper = el("label", null, "filter-field");
    wrapper.append(el("span", label), field);
    return wrapper;
  }
  function menuButton(name, path, action) {
    const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    icon.setAttribute("viewBox", "0 0 24 24");
    icon.setAttribute("aria-hidden", "true");
    const shape = document.createElementNS(icon.namespaceURI, "path");
    shape.setAttribute("d", path);
    icon.append(shape);
    const button = btn(name, action);
    button.prepend(icon);
    return button;
  }
  function select(id, label, items, retainSelection = false) {
    const e = $(id),
      prev = e.value;
    const options = [["", label], ...items];
    if (retainSelection && prev && !items.some(([value]) => value === prev))
      options.push([prev, prev + " · Unavailable"]);
    if (e.options.length === options.length && options.every(([value, text], i) =>
      e.options[i].value === value && e.options[i].text === text,
    )) return;
    e.replaceChildren(
      ...options.map(([v, t]) => new Option(t, v)),
    );
    if ([...e.options].some((o) => o.value === prev)) e.value = prev;
  }
  function updateProductOptions() {
    const products = Object.entries(names);
    select("product", "All products", tab === "Software"
      ? products.filter(([kind]) => softwareCatalog.some((entry) => entry.kind === kind))
      : products);
  }
  function selectServiceMachine(id) {
    const field = $("machine");
    // A scoped Services route must not widen when inventory omits its machine.
    if (id && ![...field.options].some((option) => option.value === id))
      field.add(new Option(`${id} · Unavailable`, id));
    field.value = id;
  }
  function saveRoute() {
    routeMemory.set(routeIndex, {
      inspectedAgent,
      inspectedMachine,
      pageNumber,
      values: filters.map((id) => $(id).value),
      storage: tab === "Storage" ? storageSelection || storage.scope() : null,
    });
  }
  const backupTabs = ["Hermes", "Activity"];
  const backupRoute = ["node", "root", "profile", "destination", "ticket"];
  function requestedReceipt(params) {
    if (!backupTabs.includes(tab)) return null;
    const route = Object.fromEntries(backupRoute.map((name) => [name, params.get("backup_" + name) || ""]));
    const id = /^[a-z0-9][a-z0-9_.-]{0,63}$/i;
    return backupRoute.slice(0, -1).every((name) => id.test(route[name]))
      && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(route.ticket) ? route : null;
  }
  function openBackup(scope, opener = null, push = true) {
    if (!backup) return;
    requestedBackup = null;
    backupOpener = opener;
    backupScope = scope;
    showBackupShell();
    backup.open(scope);
    if (push) updateRoute(true);
  }
  function closeBackup() {
    requestedBackup = null;
    if (!backupScope) return;
    if (tab === "Hermes") $("hermesDiscovery").hidden = false;
    backupScope = null;
    backupOpener = null;
    $("main").classList.remove("skillstore-backup-active");
    backup?.close();
    backupContainer.hidden = true;
  }
  function showBackupShell() {
    if (!backupScope) return;
    ["filters", "hermesDiscovery", "overviewSummary", "content", "storage", "view-vault"].forEach((id) => {
      $(id).hidden = true;
    });
    containers.hide();
    $("main").classList.add("skillstore-backup-active");
    $("tools").hidden = false;
    // Exact backup status is rendered independently of the recent inventory lists.
    $("notice").hidden = true;
    $("title").textContent = tab;
    $("scope").textContent = hostLabel(backupScope.node);
    backupContainer.hidden = false;
  }
  function updateRoute(push = false) {
    const url = new URL("/", location.origin);
    if (tab !== "Overview") url.searchParams.set("view", views[tabs.indexOf(tab)]);
    for (const [id, values, visible] of [
      ["product", names, !runtimeViews[tab] && !["Machines", "Storage", "Containers", "Activity", "Vault", "Setup", "MCP Registry"].includes(tab)],
      ["finding", findings, tab === "Overview"],
    ]) {
      const value = $(id).value;
      if (visible && value && Object.hasOwn(values, value)) url.searchParams.set(id, value);
    }
    if (tab === "Services" && serviceStates.includes($("serviceState").value))
      url.searchParams.set("service", $("serviceState").value);
    if (tab === "Activity" && outcomes.includes($("outcome").value))
      url.searchParams.set("outcome", $("outcome").value);
    const receipt = backupScope?.ticket ? backupScope : requestedBackup;
    if (backupTabs.includes(tab) && receipt) {
      for (const name of backupRoute) url.searchParams.set("backup_" + name, receipt[name]);
    }
    if (tab === "Containers" && requestedContainer) {
      url.searchParams.set("container_node", requestedContainer.node);
      url.searchParams.set("container", requestedContainer.id);
      if (requestedContainer.ticket) url.searchParams.set("container_ticket", requestedContainer.ticket);
    }
    if (push) routeIndex = ++nextRoute;
    history[push ? "pushState" : "replaceState"]({ manager: routeIndex }, "", url);
    saveRoute();
  }
  function restoreRoute(state) {
    routeIndex = Number.isInteger(state?.manager) ? state.manager : ++nextRoute;
    nextRoute = Math.max(nextRoute, routeIndex);
    const params = new URLSearchParams(location.search);
    tab = tabs[views.indexOf(params.get("view"))] || "Overview";
    updateProductOptions();
    requestedBackup = requestedReceipt(params);
    const node = params.get("container_node");
    const id = params.get("container");
    const ticket = params.get("container_ticket");
    requestedContainer = tab === "Containers" && /^[a-z0-9][a-z0-9_.-]{0,63}$/i.test(node || "")
      && /^[a-f0-9]{64}$/.test(id || "") ? { node, id } : null;
    if (requestedContainer && /^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(ticket || "")) {
      requestedContainer.ticket = ticket;
    }
    const remembered = routeMemory.get(routeIndex);
    storageSelection = remembered?.storage || null;
    filters.forEach((id, i) => {
      const value = remembered?.values[i] || "";
      if (id === "machine" && tab === "Services") selectServiceMachine(value);
      else $(id).value = value;
    });
    inspectedAgent = remembered?.inspectedAgent || null;
    inspectedMachine = remembered?.inspectedMachine || null;
    pageNumber = remembered?.pageNumber || 1;
    for (const [id, param] of [
      ["product", "product"], ["finding", "finding"],
      ["serviceState", "service"], ["outcome", "outcome"],
    ]) {
      if (remembered) continue;
      const value = params.get(param) || "";
      if ([...$(id).options].some((o) => o.value === value)) $(id).value = value;
    }
    updateRoute();
  }
  function navigate(name, apply = () => {}) {
    if (name !== tab && unsavedSettings() && !window.confirm("Discard unsaved settings changes?")) return;
    saveRoute();
    closeBackup();
    tab = name;
    updateProductOptions();
    expand("menu", false);
    expand("filterToggle", false);
    inspectedAgent = null;
    inspectedMachine = null;
    requestedContainer = null;
    policyDraft = null;
    pageNumber = 1;
    apply();
    updateRoute(true);
    render();
  }
  function focusContent(id = "title") {
    $(id)?.focus();
  }
  function logout(message = "") {
    $("tailnet")?.close();
    dashboard.clear();
    $("signout-problem").hidden = true;
    productSettingsCleanup?.(); productSettingsCleanup = null;
    softwareAuditPanel = null;
    rememberSession("");
    closeBackup();
    $("machine-enrollment")?.close();
    const locked = lockVaultSession(key, activeVaultSession());
    if (key.startsWith("owner.")) {
      const bearer = key;
      void Promise.resolve(locked).finally(() => ownerRequest("logout", {}, bearer).catch(() => {}));
    }
    setVaultSession("");
    vault?.clear();
    $("view-vault").hidden = true;
    session++;
    key = "";
    busy = false;
    intent = null;
    closeServiceRecovery();
    inspectedAgent = null;
    inspectedMachine = null;
    policyDraft = null;
    readAt = 0;
    preferencesLoaded = false; pageSize = 36; autoRefreshSeconds = 0;
    document.documentElement.classList.remove("compact-inventory");
    fleet = [];
    apps = [];
    receipts = [];
    available = {};
    routeMemory.clear();
    remoteSshInstalls.clear();
    storage.clear();
    containers.clear();
    storageSelection = null;
    absentBindings.clear();
    loading.clear();
    vaultFleetPending = false;
    discovery = null;
    inspectedHermes = null;
    setupDefaults = null;
    refreshSetup = null;
    $("discoveryResults").replaceChildren();
    $("overviewMetrics").replaceChildren();
    expand("menu", false);
    expand("filterToggle", false);
    $("hermesDiscovery").hidden = true;
    resetHermesInstall();
    $("confirm").close();
    $("workspace").close();
    $("frame").replaceChildren();
    $("external").removeAttribute("href");
    for (const id of [...filters, "key"]) $(id).value = "";
    for (const id of [
      "content",
      "machine",
      "group",
      "notice",
      "scope",
      "appName",
      "impact",
      "impactApps",
      "question",
      "time",
    ])
      $(id).replaceChildren();
    $("shell").hidden = true;
    $("login").hidden = false;
    $("problem").textContent = message;
    $("problem").classList.toggle("error", Boolean(message));
    if (message === "Access key not accepted.") $("key").setAttribute("aria-invalid", "true");
    else $("key").removeAttribute("aria-invalid");
    ($("username-field").hidden ? $("key") : $("owner-username")).focus();
    $("refresh").disabled = false;
    $("signin-submit").disabled = false;
  }
  async function api(path, body) {
    const token = activeVaultSession();
    const request = fetch("/api/" + path, {
      method: body ? "POST" : "GET",
      cache: "no-store",
      redirect: "error",
      credentials,
      headers: {
        ...authHeaders(key),
        "Content-Type": "application/json",
        ...(token ? { "X-Manager-Vault-Session": token } : {}),
      },
      body: body ? JSON.stringify(body) : undefined,
    });
    body = undefined;
    const res = await request;
    if (token && token === vaultSession && res.headers.get("X-Manager-Vault-Session-Status") === "ended") {
      setVaultSession("");
      if (path !== "vault") void refreshVaultInventory();
    }
    if (!res.ok) {
      const error = new Error(String(res.status));
      if (path.startsWith("settings")) {
        const detail = await res.json().catch(() => null);
        error.message = detail?.error || "Could not save settings.";
      }
      error.vaultBlocked = res.headers.get("X-Manager-Vault-SSH") === "unavailable";
      error.backupDisposition = res.headers.get("X-Manager-Backup-Disposition");
      if (path === "vault" && res.headers.has("X-Manager-Vault-Revoked-Import")) {
        error.providerRevoked = res.headers.get("X-Manager-Vault-Revoked-Import");
        error.affectedMachines = res.headers.get("X-Manager-Vault-Affected-Machines")?.split(",") || [];
      }
      throw error;
    }
    return res.json();
  }
  function setVaultSession(token, deadline = 0) {
    const changed = token !== vaultSession;
    if (token !== vaultSession && (backupScope?.vault || backupScope?.ticket)) backup?.sessionChanged();
    clearTimeout(vaultTimer);
    vaultSession = token;
    vaultDeadline = deadline;
    if (changed) containers.vaultChanged();
    if (token) {
      vaultTimer = setTimeout(() => {
        if (token !== vaultSession) return;
        if (activeVaultSession()) {
          setVaultSession(token, deadline);
          return;
        }
        if (tab !== "Vault") void refreshVaultInventory();
      }, Math.max(0, Math.ceil(deadline - performance.now())));
    }
  }
  function activeVaultSession() {
    if (vaultSession && performance.now() >= vaultDeadline) setVaultSession("");
    return vaultSession;
  }
  function lockVaultSession(bearer, token, required = false) {
    if (!bearer || !token) return;
    const request = signal => fetch("/api/vault", {
      method: "POST", cache: "no-store", redirect: "error", credentials, keepalive: true,
      ...(signal ? { signal } : {}),
      headers: {
        ...authHeaders(bearer), "Content-Type": "application/json",
        "X-Manager-Vault-Session": token,
      },
      body: '{"op":"lock"}',
    });
    if (required) return desktopDeadline(request).then(response => {
      // A missing or expired Vault lease is already locked. Other failures
      // leave its outcome unknown, so keep the owner binding for a retry.
      if (!response.ok && response.status !== 423) throw new Error(String(response.status));
    });
    return request().catch(() => {});
  }
  const providerFleetMutations = new Set(["approve_provider_refresh", "revoke_provider_import"]);
  const providerFleetOperations = new Set([
    "inspect_provider_item", "inspect_provider_refresh", "approve_provider_import",
    ...providerFleetMutations,
  ]);
  async function requestVault(body, leftVault) {
    const current = session;
    const page = vaultPage;
    const original = activeVaultSession();
    const bearer = key;
    const started = performance.now();
    const operation = body?.op;
    const request = api("vault", body);
    body = undefined;
    try {
      const data = await request;
      if (current !== session || page !== vaultPage) {
        if (data.session) lockVaultSession(bearer, data.session);
        throw new Error("401");
      }
      const expires = data.expires_in_seconds;
      const deadline = Number.isFinite(expires) ? started + Math.max(0, Math.min(900, expires)) * 1000 : started;
      if (data.session) {
        setVaultSession(data.session, deadline);
        delete data.session;
      } else if (data.status === "unlocked" && original && original === vaultSession) {
        setVaultSession(original, Math.min(deadline, vaultDeadline));
      } else if (data.status !== "unlocked" && original === vaultSession) {
        setVaultSession("");
      }
      if (data.status === "unlocked" && providerFleetMutations.has(operation)
          && original && original === activeVaultSession() && leftVault?.()) {
        // The departed Vault view will not refresh Fleet for this committed change.
        void refreshVaultInventory();
      }
      return data;
    } catch (error) {
      if (current !== session || page !== vaultPage) throw error;
      if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      if (error.message === "423" && original === vaultSession) setVaultSession("");
      if (original && original === activeVaultSession()) {
        if (error.providerRevoked && error.affectedMachines.length) {
          void refreshVaultInventory(error.affectedMachines);
        } else if (error instanceof TypeError && providerFleetOperations.has(operation) && leftVault?.()) {
          // The hidden Vault editor has gone away, but the provider may have committed.
          void refreshVaultInventory();
        }
      }
      throw error;
    }
  }
  let fleetRead = 0, vaultFleetPending = false;
  async function refreshVaultInventory(revokedMachines = []) {
    const current = session;
    const token = activeVaultSession();
    const started = Date.now();
    if (!key) return;
    const request = ++fleetRead;
    vaultFleetPending = true;
    if (revokedMachines.length) {
      const affected = new Set(revokedMachines);
      fleet = fleet.map(machine => machine.vault_ssh && affected.has(machine.id)
        ? {...machine, online: false, vault_ssh_status: "unavailable", resources: []} : machine);
      updateBindingObservations();
    }
    publishRefresh("");
    try {
      const data = await api("fleet");
      if (session !== current || token !== vaultSession || request !== fleetRead) return;
      absorbSource("fleet", data, started);
    } catch (error) {
      if (session !== current || token !== vaultSession || request !== fleetRead) return;
      if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      else if (!revokedMachines.length) {
        absorbSource("fleet", null, started);
      }
    } finally {
      if (session === current && request === fleetRead) {
        vaultFleetPending = false;
        publishRefresh("");
      }
    }
  }
  function lock(value) {
    busy = value;
    $("refresh").disabled = value;
    $("signin-submit").disabled = value;
    for (const e of document.querySelectorAll(".action")) e.disabled = value;
  }
  async function refresh(message = "", restoring = false) {
    if (busy || !key) return;
    const current = session;
    const vaultToken = activeVaultSession();
    const request = ++fleetRead;
    const started = Date.now();
    vaultFleetPending = false;
    let refreshedFleet = null;
    const endpoints = Object.keys(sources);
    for (const name of endpoints) loading.add(name);
    lock(true);
    if (tab === "Hermes" && discovery?.node) startDiscovery(discovery.node);
    else discovery = null;
    inspectedHermes = null;
    $("time").textContent = "Updating inventory…";
    if (!$("shell").hidden) renderRefresh();
    const refreshSource = async (name) => {
      let entering = false;
      try {
        const data = await api(name);
        if (session !== current || (name === "fleet" && (vaultSession !== vaultToken || request !== fleetRead))) return;
        entering = $("shell").hidden;
        absorbSource(name, data, started);
        if (name === "fleet") refreshedFleet = data;
        $("login").hidden = true;
        $("shell").hidden = false;
        $("problem").textContent = "";
      } catch (error) {
        if (session !== current || (name === "fleet" && (vaultSession !== vaultToken || request !== fleetRead))) return;
        if (error.message === "401") {
          logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
          return;
        }
        absorbSource(name, null, started);
      } finally {
        if (session === current) {
          loading.delete(name);
          publishRefresh(message);
          if (entering) focusContent();
        }
      }
    };
    await Promise.all(endpoints.map(refreshSource));
    if (session !== current) return;
    if (!preferencesLoaded) void loadPreferences();
    if ($("shell").hidden) {
      if (!restoring && !desktop) {
        logout("Manager unavailable.");
        return;
      }
      $("login").hidden = true;
      $("shell").hidden = false;
      publishRefresh("Manager unavailable. Refresh to try again.");
      focusContent();
    }
    lock(false);
    return request === fleetRead && vaultToken === activeVaultSession() ? refreshedFleet : null;
  }
  async function loadPreferences() {
    const current = session;
    try {
      const result = await api("product-config/%40manager/manager");
      if (current !== session) return;
      const fields = new Map(result.snapshot.fields.map(field => [field.id, field.value.value]));
      const size = fields.get("page_size"), interval = fields.get("refresh_seconds"), compact = fields.get("compact");
      if (Number.isSafeInteger(size) && size >= 12 && size <= 96) pageSize = size;
      if (Number.isSafeInteger(interval) && interval >= 0 && interval <= 3600) autoRefreshSeconds = interval;
      document.documentElement.classList.toggle("compact-inventory", compact === true);
      preferencesLoaded = true;
    } catch { /* Keep usable built-in defaults when preferences are unavailable. */ }
  }
  function absorbSource(name, data, started) {
    available[name] = !!data;
    if (name === "fleet") {
      fleet = data || [];
      readAt = data ? started : 0;
    } else if (name === "apps") {
      apps = data || [];
    } else {
      receipts = data || [];
    }
    if (name !== "history") updateBindingObservations();
  }
  function publishRefresh(message) {
    if ($("shell").hidden) return;
    const active = document.activeElement;
    const receipt = active?.closest("#content details[data-ticket][open]");
    const readingOffset = receipt ? active.getBoundingClientRect().top : null;
    const machineIds = new Set([
      ...fleet.map((m) => m.id), ...apps.map((a) => a.node), ...receipts.map((r) => r.node),
    ]);
    select("machine", "All machines", machineOptions(machineIds), ["Software", "Services"].includes(tab));
    const groups = new Set(fleet.map((m) => m.group).filter(Boolean));
    select("group", "All groups", sorted(groups).map((id) => [id, id]), tab === "Software");
    $("time").textContent = loading.has("fleet") ? "Updating inventory…" : formatReadTime();
    const missing = Object.entries(sources)
      .filter(([name]) => !loading.has(name) && !available[name])
      .map(([, label]) => label);
    $("notice").textContent = [
      message, missing.length ? `Unavailable: ${missing.join(", ")}. Refresh to check again.` : "",
    ].filter(Boolean).join(" ");
    renderRefresh();
    if (receipt) {
      const current = document.activeElement;
      if (current.closest("details[data-ticket]")?.dataset.ticket === receipt.dataset.ticket)
        window.scrollBy(0, current.getBoundingClientRect().top - readingOffset);
    }
  }
  function renderRefresh() {
    if (tab === "Setup" && refreshSetup?.()) return;
    render(tab === "Activity");
  }
  function sorted(values) {
    return [...values].sort((a, b) => a.localeCompare(b));
  }
  function formatReadTime() {
    if (!readAt) return "Inventory unavailable";
    const time = new Date(readAt).toLocaleTimeString();
    return Date.now() - readAt > 60000
      ? `Inventory checked ${time} · Refresh before acting`
      : `Inventory checked ${time}`;
  }
  function openApp(app) {
    $("appName").textContent =
      app.name + " · " + hostLabel(app.node) + " / " + app.resource;
    $("external").href = app.url;
    $("appOrigin").textContent = new URL(app.url).origin;
    const frame = el("iframe");
    frame.title = app.name;
    frame.referrerPolicy = "no-referrer";
    frame.sandbox =
      "allow-scripts allow-same-origin allow-forms allow-downloads";
    frame.src = app.url;
    $("frame").replaceChildren(frame);
    $("workspace").showModal();
  }
  function launch(app) {
    if (app.embed)
      return btn("Open " + app.name, () => openApp(app), "primary");
    return externalApplicationLink(app);
  }
  function externalApplicationLink(app) {
    const a = el("a", "Open " + app.name + " ↗");
    a.href = app.url;
    a.target = "_blank";
    a.rel = "noopener noreferrer";
    if (app.vault_login) {
      a.title = "Sign in using your unlocked Vault";
      let launching = false;
      a.addEventListener("click", async (event) => {
        // Preserve open-in-new-tab and context-menu access to the normal login.
        if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
        event.preventDefault();
        if (launching) return;
        const unlock = activeVaultSession();
        if (!unlock) {
          $("notice").textContent = "Unlock Vault before opening Model Router, or open the link in a new tab to sign in manually.";
          return;
        }
        launching = true;
        const current = session;
        a.setAttribute("aria-busy", "true");
        try {
          const path = "app-login/" + encodeURIComponent(app.node) + "/" + encodeURIComponent(app.resource);
          const { ticket } = await api(path, {});
          if (current !== session || unlock !== activeVaultSession()) return;
          const url = new URL(app.url);
          const response = await fetch(url.origin + "/dashboard/login/manager/redeem", {
            method: "POST",
            credentials: "include",
            cache: "no-store",
            redirect: "error",
            referrerPolicy: "no-referrer",
            body: new URLSearchParams({ ticket }),
          });
          if (response.status !== 204) throw new Error("launch rejected");
          if (current === session && unlock === activeVaultSession()) location.assign(url.href);
        } catch {
          if (current === session) $("notice").textContent =
            "Model Router sign-in did not complete. Check the Vault binding and Router setup, or open in a new tab to sign in manually.";
        } finally {
          launching = false;
          a.removeAttribute("aria-busy");
        }
      });
    }
    return a;
  }
  function bindingKey(app) {
    return `${app.node}/${app.resource}`;
  }
  function updateBindingObservations() {
    if (!available.apps) return;
    const current = new Set(apps.map(bindingKey));
    for (const key of absentBindings)
      if (!current.has(key)) absentBindings.delete(key);
    for (const app of apps) {
      const machine = fleet.find((m) => m.id === app.node);
      if (!machine?.online) continue;
      const key = bindingKey(app);
      if (machine.resources.some((r) => r.id === app.resource)) absentBindings.delete(key);
      else absentBindings.add(key);
    }
  }
  function bindingState(app) {
    const machine = fleet.find((m) => m.id === app.node);
    const absent = absentBindings.has(bindingKey(app));
    if (absent) return machine?.online ? "Resource absent" : "Resource absent at last report";
    return machine?.online ? "Resource reported" : "Inventory unavailable";
  }
  function nativeLinks(node, id, r, heading) {
    const direct = apps.filter((a) => a.node === node && a.resource === id && !absentBindings.has(bindingKey(a)));
    const ids = r ? new Set(agentIds(r)) : new Set();
    const related = new Set();
    if (ids.size) {
      for (const m of fleet) {
        for (const candidate of m.resources) {
          if (candidate !== r && agentIds(candidate).some((id) => ids.has(id)))
            related.add(`${m.id}/${candidate.id}`);
        }
      }
    }
    const links = [
      ...direct,
      ...apps.filter((a) => !direct.includes(a) && related.has(`${a.node}/${a.resource}`)),
    ];
    const area = box("native-links", el("strong", heading));
    if (!available.apps)
      area.append(text("Application bindings unavailable."));
    else if (!links.length)
      area.append(text("No matching application bindings are registered."));
    else {
      const list = el("ul");
      for (const app of links.slice(0, 8)) {
        const a = externalApplicationLink(app);
        a.textContent = `${app.name} · ${hostLabel(app.node)} / ${app.resource} ↗`;
        list.append(el("li"));
        list.lastChild.append(a);
      }
      area.append(list);
      if (links.length > 8) area.append(text("See Applications for additional bindings."));
      area.append(text("Use the application's sign-in to verify the original job or review."));
    }
    return area;
  }
  function isHermesProfile(r) {
    return r.kind === "hermes" && r.presence !== "unconfigured";
  }
  function linkedUnit(profile, unit) {
    return unit.kind === profile.kind && !!unit.unit &&
      (unit === profile || unit.agents.some((id) => agentIds(profile).includes(id)));
  }
  function affectedHermesProfiles(m, unit) {
    return m.resources.filter((r) => isHermesProfile(r) && linkedUnit(r, unit));
  }
  function ownHermesLabel(labels, id) {
    if (!labels || !Object.hasOwn(labels, id)) return undefined;
    const value = labels[id];
    return typeof value === "string" && value.trim() ? value : undefined;
  }
  function serviceImpact(m, unit, labels) {
    const profiles = affectedHermesProfiles(m, unit);
    const seen = new Set(profiles.flatMap(agentIds));
    const unresolved = [...new Set(unit.agents)].filter((id) => !seen.has(id));
    const section = box("profile-impact", el("strong", "Affected Hermes profiles on this machine"));
    const list = el("ul");
    for (const profile of profiles) {
      const name = ownHermesLabel(labels, profile.id);
      const ids = [...new Set(agentIds(profile))].join(", ");
      const identity = name && name !== profile.id ? `${name} · ${profile.id}` : profile.id;
      list.append(el("li", `${identity} · Agent IDs: ${ids}`));
    }
    for (const id of unresolved) list.append(el("li", `${id} · No registered profile in inventory`));
    section.append(list.childElementCount ? list : text("No registered profile is linked to this unit."));
    return section;
  }
  function refreshImpactNames(m, unit, section) {
    const selected = intent;
    $("go").disabled = true;
    const waiting = text("Checking affected profile names…");
    section.append(waiting);
    const current = () => selected === intent && section.isConnected;
    api(`hermes/${encodeURIComponent(m.id)}`).then((data) => {
      if (!current()) return;
      if (data?.node !== m.id || !data.labels || typeof data.labels !== "object" || Array.isArray(data.labels)) {
        waiting.textContent = "Profile names unavailable. Review the exact registered IDs above.";
        return;
      }
      section.replaceChildren(...serviceImpact(m, unit, data.labels).childNodes);
    }).catch((error) => {
      if (!current()) return;
      if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      else waiting.textContent = "Profile names unavailable. Review the exact registered IDs above.";
    }).finally(() => {
      if (current()) $("go").disabled = false;
    });
  }
  function otherMachineLinks(machine, unit) {
    const ids = new Set(agentIds(unit));
    if (!ids.size) return [];
    const section = box("profile-impact", el("strong", "Same agent IDs on other machines"));
    const list = el("ul");
    let unavailable = 0;
    for (const other of fleet) {
      if (other.id === machine.id) continue;
      if (!other.online) {
        unavailable++;
        continue;
      }
      const linked = new Set();
      for (const resource of other.resources) {
        for (const id of agentIds(resource)) if (ids.has(id)) linked.add(id);
      }
      if (linked.size) list.append(el("li", `${machineLabel(other)} · ${sorted(linked).join(", ")}`));
    }
    if (!list.childElementCount && !unavailable) return [];
    section.append(text("Matching IDs suggest related work. Only the selected service will change."), list);
    if (unavailable) section.append(text(`Other machines with unknown inventory: ${unavailable}.`));
    return [section];
  }
  function registeredServiceImpact(m, unit) {
    const ids = [...new Set(unit.agents)];
    const section = box("profile-impact", el("strong", "Registered agent links on this machine"));
    if (!ids.length) {
      section.append(text("No agent links are registered. This does not mean the service is unused."));
      return section;
    }
    const list = el("ul");
    for (const id of ids) {
      const resources = m.resources.filter((r) =>
        r !== unit && isProfile(r) &&
        r.presence !== "unconfigured" && agentIds(r).includes(id));
      const names = resources.slice(0, 4).map((r) => r.id).join(", ");
      const extra = resources.length > 4 ? ` and ${resources.length - 4} more` : "";
      list.append(el("li", `${id} · ${names ? names + extra : "No registered profile in inventory"}`));
    }
    section.append(list);
    return section;
  }
  function closeServiceRecovery() {
    $("serviceRecovery").hidden = true;
    $("serviceRecoveryDetails").replaceChildren();
  }
  $("dismissRecovery").onclick = () => {
    closeServiceRecovery();
    focusContent();
  };
  function showServiceRecovery(i, prior, outcome, snapshot) {
    const machine = snapshot?.find((m) => m.id === i.node && m.online);
    const r = machine?.resources.find((r) => r.id === i.id && r.unit === prior.unit && r.kind === prior.kind);
    const matchesNewRun = !!r && serviceState(r) === "Running" &&
      r.service.invocation !== prior.invocation;
    const unitVerified = outcome === "verified" && matchesNewRun;
    const unitResult = outcome !== "verified"
      ? "Restart was not verified. Inspect the service and its Activity receipt before retrying."
      : !r
        ? "Systemd verified the restart, but fresh inventory for this exact service is unavailable."
        : unitVerified
          ? "Systemd verified the restart; fresh inventory reports a running service."
          : "Systemd verified the restart, but fresh inventory no longer confirms a new running service.";
    const checks = el("ul");
    checks.append(el("li", unitResult));
    if (prior.kind === "messaging") {
      let web = "Messaging web: Not checked against a confirmed running service.";
      if (unitVerified) {
        web = r.messaging_web_responded === true ? "Messaging web: Endpoint responded."
          : r.messaging_web_responded === false ? "Messaging web: No matching response yet."
          : "Messaging web: No web health check configured.";
      }
      checks.append(el("li", web));
    }
    if (prior.kind === "hindsight") {
      const readiness = !unitVerified ? "Not checked against a confirmed running service."
        : r.hindsight_ready === true ? "Database readiness endpoint responded."
        : r.hindsight_ready === false ? "Database readiness not verified."
        : "No Hindsight health check configured.";
      checks.append(el("li", `Hindsight: ${readiness}`));
    }
    checks.append(el("li", "Agent and job recovery: Not verified. Check the original session or run a private test in the owning app."));
    const details = $("serviceRecoveryDetails");
    details.replaceChildren(
      text(`${i.node} / ${i.id} · ${prior.unit}. This is a snapshot from immediately after the restart attempt.`),
      checks,
      nativeLinks(i.node, i.id, null, "Open the owning application"),
    );
    $("serviceRecovery").hidden = false;
  }
  function confirm(m, r, action) {
    if (busy || intent) return;
    if (Date.now() - readAt > 60000) {
      $("notice").textContent =
        "Refresh the inventory before acting on this observation.";
      return;
    }
    intent = {
      ticket: window.managerRequestId(),
      node: m.id,
      id: r.id,
      revision: r.revision,
      action,
      prior: {unit: r.unit, kind: r.kind, invocation: r.service?.invocation},
    };
    $("question").textContent = cap(action) + " " + machineLabel(m) + " / " + r.id + "?";
    $("impact").textContent =
      action === "check"
        ? "Run the registered native check. Only its exit result is reported."
        : `${r.unit} · ${r.service.state}. This affects the entire service, including child processes. Registered agent IDs: ${r.agents.join(", ") || "none listed"}. Check the owning applications for work in progress before continuing.`;
    $("impactApps").replaceChildren();
    $("go").disabled = false;
    if (action !== "check" && r.kind === "hermes" && r.unit) {
      const impact = serviceImpact(m, r);
      $("impactApps").append(impact);
      refreshImpactNames(m, r, impact);
    } else if (action !== "check" && r.unit) {
      $("impactApps").append(registeredServiceImpact(m, r));
    }
    if (action !== "check")
      $("impactApps").append(
        ...otherMachineLinks(m, r),
        text("Inventory cannot establish active jobs or every affected user."),
        nativeLinks(m.id, r.id, r, "Current application bindings"),
      );
    if (action === "restart")
      $("impactApps").append(text("After restart, Manager checks the service again. Verify the original agent session separately."));
    // Keep the action below the complete impact list, including on narrow screens.
    if (r.unit && action !== "check")
      $("go").setAttribute("aria-describedby", "impactApps");
    else $("go").removeAttribute("aria-describedby");
    $("go").textContent = "Confirm " + action;
    $("confirm").showModal();
    $("cancel").focus();
  }
  $("go").onclick = async () => {
    if (!intent || busy || $("go").disabled) return;
    const {prior, ...i} = intent;
    intent = null;
    $("confirm").close();
    const actionView = location.href;
    const actionFocus = document.activeElement;
    if (Date.now() - readAt > 60000) {
      $("notice").textContent = "Observation expired. Refresh first.";
      return;
    }
    const current = session;
    lock(true);
    closeServiceRecovery();
    let message, outcome;
    const target = `${i.node} / ${i.id} · ${i.action}`;
    $("notice").textContent = target + " in progress…";
    try {
      const result = await api("act", i);
      outcome = result.outcome;
      message =
        target +
        ": " +
        result.outcome +
        ". " +
        ({
          unknown: "Inspect the target before another attempt.",
          refused: "State or grants changed.",
          passed: "Native command exited zero; warnings may remain.",
          failed: "Command failed. Check the target for partial changes.",
          verified: "Systemd state verified, not application readiness.",
        }[result.outcome] || "");
    } catch (e) {
      message =
        e.message === "409"
          ? "Duplicate request or machine busy. Check Activity."
          : `Outcome unknown for ${target}. Check Activity for ${i.ticket} and inspect the target before retrying.`;
    }
    if (session !== current) return;
    lock(false);
    const snapshot = await refresh(message);
    if (session !== current || i.action !== "restart") return;
    showServiceRecovery(i, prior, outcome, snapshot);
    if (location.href === actionView &&
        (document.activeElement === document.body || document.activeElement === actionFocus))
      focusContent("serviceRecoveryTitle");
  };
  function cancelConfirmation() {
    intent = null;
    $("confirm").close();
  }
  $("cancel").onclick = cancelConfirmation;
  $("confirm").oncancel = cancelConfirmation;
  $("close").onclick = () => $("workspace").close();
  $("workspace").onclose = () => {
    $("frame").replaceChildren();
    $("external").removeAttribute("href");
    $("appOrigin").textContent = "";
  };
  function isProfile(r) {
    return ["home", "hermes", "openclaw"].includes(r.kind) ||
      (["harness", "runtime"].includes(r.kind) && r.presence !== "unconfigured");
  }
  function agentIds(r) {
    if (r.agents.length) return r.agents;
    return isProfile(r) ? [r.id] : [];
  }
  function serviceState(r) {
    if (!r.unit) return "No unit";
    const s = r.service;
    if (!s) return "Unavailable";
    if (s.state === "failed") return "Failed";
    if (s.state === "inactive" && s.pid === 0) return "Stopped";
    if (
      s.state === "active" &&
      s.sub === "running" &&
      s.pid > 0 &&
      /^[a-fA-F0-9]{32}$/.test(s.invocation)
    )
      return "Running";
    return "Other";
  }
  function uptime(seconds) {
    if (!Number.isSafeInteger(seconds) || seconds < 0) return "unknown";
    const days = Math.floor(seconds / 86400),
      hours = Math.floor(seconds / 3600) % 24,
      minutes = Math.floor(seconds / 60) % 60;
    return [
      days && `${days}d`,
      (days || hours) && `${hours}h`,
      (days || hours || minutes) && `${minutes}m`,
      `${seconds % 60}s`,
    ]
      .filter(Boolean)
      .join(" ");
  }
  function observations(r) {
    const chips = [];
    const s = r.service;
    if (r.unit) {
      const status = serviceState(r);
      chips.push(
        badge(
          s ? `${status} · ${s.state}/${s.sub}` : "Unit unavailable",
          status === "Running" ? "good" : "warn",
        ),
      );
    }
    if (r.presence !== "unconfigured")
      chips.push(
        badge("Path " + r.presence, r.presence === "present" ? "" : "warn"),
      );
    if (r.listening !== null)
      chips.push(
        badge(
          r.listening ? "TCP open" : "TCP unavailable",
          r.listening ? "good" : "warn",
        ),
      );
    if (typeof r.messaging_web_responded === "boolean")
      chips.push(
        badge(r.messaging_web_responded ? "Messaging web responding" : "Messaging web not responding",
          r.messaging_web_responded ? "good" : "warn"),
      );
    if (typeof r.hindsight_ready === "boolean")
      chips.push(
        badge(r.hindsight_ready ? "Hindsight database ready" : "Hindsight readiness not verified",
          r.hindsight_ready ? "good" : "warn"),
      );
    return chips;
  }
  function resourceFindings(r) {
    const result = [];
    if (r.unit && serviceState(r) !== "Running") result.push("unit");
    if (["missing", "unavailable"].includes(r.presence)) result.push("path");
    if (r.listening === false) result.push("tcp");
    if (r.messaging_web_responded === false) result.push("messagingWeb");
    if (r.hindsight_ready === false) result.push("hindsightHealth");
    return result;
  }
  function paginate(items, draw, empty) {
    const out = $("content");
    if (!items.length) {
      out.append(el("p", empty, "empty-state"));
      return;
    }
    const pages = Math.ceil(items.length / pageSize);
    pageNumber = Math.min(pageNumber, pages);
    const start = (pageNumber - 1) * pageSize;
    const end = Math.min(start + pageSize, items.length);
    const status = el("span", `${number.format(start + 1)}–${number.format(end)} of ${number.format(items.length)}`, "results-count");
    status.setAttribute("role", "status");
    const controls = box("row result-pages", status);
    if (pages > 1) {
      for (const [label, offset, direction] of [["Previous", -1, "previous"], ["Next", 1, "next"]]) {
        const b = btn(label, () => {
          pageNumber += offset;
          saveRoute();
          render();
          const next = out.querySelector(`[data-page="${direction}"]:not(:disabled)`);
          (next || out.querySelector(".result-pages button:not(:disabled)"))?.focus();
        });
        b.dataset.page = direction;
        b.setAttribute("aria-label", label + " page");
        b.disabled = pageNumber + offset < 1 || pageNumber + offset > pages;
        controls.append(b);
      }
    }
    out.append(controls);
    draw(items.slice(start, end));
  }
  function applyFinding(value, coverage = false) {
    if (coverage) {
      $("product").value = "";
      $("query").value = "";
    }
    $("finding").value = !coverage && $("finding").value === value ? "" : value;
    pageNumber = 1;
    updateRoute();
    render();
    const selector = coverage ? ".stat-action" : `[data-finding="${value}"]`;
    $("overviewSummary").querySelector(selector)?.focus({ preventScroll: true });
  }
  function resource({ m, r, agentId }) {
    const label = hermesLabel(m, r);
    const identity = box("item-identity", el("h3", r.id),
      el("small", [machineLabel(m), ...r.agents].join(" · ")));
    if (isHermesProfile(r)) {
      const name = el("strong", label, "profile-label");
      name.dataset.hermesLabel = r.id;
      name.hidden = !label || label === r.id;
      identity.prepend(name);
    }
    if (agentId && !r.agents.length)
      identity.append(el("small", "Grouped by its own resource ID"));
    const observationsGroup = box("item-observations", box("row", ...observations(r)));
    if (r.unit) observationsGroup.append(el("code", r.unit));
    if (r.service) {
      if (serviceState(r) === "Running")
        observationsGroup.append(
          el("strong", `Uptime · ${uptime(r.service.uptime_seconds)}`),
        );
      observationsGroup.append(
        el(
          "small",
          `${r.service.pid ? "PID " + r.service.pid : "No main PID"} · ${r.service.restarts} automatic restarts · Unit file: ${r.service.unit_file_state || "unknown"}`,
        ),
      );
    }
    const controls = box("row controls");
    for (const app of apps.filter(
      (a) => a.node === m.id && a.resource === r.id && !absentBindings.has(bindingKey(a)),
    ))
      controls.append(launch(app));
    for (const a of r.actions) {
      const b = btn(
        cap(a),
        () => confirm(m, r, a),
        "action " + (a === "stop" ? "danger" : ""),
      );
      b.disabled = busy;
      controls.append(b);
    }
    if (tab === "Services" && !r.actions.some((action) => ["start", "stop", "restart"].includes(action))) {
      const state = serviceState(r);
      const reason = state === "No unit"
        ? "No user service registered."
        : state === "Unavailable"
          ? "The helper could not observe this user service. Check the unit and refresh."
          : state === "Other"
            ? "Systemd has not confirmed a running or stopped service. Refresh before acting."
            : "Service control was not offered by this machine. Check the node policy.";
      controls.append(el("small", reason));
    }
    if (!controls.childElementCount)
      controls.append(el("small", "Observation only"));
    if (tab === "Overview" || (tab === "Hermes" && r.presence !== "unconfigured") ||
        (tab === "Services" && ["home", "messaging"].includes(r.kind)))
      controls.append(inspectMachineButton(m.id, r.id));
    return box("card inventory-row", identity, box("item-kind", badge(names[r.kind])),
      observationsGroup, controls);
  }
  function hermesLabel(m, r) {
    if (r.kind !== "hermes") return undefined;
    const data = (discovery?.node === m.id ? discovery.data : undefined) ??
      (inspectedHermes?.node === m.id ? inspectedHermes.data : undefined);
    return ownHermesLabel(data?.labels, r.id);
  }
  function fetchInspectedHermes(m) {
    if (inspectedHermes?.node === m.id) return;
    const request = { node: m.id };
    inspectedHermes = request;
    api(`hermes/${encodeURIComponent(m.id)}`).then((data) => {
      if (inspectedHermes === request && data.node === m.id) request.data = data;
    }).catch((error) => {
      if (inspectedHermes === request && error.message === "401")
        logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
    }).finally(() => {
      if (inspectedHermes === request && tab === "Machines" &&
          inspectedMachine?.id === m.id && !intent && request.data) {
        for (const label of $("content").querySelectorAll("[data-hermes-label]")) {
          const name = ownHermesLabel(request.data.labels, label.dataset.hermesLabel);
          label.hidden = !name || name === label.dataset.hermesLabel;
          label.textContent = name || "";
        }
        const recipe = $("content").querySelector("[data-native-hermes]");
        const profile = m.resources.find((resource) => resource.id === inspectedMachine.target);
        if (recipe && profile) fillNativeHermes(recipe, m, profile);
      }
    });
  }
  function renderProfileServices(out, m, profile) {
    const units = m.resources.filter((unit) => linkedUnit(profile, unit));
    const section = el("section", null, "profile-services");
    section.setAttribute("aria-labelledby", "profile-services-title");
    const title = el("h2", "Linked Hermes services");
    title.id = "profile-services-title";
    section.append(title);
    if (!units.length) {
      section.append(text("No registered same-machine Hermes unit links to this profile. Its running state is unknown."));
    } else {
      section.append(text(units.length > 1
        ? "Multiple linked units. Verify ownership and routing before choosing one."
        : "This link comes from the current machine policy."));
      section.append(text("A running service does not establish profile readiness or session recovery."));
      // The profile row above owns controls for a unit registered on that same resource.
      if (units.includes(profile))
        section.append(text(`${profile.unit} · Attached to this profile resource. See its observation and actions above.`));
      const separate = units.filter((unit) => unit !== profile);
      if (separate.length)
        section.append(directory(separate.map((r) => resource({ m, r })), ["Resource", "Product", "Observation", "Actions"]));
    }
    out.append(section);
  }
  function nativeProfileIdentity(machine, resource) {
    const data = inspectedHermes?.node === machine.id ? inspectedHermes.data : undefined;
    const matches = (data?.roots || []).flatMap((root) => (root.profiles || [])
      .filter((profile) => profile.registered.includes(resource.id))
      .map((profile) => ({ root: root.id, id: profile.id })));
    return matches.length === 1 && /^[a-z0-9][a-z0-9_-]{0,63}$/.test(matches[0].id)
      ? matches[0] : null;
  }
  function renderLaunchChoices(out, machine, resource) {
    if (launchView?.target !== inspectedMachine || launchView.kind !== resource.kind)
      launchView = { target: inspectedMachine, kind: resource.kind, open: new Set() };
    const section = el("section", null, "profile-services launch-choices");
    const heading = el("h2", "Launch choices");
    heading.id = "launch-choices-title";
    section.setAttribute("aria-labelledby", heading.id);
    section.append(heading, text(`${machineLabel(machine)} / ${resource.id}`));
    const modes = [
      ["Native terminal", () => {
        const body = box("launch-choice-body");
        if (isHermesProfile(resource)) {
          body.append(text(machine.transport === "ssh"
            ? "Use an authorized terminal on this SSH machine with the account that owns the profile."
            : "Use a terminal on this machine with the account that owns the profile."));
          const hint = el("div");
          hint.dataset.nativeHermes = "";
          body.append(hint);
          fillNativeHermes(hint, machine, resource);
        } else {
          body.append(text("Run the installed client in your own terminal with its existing project, account and session state."),
            el("pre", "soulsteads run-native CLIENT"),
            text("Choose codex, opencode or pi. Use that client's own history to reopen an existing session."));
        }
        return body;
      }],
      ["Direct chat", () => {
        const body = box("launch-choice-body");
        if (loading.has("apps")) {
          body.append(text("Checking current application bindings…"));
        } else if (!available.apps) {
          body.append(text("Application bindings unavailable. Refresh before choosing a chat."));
        } else if (resource.kind === "messaging") {
          const exact = apps.filter((app) => app.node === machine.id && app.resource === resource.id
            && !absentBindings.has(bindingKey(app)));
          if (exact.length) {
            body.append(text("Open the registered Messaging application, sign in there, and choose its configured agent. Messaging owns the conversation and backend session."),
              box("row", ...exact.map((app) => {
                const link = externalApplicationLink(app);
                link.dataset.launchLink = JSON.stringify([app.name, app.url]);
                return link;
              })));
          } else body.append(text("No application is bound to this Messaging resource."));
        } else {
          body.append(text("Direct chat requires a Messaging application configured by its owner. This profile observation does not identify a Messaging session."),
            btn("View Messaging services", () => {
              viewMessagingServices(machine.id);
            }, "inspect"));
        }
        return body;
      }],
      ["Home-managed profile", () => {
        const body = box("launch-choice-body");
        if (isHermesProfile(resource)) {
          body.append(text("Agent Home can review an existing Hermes profile for a fresh native Codex session on Linux. Review the exact Hermes source, project, Codex account and model in an authorized terminal before approving a launch."),
            el("pre", "soulsteads run-hermes --help"),
            text("This owner workflow does not transfer a native Hermes session."));
        } else {
          body.append(text("Choose an existing Agent Home in the owner terminal. Preview its managed launch before running it."),
            el("pre", 'soulsteads run "$home" --dry-run'),
            text("Select the actual Agent Home locally. Manager does not prepare an account or move an existing session."));
        }
        return body;
      }],
    ];
    for (const [title, content] of modes) {
      const detail = el("details");
      detail.dataset.launchMode = title;
      detail.open = launchView.open.has(title);
      const summary = el("summary", title);
      const body = content();
      const related = body.querySelector("button");
      if (related) related.dataset.launchLink = "services";
      detail.append(summary, body);
      section.append(detail);
    }
    out.append(section);
  }
  function viewMessagingServices(machine = "") {
    navigate("Services", () => {
      for (const filter of ["query", "group", "serviceState"]) $(filter).value = "";
      $("machine").value = machine;
      $("product").value = "messaging";
    });
    focusContent();
  }
  function setupSkillstore(out, initial = {}) {
    const selectMachine = el("select");
    const status = text("");
    status.setAttribute("role", "status");
    const details = el("div");
    const controls = box("row");
    const title = el("h2", "Install Skillstore");
    out.append(title, text("Choose a machine whose owner approved exact native artifacts. Review the operation before confirming."),
      labelField(selectMachine, "Skillstore machine"), status, details, controls);
    let generation = 0;
    let choices = "";
    let binding = "";
    const outcomeText = {
      ready: "Ready for owner review.",
      verified: "Installation verified.",
      refused: "The machine declined the request. Review the current owner policy.",
      conflict: "Existing or changed local state requires owner review.",
      unknown: "Outcome unconfirmed. Check this receipt before another installation.",
      pending: "Installation is pending. Check this receipt for readback.",
    };
    async function operation(command, suffix = "", body) {
      const node = selectMachine.value;
      if (!node || !fleet.some((machine) => machine.id === node && machine.online)) return;
      const request = ++generation;
      const ownerSession = session;
      const current = () => request === generation && session === ownerSession
        && selectMachine.value === node && selectMachine.isConnected;
      const base = `skillstore-install/${encodeURIComponent(node)}`;
      details.replaceChildren();
      controls.replaceChildren();
      status.textContent = command === "confirm" ? "Installation requested…" : "Checking the selected machine…";
      const [action] = await Promise.allSettled([api(base + suffix, body)]);
      if (!current()) return;
      const [latest] = await Promise.allSettled([api(base + "/latest")]);
      if (!current()) return;
      if ([action, latest].some((result) => result.reason?.message === "401")) {
        logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
        return;
      }
      const result = action.value;
      const receipt = latest.value;
      status.textContent = result
        ? outcomeText[result.outcome] || "The machine did not return a known outcome."
        : command === "confirm" ? outcomeText.unknown
          : "Installation status unavailable. Check the connection, helper version and owner enrollment.";
      if (command === "confirm" && action.reason?.message === "409")
        status.textContent = "Confirmation was declined. Check the installation status and review again.";
      if (command !== "confirm" && result?.outcome === "ready" &&
          ["unknown", "pending"].includes(receipt?.outcome))
        status.textContent = outcomeText[receipt.outcome];
      if (result) {
        const artifact = el("p");
        artifact.append(el("strong", "Pinned artifact SHA-256 "), el("code", result.artifact_sha256));
        details.append(artifact);
        if (result.replaces_sha256) {
          const previous = el("p");
          previous.append(el("strong", "Replace current SHA-256 "), el("code", result.replaces_sha256));
          details.append(previous, text("Upgrade preserves the registry and unit. The previous executable bytes are kept privately. The user service must be stopped; Manager does not restart it."));
          if (result.outcome === "verified") status.textContent = "Upgrade verified. Service remains stopped.";
        }
        const facts = el("ul");
        for (const [label, verified] of [
          ["Pinned executable", result.executable_verified],
          ["Private registry", result.registry_initialized],
          ["User service definition", result.unit_present],
        ]) facts.append(el("li", label + (verified ? " · Verified" : " · Unconfirmed")));
        details.append(facts);
      }
      details.append(text("The installer leaves the service inactive. A unit definition does not verify a running service or a healthy registry."));
      const ticket = result?.ticket || (command === "readback" ? suffix.split("/").pop() : null)
        || (command === "confirm" && action.reason?.message !== "409" ? body.ticket : null)
        || receipt?.ticket;
      if (ticket) {
        details.append(text(`Receipt: ${ticket}`));
        controls.append(btn("Check installation receipt", () =>
          operation("readback", `/receipts/${encodeURIComponent(ticket)}`)));
      }
      controls.append(btn("Check installation status", () => operation("status")));
      if (result && latest.status === "fulfilled" &&
          !["unknown", "pending"].includes(receipt?.outcome) && result.outcome === "ready") {
        if (command === "preview" && /^[a-f0-9]{64}$/.test(result.revision || "")) {
          const upgrading = Boolean(result.replaces_sha256);
          details.append(text(upgrading
            ? "Confirm replacing only the pinned Skillstore executable on " + node + "."
            : "Confirm creation of the pinned executable, private registry and inactive user service definition on " + node + "."));
          controls.append(btn(upgrading ? "Confirm upgrade" : "Confirm installation", () => {
            if (current()) operation("confirm", "", { revision: result.revision, ticket: window.managerRequestId() });
          }, "primary"));
        } else controls.append(btn(result.replaces_sha256 ? "Preview upgrade" : "Preview installation", () => operation("preview", "/preview")));
      }
      if (result?.unit_present)
        details.append(text("If the user service is newly installed, reload the owner’s user service configuration locally and refresh here. Manager does not reload or enable user services."));
      const exactUnit = serviceResource(fleet.find((entry) => entry.id === node));
      if (exactUnit)
        controls.append(btn("Inspect registered Skillstore service", () => inspectMachine(node, exactUnit.id)));
      for (const button of controls.querySelectorAll("button")) button.type = "button";
      controls.querySelector("button")?.focus({ preventScroll: true });
    }
    function serviceResource(machine) {
      return machine?.resources.find((resource) =>
        resource.kind === "skillstore" && resource.unit === "soulsteads-agent-skillstore.service");
    }
    function refreshMachines(node = selectMachine.value, ticket = "") {
      const machine = fleet.find((entry) => entry.id === node);
      const options = sorted(fleet.map((entry) => entry.id)).map((id) => {
        const { transport, vault_ssh } = fleet.find((entry) => entry.id === id);
        return [id, transport, Boolean(vault_ssh)];
      });
      const nextChoices = JSON.stringify(options);
      if (choices !== nextChoices) {
        selectMachine.replaceChildren(new Option("Choose a registered machine", ""), ...options.map(
          ([id, transport, vaultSSH]) => new Option(id + (vaultSSH ? " · Vault SSH" : transport === "ssh" ? " · SSH" : " · Local"), id)));
        choices = nextChoices;
        selectMachine.value = machine ? node : "";
      }
      const nextBinding = JSON.stringify([machine?.id, machine?.transport, machine?.online, serviceResource(machine)?.id]);
      if (binding === nextBinding) return;
      binding = nextBinding;
      generation++;
      const restoreFocus = controls.contains(document.activeElement);
      details.replaceChildren();
      controls.replaceChildren();
      status.textContent = node && !machine?.online ? "Machine unavailable. Refresh its inventory before reviewing." : "";
      if (restoreFocus) selectMachine.focus({ preventScroll: true });
      if (machine?.online) {
        if (ticket) void operation("readback", `/receipts/${encodeURIComponent(ticket)}`);
        else void operation("status");
      }
    }
    selectMachine.onchange = () => refreshMachines();
    refreshMachines(initial.node, initial.ticket);
    return refreshMachines;
  }
  function fillNativeHermes(out, machine, resource) {
    const selected = nativeProfileIdentity(machine, resource);
    out.replaceChildren();
    if (selected && resource.presence === "present") {
      out.append(text(`Approved root ID: ${selected.root} · Canonical profile: ${selected.id}`),
        text("Replace the placeholder with the matching Hermes parent root on the owner machine. Run this check first."),
        el("pre", `HERMES_HOME='/absolute/hermes-parent' hermes --profile ${selected.id} profile`),
        text("Start chat only after the check reports the intended profile and path."),
        el("pre", `HERMES_HOME='/absolute/hermes-parent' hermes --profile ${selected.id} chat`));
    } else {
      out.append(text("The native profile and root could not be confirmed from current Manager inventory. Identify the exact root and canonical profile in the owner terminal."),
        el("pre", "hermes profile list"));
    }
  }
  function renderProfilePolicy(out, machine, profile) {
    const section = el("section", null, "profile-services");
    const title = el("h2", "Manager registration");
    section.append(title, text(`${machineLabel(machine)} / ${profile.id}`));
    if (profile.unit || profile.listening !== null || profile.actions.includes("check")) {
      policyDraft = null;
      section.append(text("This resource also contains a service, check or port observation. Review its existing policy on the owner machine."));
      out.append(section);
      return;
    }
    const draft = policyDraft ??= { target: inspectedMachine, open: false, operation: "rename", name: "" };
    const review = el("details");
    review.open = draft.open;
    const operation = el("select");
    for (const [value, label] of [
      ["rename", "Set display name"],
      ["clear", "Clear display name"],
      ["remove", "Remove registration"],
    ]) operation.add(new Option(label, value));
    const onlyResource = machine.resources.length === 1;
    operation.querySelector('option[value="remove"]').disabled = onlyResource;
    operation.value = draft.operation;
    operation.dataset.policyField = "operation";
    const name = el("input");
    name.value = draft.name;
    name.dataset.policyField = "name";
    const nameField = labelField(name, "New display name");
    const command = el("pre");
    const status = text("");
    status.setAttribute("role", "status");
    const quote = (value) => "'" + value.replaceAll("'", "'\"'\"'") + "'";
    const selector = `${machine.id} "$policy" ${profile.id}`;
    function update() {
      const rename = operation.value === "rename";
      nameField.hidden = !rename;
      const value = name.value.trim();
      const valid = value && [...value].length <= 64 && !/[\p{Cc}\u202a-\u202e\u2066-\u2069]/u.test(value);
      const option = rename ? valid && `--display-name=${quote(value)}`
        : operation.value === "remove" ? !onlyResource && "--remove" : "--clear-display-name";
      status.textContent = rename && !valid ? "Enter a display name of up to 64 characters." : "";
      command.textContent = [
        "umask 077",
        "policy='/absolute/private/node.toml'",
        "staged='/absolute/private/node.toml.staged'",
        `soulsteads-agent-manager inspect-hermes-registration ${selector}`,
        option ? `soulsteads-agent-manager stage-hermes-registration ${selector} --expected-sha256 SOURCE_SHA256 --output "$staged" ${option}` : "",
        option ? 'diff -u -- "$policy" "$staged"' : "",
      ].filter(Boolean).join("\n");
    }
    operation.onchange = () => { draft.operation = operation.value; update(); };
    name.oninput = () => { draft.name = name.value; update(); };
    review.ontoggle = () => { draft.open = review.open; };
    update();
    const bindings = apps.filter((app) => app.node === machine.id && app.resource === profile.id);
    const summary = el("summary", "Prepare registration change");
    summary.dataset.policyField = "summary";
    review.append(summary,
      text(machine.transport === "ssh"
        ? "Run these commands in an authorized admin terminal on the selected SSH machine."
        : "Run these commands as the policy owner on this machine."),
      text("Use a Manager CLI that supports stage-hermes-registration. Set the actual policy and a new private staging path. Replace SOURCE_SHA256 with the exact hash printed by inspection."),
      box("row hermes-filters", labelField(operation, "Registration change"), nameField), status, command,
      onlyResource ? text("This is the machine's only registered resource. Register another observation first or retire the machine from Manager inventory.") : "",
      text("The command only stages the registration. Removing it preserves Hermes data and shared service grants."),
      text(loading.has("apps") ? "Checking current application bindings…"
        : !available.apps ? "Application bindings could not be checked. Confirm separately before removing this registration."
        : bindings.length ? `Review these application bindings before removal: ${bindings.map((app) => app.name).join(", ")}.`
          : "No application bindings are registered to this exact resource."),
      text("Review the diff, confirm the active file still has the same hash, and wait for pending actions before the owner installs the staged policy. Refresh to verify the registration."));
    section.append(review);
    out.append(section);
  }
  function manualHermes(node) {
    navigate("Setup", () => { setupDefaults = { node, kind: "hermes" }; });
    focusContent();
  }
  async function checkHermesHelper(node) {
    const current = session;
    try {
      const data = await api(`hermes/${encodeURIComponent(node)}`);
      return current === session && data.node === node && Array.isArray(data.roots);
    } catch (error) {
      if (current === session && error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      return false;
    }
  }
  function startDiscovery(node) {
    const request = { node };
    discovery = request;
    renderDiscovery(node);
    api(`hermes/${encodeURIComponent(node)}`).then((data) => {
      if (discovery === request) request.data = data;
    }).catch((error) => {
      if (discovery !== request) return;
      if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      else request.unavailable = true;
    }).finally(() => {
      if (discovery === request && tab === "Hermes" && $("machine").value === node) {
        renderDiscovery(node);
        render();
      }
    });
  }
  function renderDiscovery(node) {
    const panel = $("discoveryResults");
    panel.replaceChildren();
    if (!node) {
      panel.append(text("Choose a machine to discover profiles in its approved Hermes roots and review policy additions."));
      return;
    }
    const machine = fleet.find((m) => m.id === node);
    if (machine) panel.append(box("row discovery-context", badge(machine.transport === "ssh" ? "SSH machine" : "Local machine"),
      el("strong", node)));
    const { data, unavailable } = discovery || {};
    if (!data) {
      const message = unavailable
        ? "Discovery unavailable. Check the machine connection and helper version, or add a profile manually."
        : "Checking approved Hermes roots…";
      const status = text(message);
      status.setAttribute("role", "status");
      panel.append(status);
      return;
    }
    if (!data.roots.length) {
      panel.append(text("This machine has no approved discovery roots. You can still add a profile manually."));
      const remedy = el("details");
      remedy.append(el("summary", "Enable discovery on this machine"),
        text("Ask the owner of this machine to append an approved Hermes parent root to its existing helper policy. For SSH, make the change on the remote machine and use a helper version that supports Hermes discovery."),
        el("pre", '[[hermes_root]]\nid = "user"\npath = "/absolute/approved/hermes-parent"'),
        text(`Run soulsteads-agent-manager check-policy ${node} with that policy path, then refresh here.`));
      panel.append(remedy);
      return;
    }
    const root = el("select");
    root.id = "hermesRoot";
    root.setAttribute("aria-label", "Approved root");
    for (const entry of data.roots) root.add(new Option(entry.id, entry.id));
    const query = el("input");
    query.type = "search";
    query.placeholder = "Name or ID";
    query.setAttribute("aria-label", "Search Hermes profiles");
    const results = el("div");
    const review = el("div");
    review.className = "hermes-review";
    const fill = () => {
      results.replaceChildren();
      review.replaceChildren();
      const profiles = data.roots.find((entry) => entry.id === root.value)?.profiles;
      if (!profiles) {
        results.append(text("This root could not be inspected safely. Previously registered profiles remain separate."));
        return;
      }
      const term = query.value.trim().toLowerCase();
      const options = profiles.filter((p) => [p.display_name, p.id, ...p.registered].some((value) =>
        value?.toLowerCase().includes(term)));
      if (!options.length) {
        results.append(text(term ? "No matching profiles." : "No eligible profiles found in this root."));
        return;
      }
      const profile = el("select");
      profile.setAttribute("aria-label", "Discovered profile");
      profile.add(new Option("Choose a profile", ""));
      const groups = {
        "Already registered": options.filter((p) => p.registered.length),
        "Available to register": options.filter((p) => !p.registered.length && p.can_register),
        "Requires manual setup": options.filter((p) => !p.registered.length && !p.can_register),
      };
      const counts = box("row discovery-counts");
      for (const [label, entries] of Object.entries(groups)) {
        if (!entries.length) continue;
        const group = el("optgroup");
        group.label = label;
        for (const p of entries) {
          const name = p.display_name && p.display_name !== p.id ? `${p.display_name} (${p.id})` : p.id;
          const status = p.registered.length ? "Registered" : "Discovered";
          group.append(new Option(`${name} · ${status}`, p.id));
        }
        profile.append(group);
        const registered = label === "Already registered";
        counts.append(badge(`${registered ? "Registered" : label} · ${number.format(entries.length)}`, registered ? "good" : ""));
      }
      profile.onchange = () => {
        review.replaceChildren();
        const entry = options.find((p) => p.id === profile.value);
        if (!entry) return;
        const status = entry.registered.length ? "Registered"
          : entry.can_register ? "Available to register" : "Requires manual setup";
        review.append(
          box("row profile-heading", el("h3", entry.display_name || entry.id),
            badge(status, entry.registered.length ? "good" : "")),
          text(`${node} / ${root.value} / ${entry.id}`),
        );
        if (entry.registered.length === 1 && machine) {
          const rootId = root.value;
          const route = "hermes-skillstore-plugin/" +
            [node, rootId, entry.id].map(encodeURIComponent).join("/");
          const current = session;
          const pane = el("div");
          const status = el("p");
          status.setAttribute("aria-live", "polite");
          const buttons = box("row");
          const stillSelected = () => current === session && pane.isConnected &&
            tab === "Hermes" && $("machine").value === node &&
            root.value === rootId && profile.value === entry.id;
          const report = ({ outcome, version, review }) => {
            if (!stillSelected()) return;
            buttons.replaceChildren();
            if (outcome === "ready" && review) {
              status.textContent = `Ready to install Skillstore ${version} in ${node} / ${rootId} / ${entry.id}. It will remain disabled. No settings, skills, or registry data will change.`;
              const confirm = btn("Install disabled plugin", async () => {
                if (!stillSelected() || confirm.disabled) return;
                for (const button of buttons.querySelectorAll("button")) button.disabled = true;
                status.textContent = "Installing the verified release files…";
                try {
                  const answer = await api(route, { review });
                  report(answer);
                } catch (error) {
                  if (!stillSelected()) return;
                  buttons.replaceChildren();
                  if (error.message === "401") logout("Access key not accepted.");
                  else status.textContent = "Installation was not verified. Review the current state before trying again.";
                }
              });
              buttons.append(confirm, btn("Cancel plugin install", () => {
                buttons.replaceChildren();
                status.textContent = "Cancelled. No changes made.";
              }));
            } else if (outcome === "installed" || outcome === "present") {
              status.textContent = outcome === "installed"
                ? `Skillstore ${version} was installed and is disabled. Configure and enable it separately in Hermes when ready.`
                : `The verified Skillstore ${version} files are already present and disabled. No changes made.`;
            } else if (outcome === "changed") {
              status.textContent = "The profile or approval changed. Review it again before installing.";
            } else {
              status.textContent = "Plugin installation could not be verified. Check the owner’s grant, staged release files, and selected profile before retrying.";
            }
          };
          const setup = el("a", "Prepare the owner’s Skillstore plugin grant");
          setup.href = "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/hermes-skillstore-plugin.md";
          setup.target = "_blank";
          setup.rel = "noopener noreferrer";
          let previewing = false;
          const opener = btn("Review Skillstore plugin install", async () => {
            if (previewing || buttons.querySelector("button:disabled")) return;
            previewing = true;
            buttons.replaceChildren();
            status.textContent = "Checking the selected profile and staged files…";
            try { report(await api(route)); } catch (error) {
              if (!stillSelected()) return;
              if (error.message === "401") logout("Access key not accepted.");
              else status.textContent = "Plugin installation is unavailable on this helper.";
            } finally {
              previewing = false;
            }
          });
          pane.append(box("row", opener, setup), status, buttons);
          review.append(pane);
        }
        if (backup && machine) {
          const rootId = root.value;
          const backupEntry = el("div");
          review.append(backupEntry);
          const current = session;
          const route = [node, rootId, entry.id].map(encodeURIComponent).join("/");
          const stillSelected = () => current === session && backupEntry.isConnected &&
            tab === "Hermes" && $("machine").value === node && root.value === rootId && profile.value === entry.id;
          api(`skillstore-backup/${route}`).then(({ destinations }) => {
            if (!stillSelected()) return;
            if (destinations.length) {
              const opener = btn("Back up skills to Skillstore", () => {
                openBackup({ node, root: rootId, profile: entry.id, transport: machine.transport, vault: !!machine.vault_ssh }, opener);
              });
              backupEntry.replaceChildren(opener);
            } else {
              backupEntry.replaceChildren(text("Ask the owner of this machine to enroll a private Skillstore destination for this profile."));
            }
          }).catch((error) => {
            if (!stillSelected()) return;
            if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
            else backupEntry.replaceChildren(text("Skillstore backup eligibility is unavailable. Check the approved helper and connection."));
          });
        }
        if (entry.registered.length) {
          review.append(text(`Current policy resources: ${entry.registered.join(", ")}.`),
            box("row", ...entry.registered.map((resource) => inspectMachineButton(node, resource))));
        } else if (entry.can_register) {
          const details = el("details");
          const preview = el("div");
          details.append(el("summary", "Review policy addition"),
            text("On the selected machine, make a private staging copy of the existing helper policy and append this resource to the copy. Keep its existing machine ID, resources and bindings."),
            preview,
            text(`Run soulsteads-agent-manager check-policy ${node} with the staged policy path. Once it passes, wait for pending actions, preserve a backup, and install the checked policy at the existing path. Then refresh and confirm the profile is registered.`));
          const selection = [node, root.value, entry.id].map(encodeURIComponent).join("/");
          let generation = 0;
          async function refreshPreview() {
            const opened = ++generation;
            preview.replaceChildren();
            if (!details.open) return;
            const isCurrent = () => opened === generation && details.open &&
              details.isConnected && tab === "Hermes" && $("machine").value === node;
            preview.append(text("Checking the current registration…"));
            try {
              const draft = (await api(`hermes/${selection}`)).draft;
              if (!isCurrent()) return;
              if (!draft) {
                preview.replaceChildren(text("This profile no longer has an available addition. Refresh the selected machine."));
                return;
              }
              const snippet = el("textarea");
              snippet.value = [
                "[[resource]]",
                `id = ${JSON.stringify(draft.resource)}`,
                'kind = "hermes"',
                `path = ${JSON.stringify(draft.path)}`,
                `agents = [${JSON.stringify(draft.agent)}]`,
              ].join("\n");
              snippet.readOnly = true;
              snippet.rows = 6;
              snippet.setAttribute("aria-label", "Policy addition");
              preview.replaceChildren(snippet);
            } catch (error) {
              if (!isCurrent()) return;
              if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
              else preview.replaceChildren(el("p",
                "The policy addition is unavailable. Close and reopen this review to retry, or use manual setup.", "warning"));
            }
          }
          new MutationObserver(refreshPreview).observe(details, {
            attributes: true,
            attributeFilter: ["open"],
          });
          review.append(details);
        } else {
          review.append(text("Choose an unused resource ID in manual setup. An automatic policy addition is unavailable."));
        }
      };
      results.append(counts, labelField(profile, "Discovered profile"));
    };
    root.onchange = fill;
    query.oninput = fill;
    const fields = box("hermes-filters", labelField(root, "Approved root"),
      labelField(query, "Search profiles"));
    panel.append(box("discovery-workspace", box("discovery-selector", fields, results), review));
    fill();
  }
  function resetHermesInstall() {
    const guide = $("hermesInstall");
    guide.open = false;
    delete guide.dataset.node;
    $("hermesInstallTarget").textContent = "Select a machine first.";
    $("hermesInstallSteps").hidden = true;
  }
  function showHermesInstallTarget(node) {
    const guide = $("hermesInstall");
    if (guide.dataset.node !== node) {
      resetHermesInstall();
      guide.dataset.node = node;
    }
    const machine = fleet.find((entry) => entry.id === node);
    const target = $("hermesInstallTarget");
    const steps = $("hermesInstallSteps");
    if (!machine) {
      target.textContent = node
        ? `Target: ${node}. Inventory unavailable. Check the host before making changes.`
        : "Select a machine first.";
      steps.hidden = true;
      return;
    }
    const connection = machine.vault_ssh ? "Vault-backed SSH" :
      machine.transport === "ssh" ? "SSH" : "Local";
    target.textContent = `Target: ${machineLabel(machine)} · ${connection}. ${machine.online
      ? "Inventory available." : "Inventory unavailable. Check the host before making changes."}`;
    steps.hidden = false;
  }
  function syncDiscovery(node) {
    const panel = $("hermesDiscovery");
    if (tab !== "Hermes") {
      panel.hidden = true;
      return;
    }
    const previous = panel.hidden;
    panel.hidden = false;
    showHermesInstallTarget(node);
    if (!node) discovery = null;
    if (node && discovery?.node !== node) startDiscovery(node);
    else if (previous || panel.dataset.node !== node) renderDiscovery(node);
    panel.dataset.node = node;
  }
  function inspectAgent(id) {
    navigate("Agents", () => { inspectedAgent = id; });
    focusContent("agent-detail-title");
  }
  function backToAgents() {
    history.back();
  }
  function inspectMachine(id, target = "") {
    navigate("Machines", () => { inspectedMachine = { id, target }; });
    focusContent("machine-detail-title");
  }
  function inspectMachineButton(id, target = "") {
    const b = btn(target ? "Inspect resource" : "Inspect machine", () => inspectMachine(id, target), "inspect");
    b.setAttribute("aria-label", target ? `Inspect resource ${id} / ${target}` : `Inspect machine ${id}`);
    return b;
  }
  function renderProfilePlugins(out, machine, resource) {
    const panel = el("details", undefined, "card hermes-plugins");
    panel.append(el("summary", "Hermes plugins"));
    const content = el("div");
    const status = el("p");
    status.setAttribute("role", "status");
    const intro = text("This view shows direct plugin installations reported for this profile, not bundled plugins or live runtime state. Removing plugins is not available in Manager yet.");
    const scope = text(`${machineLabel(machine)} / ${resource.id}`);
    const route = `hermes-plugins/${encodeURIComponent(machine.id)}/${encodeURIComponent(resource.id)}`;
    let generation = 0;
    let pending = false;
    const refresh = btn("Refresh plugins", () => load());
    panel.append(scope, intro, status, content, refresh);
    out.append(panel);
    function current(request, originalSession) {
      return request === generation && originalSession === session && panel.isConnected && panel.open;
    }
    function show(reply, message = "") {
      content.replaceChildren();
      status.textContent = message;
      if (reply.outcome === "not_enrolled") {
        status.textContent = "Plugin inventory isn’t granted for this profile. The machine owner can enable it in the helper policy.";
        return;
      }
      if (!["listed", "verified"].includes(reply.outcome)) {
        status.textContent = message || "Plugin inventory is unavailable. Check the enrolled helper and profile.";
        return;
      }
      if (!reply.plugins.length) {
        content.append(text("No supported direct plugin installations were found."));
        return;
      }
      const labels = { enabled: "Enabled in config", disabled: "Disabled in config", not_enabled: "Not enabled in config", unsupported: "Managed outside this view" };
      const list = el("ul");
      for (const plugin of reply.plugins) {
        const item = el("li");
        item.append(box("row", el("strong", plugin.id), badge(labels[plugin.status] || "Unknown")));
        if (plugin.can_disable) {
          const start = btn(`Disable ${plugin.id}`, () => {
            if (pending || item.querySelector(".plugin-confirmation")) return;
            const confirm = box("plugin-confirmation", text(`Disable ${plugin.id} on ${machineLabel(machine)} / ${resource.id}? Hermes may reload the running gateway. Plugin files will stay installed.`));
            const cancel = btn("Cancel", () => {
              confirm.remove();
              start.hidden = false;
              start.focus();
            });
            const submit = btn("Confirm disable", () => act(plugin.id, reply.revision));
            confirm.append(box("row", cancel, submit));
            item.append(confirm);
            start.hidden = true;
            cancel.focus();
          });
          item.append(start);
        }
        list.append(item);
      }
      content.append(list);
    }
    async function load() {
      if (pending || !panel.open) return;
      const request = ++generation, originalSession = session;
      status.textContent = "Checking profile plugins…";
      content.replaceChildren();
      try {
        const reply = await api(route);
        if (current(request, originalSession)) show(reply);
      } catch (error) {
        if (!current(request, originalSession)) return;
        if (error.message === "401") logout("Access key not accepted.");
        else status.textContent = "Plugin inventory is unavailable. Check the enrolled helper and connection.";
      }
    }
    async function act(plugin, revision) {
      if (pending || !panel.open) return;
      const request = ++generation, originalSession = session;
      pending = true;
      refresh.disabled = true;
      content.replaceChildren();
      status.textContent = "Waiting for Hermes to confirm the change…";
      try {
        const reply = await api(route, { action: "disable", plugin, revision });
        if (!current(request, originalSession)) return;
        const notes = {
          verified: `${plugin} is disabled in this profile’s saved config.`,
          stale: "The profile changed after this list was opened. Refresh and review before trying again.",
          refused: "The helper didn’t authorize this change. Refresh the profile’s permissions.",
          unknown: "The change could not be confirmed. Refresh to check the saved state before trying again.",
        };
        show(reply, notes[reply.outcome]);
      } catch (error) {
        if (!current(request, originalSession)) return;
        if (error.message === "401") logout("Access key not accepted.");
        else status.textContent = "The change could not be confirmed. Refresh to check the saved state before trying again.";
      } finally {
        pending = false;
        refresh.disabled = false;
        if (current(request, originalSession)) refresh.focus();
        else if (panel.open && panel.isConnected && originalSession === session) void load();
      }
    }
    panel.addEventListener("toggle", () => {
      if (panel.open) void load();
      else generation++;
    });
  }
  function machineNameKey(name) {
    if (name.includes(":")) {
      try {
        // Normalize an IPv6 display address without resolving DNS or SSH aliases.
        return new URL(`http://[${name}]/`).hostname;
      } catch {
        // An unrecognized display label is still usable as text.
      }
    }
    return name.toLowerCase();
  }
  function distinctMachineLabel(machine, machines) {
    const name = machine.hostname || machine.id;
    const key = machineNameKey(name);
    const collision = machines.some((other) => other.id !== machine.id &&
      machineNameKey(other.hostname || other.id) === key);
    return collision ? `${name} · ${machine.id}` : name;
  }
  function machineLabel(machine) {
    return distinctMachineLabel(machine, fleet);
  }
  function machineOptions(ids) {
    const byId = new Map(fleet.map((machine) => [machine.id, machine]));
    const machines = [...ids].map((id) => byId.get(id) || { id });
    return machines.map((machine) => [machine.id, distinctMachineLabel(machine, machines)])
      .sort(([a, left], [b, right]) => left.localeCompare(right) || a.localeCompare(b));
  }
  function hostLabel(id) {
    const machine = fleet.find((entry) => entry.id === id);
    return machine ? machineLabel(machine) : id;
  }
  function openTailnet() {
    window.ManagerTailnet.open(api, openMachineEnrollment, () => session);
  }
  function openMachineEnrollment(peer) {
    const opener = document.activeElement;
    const modal = el("dialog", undefined, "card");
    const title = el("h2", "Add machine");
    title.id = "machine-enrollment-title";
    modal.setAttribute("aria-labelledby", title.id);
    modal.id = "machine-enrollment";
    const editor = el("form", undefined, "setup");
    editor.autocomplete = "off";
    const status = el("p");
    status.setAttribute("role", "status");
    const field = (caption, name, type, max, required = true) => {
      const input = el("input");
      input.name = name;
      input.type = type;
      input.maxLength = max;
      input.required = required;
      editor.append(labelField(input, caption));
      return input;
    };
    modal.append(title, text("Use the hostname or IP of a machine you administer. For a new Linux machine, save the trusted host key, generate a dedicated SSH key in Vault, approve its binding and choose Prepare host. You can also use a helper you set up separately."),
      box("row", (() => {
        const guide = el("a", "Remote helper setup ↗");
        guide.href = "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/operations.md#additional-machines";
        guide.target = "_blank";
        guide.rel = "noopener noreferrer";
        return guide;
      })()), editor);
    const host = field("Hostname or IP address", "host", "text", 253);
    const id = field("Machine ID (must match the remote helper)", "id", "text", 64);
    if (typeof peer?.ip === "string") {
      host.value = peer.ip;
      if (/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/.test(peer.name)) id.value = peer.name;
      editor.append(text("Selected tailnet peer " + (peer.dns || peer.name) + ". Verify its SSH key independently."));
    }
    const hostGuide = el("details", null, "machine-host-guide");
    const helperLabel = el("label", "Remote helper executable");
    const helperPath = el("input");
    helperPath.placeholder = "/home/owner/bin/soulsteads-agent-manager";
    helperLabel.append(helperPath);
    const policyLabel = el("label", "New remote policy file");
    const policyPath = el("input");
    policyPath.placeholder = "/home/owner/manager/node.toml";
    policyLabel.append(policyPath);
    const planStatus = el("p");
    planStatus.setAttribute("role", "status");
    const commands = el("pre");
    const copy = btn("Copy host instructions", async () => {
      try { await navigator.clipboard.writeText(commands.textContent); planStatus.textContent = "Host instructions copied."; }
      catch { planStatus.textContent = "Select the instructions below and copy them."; }
    });
    copy.type = "button";
    copy.hidden = true;
    const makePlan = btn("Build host instructions", async () => {
      makePlan.disabled = true;
      planStatus.textContent = "Preparing host instructions…";
      try {
        const result = await api("remote-node-plan", { node: id.value, helper: helperPath.value, policy: policyPath.value });
        commands.textContent = result.text;
        copy.hidden = false;
        planStatus.textContent = "Review these instructions with the host owner before running them.";
      } catch { commands.textContent = ""; copy.hidden = true; planStatus.textContent = "Enter a valid machine ID and distinct absolute paths without quotes, backslashes, dollar signs, backticks or percent signs."; }
      finally { makePlan.disabled = false; }
    });
    makePlan.type = "button";
    hostGuide.append(el("summary", "Prepare the remote host"), text("Enter the machine ID above, then provide the paths on the remote host. The instructions only create a new empty policy and show the restricted public-key entry."), helperLabel, policyLabel, box("row", makePlan, copy), planStatus, commands);
    editor.append(hostGuide);
    id.pattern = "[A-Za-z0-9][A-Za-z0-9_.\\-]{0,63}";
    const user = field("SSH username", "user", "text", 64);
    user.pattern = id.pattern;
    const port = field("SSH port", "port", "number", 5);
    port.min = "1";
    port.max = "65535";
    port.value = "22";
    const group = field("Group (optional)", "group", "text", 64, false);
    group.pattern = id.pattern;
    const hostKey = field("Trusted SSH host public key", "hostKey", "text", 4500);
    editor.append(text("Copy the host’s public key from a trusted console or operator. Never paste a private key here; store your SSH login key in Vault."));
    const confirmed = field("I verified these connection settings and the host public key", "confirmed", "checkbox", 1);
    const cancel = btn("Close", () => modal.close());
    cancel.type = "button";
    const vaultButton = btn("Open Vault", () => {
      modal.close();
      navigate("Vault");
      focusContent();
    }, "inspect");
    vaultButton.type = "button";
    const save = btn("Save machine", null, "primary");
    save.type = "submit";
    editor.append(box("row", save, vaultButton, cancel), status);
    const signedIn = session;
    function availability() {
      const ready = Boolean(activeVaultSession());
      vaultButton.hidden = ready;
      save.disabled = !ready;
      if (!ready) status.textContent = "Unlock Vault first. Then return here to add the machine.";
      return ready;
    }
    availability();
    let pending = false;
    editor.onsubmit = async (event) => {
      event.preventDefault();
      if (pending || session !== signedIn || !availability() || !confirmed.checked) return;
      const [algorithm, key] = hostKey.value.trim().split(/\s+/);
      if (!algorithm || !key) {
        status.textContent = "Enter the SSH host public key, including its key type.";
        return;
      }
      status.textContent = "Saving the machine…";
      pending = true;
      save.disabled = true;
      cancel.disabled = true;
      try {
        const result = await api("machine-enrollments", {
          id: id.value, group: group.value,
          target: {host: host.value.trim(), user: user.value, port: Number(port.value), host_key: algorithm + " " + key},
        });
        if (!modal.open || session !== signedIn) return;
        status.textContent = `${result.hostname} is saved. Open Vault to review its SSH binding. Manager will not contact this machine until you approve the binding.`;
        status.tabIndex = -1;
        status.focus();
        for (const input of editor.querySelectorAll("input")) input.disabled = true;
        save.hidden = true;
        vaultButton.hidden = false;
        void refresh();
      } catch (error) {
        if (!modal.open || session !== signedIn) return;
        if (error.message === "401") {
          modal.close();
          logout("Your session ended. Sign in again.");
          return;
        }
        status.textContent = ({
          "400": "Check the hostname or IP, machine ID, SSH user, port, and trusted host public key.",
          "404": "This is a Manager build without machine enrollment support.",
          "409": "This machine ID or SSH destination is already registered, or the fleet is full.",
          "423": "Vault locked before the machine was saved. Unlock it and try again.",
        })[error.message] || "The save could not be confirmed. Refresh the machine list before trying again.";
        save.disabled = false;
        vaultButton.hidden = Boolean(activeVaultSession());
      } finally {
        pending = false;
        cancel.disabled = false;
      }
    };
    modal.addEventListener("cancel", (event) => { if (pending) event.preventDefault(); });
    modal.addEventListener("close", () => {
      modal.remove();
      if (opener?.isConnected) opener.focus();
    }, {once: true});
    document.body.append(modal);
    modal.showModal();
  }
  function renderMachine(out, grid, { id, target }) {
    const m = fleet.find((entry) => entry.id === id);
    const title = el("h2", `Machine: ${hostLabel(id)}`);
    title.id = "machine-detail-title";
    title.tabIndex = -1;
    out.append(btn("Back to results", () => history.back(), "back-button"), title);
    if (m?.hostname && m.hostname !== id) out.append(text(`Machine ID: ${id}`));
    if (!target) out.append(box("row", btn("View storage", () => {
      navigate("Storage", () => { storageSelection = { machine: id, group: m?.group || "" }; });
      focusContent();
    }, "inspect"), btn("View containers", () => {
      navigate("Containers", () => containers.scopeMachine(id));
      focusContent();
    }, "inspect"), btn("View services", () => {
      navigate("Services", () => {
        for (const filter of ["query", "group", "product", "serviceState"]) $(filter).value = "";
        selectServiceMachine(id);
      });
      focusContent();
    }, "inspect")));
    if (m?.online) {
      out.append(text([`Reporting • ${m.transport.toUpperCase()}`, m.group, `${m.resources.length} observed resources`].filter(Boolean).join(" · ")));
      const matches = target ? m.resources.filter((r) => r.id === target) : m.resources;
      paginate(matches.map((r) => ({ m, r })), (rows) => grid(rows.map(resource)),
        target ? "This resource is absent from the current inventory." : "No resources reported.");
      if (target && matches[0] && isHermesProfile(matches[0])) {
        fetchInspectedHermes(m);
        renderProfileServices(out, m, matches[0]);
        renderProfilePolicy(out, m, matches[0]);
        renderProfilePlugins(out, m, matches[0]);
      } else if (!loading.has("fleet")) policyDraft = null;
      if (target && matches[0] &&
          (isHermesProfile(matches[0]) || ["home", "messaging"].includes(matches[0].kind))) {
        renderLaunchChoices(out, m, matches[0]);
      } else if (!loading.has("fleet")) launchView = null;
      if (target)
        out.append(btn("View all machine resources", () => {
          policyDraft = null;
          launchView = null;
          inspectedMachine.target = "";
          pageNumber = 1;
          saveRoute();
          render();
          focusContent("machine-detail-title");
        }));
    } else {
      out.append(box("warning", text("Inventory unavailable. Resource and service states unknown.")));
      if (m?.vault_ssh) out.append(box("card", text("This machine uses vault-backed SSH. Check the current unlock and binding."),
        btn("Open Vault", () => { navigate("Vault"); focusContent(); }, "inspect")));
      if (policyDraft)
        out.append(text("The registration draft is kept for this target. Refresh to check its current policy before continuing."));
    }
    const bindings = apps.filter((app) => app.node === id && (!target || app.resource === target)
      && !absentBindings.has(bindingKey(app)));
    if (!available.apps)
      out.append(text("Application bindings unavailable."));
    else if (bindings.length)
      out.append(el("h2", "Registered applications"), box("row", ...bindings.map(launch)));
  }
  function agentApps(id, rows) {
    if (!available.apps || loading.has("apps") || loading.has("fleet")) return [];
    const targets = new Map(rows.filter(({ m, r }) => m.online && agentIds(r).includes(id))
      .map(({ m, r }) => [m.id + "/" + r.id, r]));
    return apps.flatMap(app => {
      const key = bindingKey(app);
      const r = targets.get(key);
      if (!r || absentBindings.has(key)) return [];
      const chat = r.kind === "messaging" && r.agents.includes(id) && !app.vault_login &&
        !app.embed && new URL(app.url).pathname === "/";
      if (!chat && app.chat_agents && Object.keys(app.chat_agents).length) return [];
      return [{ app, r, chat }];
    });
  }
  function chatLink(id, app, distinguish) {
    const link = externalApplicationLink(app);
    // A fleet grouping alone does not identify a chat inside Workspace.
    const agent = app.chat_agents && Object.hasOwn(app.chat_agents, id) ? app.chat_agents[id] : null;
    if (agent) link.hash = "agent-" + agent;
    const action = agent ? "Open chat" : "Open Workspace";
    const target = `${app.name} · ${app.node} / ${app.resource}`;
    link.textContent = distinguish ? `${action} · ${target} ↗` : `${action} ↗`;
    link.title = agent ? `${target} · ${agent}` : `${target} · Choose an agent in Messaging`;
    link.setAttribute("aria-label", `${action} for ${id} · ${link.title}`);
    return link;
  }
  function agentWidgets(out, id, rows) {
    const bindings = agentApps(id, rows);
    if (!bindings.length) return;
    const section = el("section", null, "agent-apps");
    const heading = el("h2", "Linked applications");
    heading.id = "agent-apps-title";
    section.setAttribute("aria-labelledby", heading.id);
    const tiles = box("app-tiles");
    for (const { app, r, chat } of bindings) {
      const tile = el("article", null, "app-tile");
      const link = chat ? chatLink(id, app, false) : externalApplicationLink(app);
      const controls = box("row");
      if (app.embed) {
        const view = btn("View in Manager", () => openApp(app), "primary");
        view.setAttribute("aria-label", "View in Manager · " + app.name);
        controls.append(view);
        link.textContent = "New tab ↗";
        link.setAttribute("aria-label", "Open " + app.name + " in a new tab");
      }
      controls.append(link);
      tile.append(el("small", names[r.kind] + " · " + app.node + " / " + app.resource),
        el("h3", app.name), el("small", new URL(app.url).origin),
        box("row", ...observations(r)), controls);
      tiles.append(tile);
    }
    section.append(heading, text("These observations come from the machine. Each application manages its own sign-in."), tiles);
    out.append(section);
  }
  function renderAgent(out, grid, id) {
    const title = el("h2", `Agent: ${id}`);
    title.id = "agent-detail-title";
    title.tabIndex = -1;
    out.append(
      btn("Back to agents", backToAgents, "back-button"),
      title,
      text(
        "Exact logical ID across all machines. Home, Hermes, OpenClaw, Harness and other runtime profiles default to their resource ID. Grouping does not establish live routing or application health.",
      ),
    );
    if (!readAt) {
      out.append(text("No current observations."));
      return;
    }
    const offline = fleet.filter((m) => !m.online);
    if (offline.length)
      out.append(box("warning", el("strong", "Inventory unavailable"), text(
        `${offline.map(machineLabel).join(", ")}. Matching resources unknown.`,
      )));
    const rows = fleet.flatMap((m) => m.resources.filter((r) => agentIds(r).includes(id)).map((r) => ({ m, r, agentId: id })));
    agentWidgets(out, id, rows);
    paginate(rows, (page) => {
      const byMachine = new Map();
      for (const row of page) {
        const key = row.m.id;
        if (!byMachine.has(key)) byMachine.set(key, []);
        byMachine.get(key).push(row);
      }
      for (const [machine, matches] of byMachine) {
        out.append(el("h2", machine));
        grid(matches.map(resource));
      }
    }, "No matching resources reported for this ID.");
  }
  function activityRecovery(details, receipt) {
    if (receipt.action === "install_skillstore" || receipt.action === "skillstore_backup"
      || receipt.action.startsWith("container_")) return;
    const m = loading.has("fleet") ? null : fleet.find((m) => m.id === receipt.node);
    const r = m?.resources.find((r) => r.id === receipt.id);
    const next = loading.has("apps")
      ? box("native-links", text("Checking application bindings…"))
      : nativeLinks(receipt.node, receipt.id, r, "Current application bindings");
    const previous = details.querySelector(".native-links");
    if (previous?.isEqualNode(next)) return;
    const active = document.activeElement;
    if (previous) previous.replaceWith(next);
    else details.append(next);
    if (previous?.contains(active)) {
      const equivalent = [...next.querySelectorAll("a")].find(
        (link) => link.href === active.href && link.textContent === active.textContent,
      );
      (equivalent || details.querySelector("[data-inspect-target]")).focus({ preventScroll: true });
    }
  }
  function receiptCard(receipt) {
    const { action, node, id, outcome, revision, ticket, time } = receipt;
    const isInstall = action === "install_skillstore";
    const isBackup = action === "skillstore_backup";
    const isContainer = action.startsWith("container_");
    const inspect = btn(isInstall ? "Open Skillstore installation"
      : isBackup ? "Open Skillstore backup" : isContainer ? "Open exact container" : "Inspect current target", () => {
      if (isBackup) {
        const machine = fleet.find((m) => m.id === node);
        const transport = receipt.backup?.transport || machine?.transport;
        if (receipt.backup && transport) {
          openBackup({ node, ...receipt.backup, transport, ticket, vault: !!machine?.vault_ssh }, inspect);
        }
      } else if (isInstall) {
        navigate("Setup", () => { setupDefaults = { skillstore: { node, ticket } }; });
        focusContent();
      } else if (isContainer) {
        navigate("Containers", () => { requestedContainer = { node, id, ticket }; });
        focusContent("containers");
      } else inspectMachine(node, id);
    }, "inspect");
    inspect.dataset.inspectTarget = "";
    const details = el("details");
    details.dataset.ticket = ticket;
    const metadata = el("dl", null, "receipt-facts");
    if (isBackup) inspect.disabled = !backup || !receipt.backup?.transport;
    for (const [label, value] of isBackup ? [["Ticket", ticket]] : [["Ticket", ticket], ["Observed revision", revision]]) {
      const description = el("dd");
      description.append(el("code", value));
      metadata.append(el("dt", label), description);
    }
    if (isContainer) {
      const description = el("dd");
      description.append(el("code", id));
      metadata.append(el("dt", "Full container ID"), description);
    }
    details.append(
      el("summary", "Receipt"),
      metadata,
      isBackup ? text("Open this ticket to review each skill and check any unconfirmed result.")
        : isContainer ? text("The receipt is bound to this exact container ID and owning machine.")
          : text("Recovery links use current registrations."),
      inspect,
    );
    details.addEventListener("toggle", () => {
      if (details.open) activityRecovery(details, receipt);
    });
    return box("card event",
      box("row",
        el("strong", isInstall ? `Install Skillstore · ${node}`
          : isBackup ? `Skillstore backup · ${node} / ${receipt.backup?.root} / ${receipt.backup?.profile}`
          : isContainer ? `${cap(action.replace("container_", ""))} container · ${node} / ${id.slice(0, 12)}`
          : `${cap(action)} · ${node} / ${id}`),
        badge(cap(outcome), ["verified", "passed"].includes(outcome) ? "good"
          : ["failed", "refused"].includes(outcome) ? "bad" : "warn"),
      ),
      el("small", new Date(time * 1000).toLocaleString()),
      isInstall ? text("Use the owner-machine receipt to verify installation. Service readiness is separate.")
      : isBackup ? "" : isContainer
        ? (outcome === "unknown" ? text("Check the owning Docker engine before initiating another action.")
          : outcome === "verified" ? text("Docker lifecycle verified.") : "")
        : outcome === "unknown"
        ? text("Inspect the current target and owning application before retrying.")
        : outcome === "verified" ? text("Unit state verified. Check the owning application for readiness.") : "",
      details,
    );
  }
  let activityRows = "";
  function renderActivity(matching, preserveReading) {
    const out = $("content");
    const signature = JSON.stringify(matching);
    const opened = new Map();
    if (preserveReading) {
      for (const details of out.querySelectorAll("details[data-ticket][open]"))
        opened.set(details.dataset.ticket, details);
      if (out.dataset.view === "activity" && activityRows === signature) {
        for (const receipt of matching) {
          const details = opened.get(receipt.ticket);
          if (details) activityRecovery(details, receipt);
        }
        return;
      }
    }
    const active = document.activeElement;
    const focused = active?.closest("details[data-ticket]");
    const activeLink = focused && active.matches("a") ? active : null;
    let restoreFocus;
    out.replaceChildren(text("Filters apply to the latest 200 receipts. Times use your local zone."));
    out.dataset.view = "activity";
    activityRows = signature;
    paginate(matching, (page) => {
      for (const receipt of page) {
        const card = receiptCard(receipt);
        const details = card.querySelector("details");
        if (opened.has(receipt.ticket)) {
          details.open = true;
          activityRecovery(details, receipt);
        }
        if (preserveReading && focused?.dataset.ticket === receipt.ticket) {
          restoreFocus = active.matches("summary")
            ? details.querySelector("summary")
            : [...details.querySelectorAll("a")].find(
              (link) => link.href === activeLink?.href && link.textContent === activeLink.textContent,
            ) || details.querySelector("[data-inspect-target]");
        }
        out.append(card);
      }
    }, "No matching operations.");
    if (restoreFocus) restoreFocus.focus({ preventScroll: true });
    else if (preserveReading && focused) out.focus({ preventScroll: true });
  }
  function softwareExternal(label, url) {
    const link = el("a", label);
    link.href = url;
    link.target = "_blank";
    link.rel = "noopener noreferrer";
    return link;
  }
  function softwareVaultStatus(machine) {
    if (machine.online) return "Connected";
    switch (machine.vault_ssh_status) {
      case "locked": return "Unlock Vault";
      case "unapproved": return "Approve this machine’s key binding in Vault";
      case "disabled": return "Vault support is disabled in this build";
      default: return "Unavailable · Check the SSH target and node helper";
    }
  }
  async function recheckRemoteAttempt(node, kind, ticket) {
    const base = kind === "messaging" ? `messaging-install/${encodeURIComponent(node)}` : `native-install/${encodeURIComponent(node)}/${encodeURIComponent(kind)}`;
    try { return await api(base + "/reconcile", { ticket }); }
    catch (error) {
      if (error.message === "401") logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      throw error;
    }
  }
  function refreshRemoteInstallPanel() {
    const panel = $("workboard-ssh-installs");
    if (panel) { panel.replaceChildren(); renderRemoteSshInstalls(panel); }
  }
  function renderRemoteSshInstalls(panel) {
    for (const install of remoteSshInstalls.values()) {
      const { host, directory, outcome, label, kind, node, ticket } = install;
      const status = text("");
      if (outcome === "pending") {
        status.textContent = `Installing the reviewed ${label} binary…`;
      } else if (outcome === "installed") {
        status.textContent = `${label} binary and receipt verified. No user service was started. Check the installation receipt before continuing setup.`;
      } else if (outcome === "receipt_matches") {
        status.textContent = "The confirmation reply was not verified, but the reviewed destination contains a matching binary and receipt. Runtime and service health remain unverified.";
      } else {
        status.textContent = install.recheckFailed
          ? "Receipt not verified. Check the pinned SSH connection and Vault approval, then inspect the reviewed destination before another install: "
          : "Installation outcome unknown. Before retrying, verify the receipt on the SSH host in ";
        status.append(el("code", directory), ". Current install status may describe a different directory.");
      }
      const card = box("card", el("h2", `${label} install · ${host}`), status);
      if (outcome === "unconfirmed") {
        const check = btn("Check reviewed receipt", async () => {
          if (install.rechecking) return;
          install.rechecking = true; refreshRemoteInstallPanel();
          try {
            const result = await recheckRemoteAttempt(node, kind, ticket);
            if (result.outcome === "receipt_matches") install.outcome = "receipt_matches";
            else install.recheckFailed = true;
          } catch { install.recheckFailed = true; }
          finally { install.rechecking = false; refreshRemoteInstallPanel(); }
        }, "inspect");
        check.disabled = Boolean(install.rechecking);
        card.append(check);
      }
      if (outcome === "installed" || outcome === "receipt_matches") {
        const entry = softwareCatalog.find(item => item.kind === kind);
        card.append(text("On the owning host, use the receipt's binary and complete that product's setup before checking its service or application."));
        if (entry) card.append(softwareExternal(`Open ${label} setup guide`, kind === "messaging"
          ? "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#use-the-installed-messaging-v070"
          : `https://github.com/soulsteads/${entry.repo}/tree/${entry.tag}`));
      }
      panel.append(card);
    }
  }
  async function confirmRemoteSsh(target, base, review, ownerSession, failed, label, kind) {
    const node = target.id;
    const key = `${node}/${kind}`;
    if (remoteSshInstalls.get(key)?.outcome === "pending") return;
    const install = { host: machineLabel(target), node, ticket: review.ticket, directory: review.install_directory, outcome: "pending", label, kind };
    const update = () => {
      refreshRemoteInstallPanel();
      const inspect = document.querySelector(`[data-remote-install="${kind}"]`);
      if (inspect?.dataset.node === node) inspect.disabled = install.outcome === "pending";
    };
    remoteSshInstalls.set(key, install);
    update();
    try {
      const response = await api(base + "/confirm", { ticket: review.ticket, release: review.release });
      install.outcome = response.outcome === "installed" || response.outcome === "receipt_matches"
        ? response.outcome : "unconfirmed";
    } catch (error) {
      if (session === ownerSession && failed(error)) return;
      install.outcome = "unconfirmed";
    }
    if (session === ownerSession) update();
  }
  function messagingActivationPanel(target) {
    const details = el("details", null, "card");
    const status = text("The host owner must separately grant activation for a direct Messaging user service. Supported releases: v0.6.0 and v0.7.0 on Linux x86-64.");
    status.setAttribute("aria-live", "polite");
    const controls = box("row"), base = `messaging-activation/${encodeURIComponent(target.id)}`;
    const sessionEnded = error => {
      if (error.message !== "401") return false;
      logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
      return true;
    };
    details.append(el("summary", "Activate or return to a Messaging version"), status, controls,
      softwareExternal("Prepare the host activation grant", "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#activate-a-staged-messaging-version-over-ssh"));
    const inspect = btn("Check Messaging activation", async () => {
      const ownerSession = session;
      inspect.disabled = true;
      controls.replaceChildren();
      status.textContent = "Checking the selected binding and service…";
      try {
        const state = await api(base);
        if (session !== ownerSession || !details.isConnected) return;
        if (state.type !== "status" || !["v0.6.0", "v0.7.0"].includes(state.current)) throw Error("invalid status");
        status.textContent = `${machineLabel(target)} · selected Messaging ${state.current} · service ${state.unit}: ${state.service_state}. The selected version describes the executable binding, not application health.`;
        if (state.service_state !== "inactive") {
          status.append(" Stop the enrolled service before reviewing a switch.");
          return;
        }
        const next = state.current === "v0.6.0" ? "v0.7.0" : "v0.6.0";
        controls.append(btn(`Review switch to ${next}`, async () => {
          controls.replaceChildren();
          inspect.disabled = true;
          status.textContent = "Verifying both pinned versions and the stopped service…";
          try {
            const review = await api(base + "/preview", {target: next});
            if (session !== ownerSession || !details.isConnected) return;
            if (review.current !== state.current || review.target !== next || review.unit !== state.unit || review.service_state !== "inactive" || !/^[0-9a-f-]{36}$/.test(review.ticket || "")) throw Error("invalid review");
            status.textContent = `Review ${machineLabel(target)}: change Messaging from ${review.current} to ${review.target}, then start ${review.unit}. The service is stopped. Both executable versions remain on the host. Application data is not restored, and application readiness will not be checked. This review expires in five minutes.`;
            controls.append(btn(`Confirm ${review.target} on ${machineLabel(target)}`, async () => {
              controls.replaceChildren();
              inspect.disabled = true;
              status.textContent = "Switching the reviewed binding and starting the service…";
              try {
                const result = await api(base + "/confirm", {ticket:review.ticket, target:review.target});
                if (session !== ownerSession || !details.isConnected) return;
                status.textContent = result.outcome === "activated"
                  ? `Messaging ${review.target} is selected and ${review.unit} started with the reviewed executable. Check application readiness separately; product data was not restored.`
                  : "Activation is unconfirmed. Do not repeat it automatically. Inspect the selected host's binding and service, then make a new review only after resolving the result.";
              } catch (error) {
                if (sessionEnded(error)) return;
                if (session === ownerSession && details.isConnected) status.textContent = "Activation is unconfirmed. Do not repeat it automatically. Inspect the selected host's binding and service, then make a new review only after resolving the result.";
              } finally { if (session === ownerSession && details.isConnected) inspect.disabled = false; }
            }, "primary"));
          } catch (error) {
            if (sessionEnded(error)) return;
            if (session === ownerSession && details.isConnected) status.textContent = "Review unavailable. Check the host grant, both verified binaries, the direct service binding and its stopped state.";
          } finally { if (session === ownerSession && details.isConnected) inspect.disabled = false; }
        }, "inspect"));
      } catch (error) {
        if (sessionEnded(error)) return;
        if (session === ownerSession && details.isConnected) status.textContent = "Activation status unavailable. Check the pinned SSH connection, Vault approval, host grant and service binding.";
      } finally { if (session === ownerSession && details.isConnected) inspect.disabled = false; }
    }, "inspect");
    details.append(inspect);
    return details;
  }
  function renderSoftware(out, {group, host, kind, q}) {
    const machines = fleet.filter((m) => (!group || m.group === group) && (!host || m.id === host));
    const unknown = machines.filter((m) => !m.online);
    out.append(text("Find official installs and upgrades, and manage services already registered on your machines. Each product installs and runs independently."));
    out.append(text("Release versions below are a catalog snapshot, not installed versions. Use Latest release to check for newer packages."));
    // A destination belongs to the submitted review, not the latest fleet row.
    const installs = el("div");
    installs.id = "workboard-ssh-installs";
    installs.setAttribute("aria-live", "polite");
    renderRemoteSshInstalls(installs);
    out.append(installs);
    if (!softwareAuditPanel) {
      const audit = el("details", null, "card");
      const auditResults = el("div");
      auditResults.setAttribute("aria-live", "polite");
      audit.append(el("summary", "Remote installation audit"), text("Confirmation attempts are recorded locally. The host receipt identifies the verified package and destination."));
      let auditVersion = 0;
      async function loadAudit() {
        const current = ++auditVersion;
        auditResults.replaceChildren(text("Loading audit…"));
        try {
          const entries = await api("remote-install-audit");
          if (!audit.open || current !== auditVersion) return;
          const list = el("ul"), latest = new Map(entries.map(entry => [entry.attempt, entry]));
          for (const entry of entries.slice().reverse()) {
            const row = el("li", `${new Date(entry.time_unix * 1000).toLocaleString()} · ${entry.node} · ${names[entry.product] || entry.product} · ${entry.outcome} · ${entry.source} · ${entry.revision.slice(0, 12)}`);
            if (latest.get(entry.attempt) === entry && ["requested", "unconfirmed"].includes(entry.outcome)) {
              const message = el("span"); message.setAttribute("role", "status");
              const check = btn("Check reviewed receipt", async () => {
                check.disabled = true;
                try { const result = await recheckRemoteAttempt(entry.node, entry.product, entry.attempt); message.textContent = result.outcome === "receipt_matches" ? " Receipt matches the reviewed installation." : " Receipt not verified. Check the pinned SSH connection, Vault approval and reviewed destination before another install."; }
                catch { message.textContent = " Receipt not verified. Check the pinned SSH connection, Vault approval and reviewed destination before another install."; }
                finally { check.disabled = false; }
              }, "inspect");
              row.append(" ", check, message);
            }
            list.append(row);
          }
          auditResults.replaceChildren(entries.length ? list : text("No remote installation confirmations recorded."));
        } catch { if (audit.open && current === auditVersion) auditResults.replaceChildren(text("Could not load the private audit. Check Manager's state directory.")); }
      }
      audit.append(btn("Refresh audit", loadAudit, "inspect"), auditResults);
      audit.ontoggle = () => { if (audit.open) void loadAudit(); else auditVersion++; };
      softwareAuditPanel = audit;
    }
    out.append(softwareAuditPanel);
    const activationAudit = el("details", null, "card"), activationResults = el("div");
    activationResults.setAttribute("aria-live", "polite");
    activationAudit.append(el("summary", "Messaging activation audit"), text("Confirmation attempts are recorded before dispatch. An unconfirmed result requires inspection of the host binding and service."), activationResults);
    activationAudit.ontoggle = async () => {
      if (!activationAudit.open) return;
      activationResults.replaceChildren(text("Loading audit…"));
      try {
        const entries = await api("messaging-activation-audit");
        if (!activationAudit.open) return;
        const list = el("ul");
        for (const entry of entries.slice().reverse()) list.append(el("li", `${new Date(entry.time_unix * 1000).toLocaleString()} · ${entry.node} · ${entry.previous} → ${entry.target} · ${entry.unit} · ${entry.outcome} · ${entry.source}`));
        activationResults.replaceChildren(entries.length ? list : text("No Messaging activation confirmations recorded."));
      } catch { if (activationAudit.open) activationResults.replaceChildren(text("Could not load the private activation audit.")); }
    };
    out.append(activationAudit);
    if (!available.fleet)
      out.append(box("warning", text("Host inventory unavailable. Software links are still available.")));
    else if (unknown.length)
      out.append(box("warning", text(`Inventory unavailable on ${unknown.length} selected ${unknown.length === 1 ? "machine" : "machines"}. Their software status is unknown.`)));
    const vaultHosts = machines.filter((m) => m.vault_ssh);
    if (vaultHosts.length) {
      const details = el("details", null, "card software-connections");
      details.append(el("summary", "Vault-backed SSH hosts"));
      const connections = el("ul");
      for (const m of vaultHosts) connections.append(el("li", `${machineLabel(m)} · ${softwareVaultStatus(m)}`));
      details.append(connections, btn("Open Vault", () => {
        navigate("Vault"); focusContent();
      }, "inspect"));
      details.open = vaultHosts.some((m) => !m.online);
      out.append(details);
    }
    const cards = softwareCatalog.filter((entry) => (!kind || entry.kind === kind) &&
      [names[entry.kind], entry.repo, entry.summary].join(" ").toLowerCase().includes(q));
    const list = box("grid software-catalog");
    for (const entry of cards) {
      const url = "https://github.com/" + (entry.upstream ? entry.repo : "soulsteads/" + entry.repo);
      const title = names[entry.kind];
      const card = box("card software-card", el("h2", title), text(entry.summary),
        box("row", badge("Catalog " + entry.tag),
          entry.prerelease
            ? softwareExternal("Preview release", url + "/releases/tag/" + entry.tag)
            : softwareExternal("Latest release", url + "/releases/latest"),
          softwareExternal("Official install guide", url + "#readme")));
      const records = machines.filter((m) => m.online).flatMap((m) =>
        m.resources.filter((r) => r.kind === entry.kind).map((r) => ({m, r})));
      if (entry.kind === "chat-connector" || entry.prerelease) {
        card.append(text("Release reference only. Follow the product guide to install or manage it."));
        list.append(card);
        continue;
      }
      if (entry.kind === "computer") {
        card.append(text("Native binary installation only. Follow the product guide to configure its private runtime."));
      } else if (entry.kind === "acp") {
        card.append(text("Native CLI installation only. No listener, agent process or network configuration is started."));
      } else {
      card.append(el("h3", "Registered on selected machines"));
      if (!available.fleet || !machines.some((m) => m.online))
        card.append(text("No current host observations."));
      else if (!records.length)
        card.append(text("No registration reported. This does not mean the product is absent."));
      else {
        const rows = el("ul");
        for (const {m, r} of records.slice(0, 6)) {
          const facts = r.unit ? serviceState(r) : r.presence === "unconfigured" ? "Registered" : "Path " + r.presence;
          const button = inspectMachineButton(m.id, r.id);
          const item = el("li");
          item.append(box("row software-resource", el("span", `${machineLabel(m)} / ${r.id} · ${facts}${m.vault_ssh ? " · Vault SSH" : ""}`), button));
          rows.append(item);
        }
        card.append(rows);
        if (records.length > 6)
          card.append(btn("See all registrations", () => {
            navigate("Overview", () => { $("product").value = entry.kind; $("finding").value = ""; $("query").value = ""; });
            focusContent();
          }, "inspect"));
      }
      }
      if (["messaging", "workboard", "router", "harness", "gateway", "forge", "computer", "acp"].includes(entry.kind)) {
        const label = { messaging: "Messaging", workboard: "Workboard", router: "Model Router", harness: "Harness", gateway: "Gateway", forge: "Forge", computer: "Agent Computer", acp: "ACP" }[entry.kind];
        const target = host ? machines.find((m) => m.id === host) : null;
        const remote = target?.transport === "ssh" || Boolean(target?.vault_ssh);
        const supported = target?.online && (remote || target.transport === "local");
        const lane = remote ? "SSH" : "local";

        const status = text(supported
          ? `Inspect ${machineLabel(target)} for its owner's staged ${label} install.`
          : `Select an available local or SSH machine to inspect its owner's staged ${label} install.`);
        const disabledReason = !host ? "Select a machine first." : !target?.online
          ? remote ? "The selected machine is unavailable. Check its address, pinned SSH host key, restricted helper and Vault approval; reconnect and refresh before inspecting an install." : "The selected machine is unavailable. Check its local node policy and refresh before inspecting an install."
          : !supported ? "This native installation adapter is local only; use the official guide on the remote host." : "";
        if (disabledReason) status.textContent = disabledReason;
        status.setAttribute("aria-live", "polite");
        const controls = box("row");
        const guidance = box("row");
        const stageGuide = () => {
          guidance.replaceChildren(softwareExternal("Stage the exact catalog release", url + "/releases/tag/" + entry.tag),
            softwareExternal("How to enroll a staged archive", "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#" +
              (remote ? (entry.kind === "workboard" ? "workboard-package-install-over-enrolled-ssh" : "other-native-packages-over-enrolled-ssh") : entry.kind === "messaging" ? "observe-the-selected-local-install-in-manager" : "other-local-native-installs")));
        };
        const nextSetup = version => {
          // Choose only the fixed catalog tag, never a server-provided URL.
          if (version !== entry.tag) return;
          const runtime = records.filter(({m}) => m.id === target.id);
          const steps = el("ul");
          steps.append(el("li", `Package: ${label} ${version}, binary and receipt checked.`));
          steps.append(el("li", "Configuration: not checked. Complete the product-specific setup below."));
          if (["acp", "harness", "computer"].includes(entry.kind)) {
            steps.append(el("li", "Runtime: no process or service is started by this installation."));
          } else {
            steps.append(el("li", "Service and app readiness: not checked by the installer."));
            const units = runtime.filter(({r}) => r.unit);
            if (units.length) {
              for (const {r} of units) {
                const row = el("li", `Separate enrollment ${r.id}: ${serviceState(r)}. Not bound to this package receipt. `);
                row.append(inspectMachineButton(target.id, r.id));
                steps.append(row);
              }
            } else {
              steps.append(el("li", "No enrolled service reported on this machine. Register it after the product's own setup."));
            }
          }
          const setupGuide = {
            messaging: "docs/PRIVATE-WORKSPACE.md#quickstart-private-browser-no-chat-bot",
            workboard: "docs/operations.md#quickstart-options",
          }[entry.kind] || "README.md";
          guidance.replaceChildren(text(`Next: finish ${label} ${version} setup on the selected machine using the binary from the receipt. Verify the app independently before relying on it.`), steps);
          if (entry.kind === "messaging" && version === "v0.7.0") {
            const planSession = session;
            guidance.append(text("Use the installed binary from the local receipt, not the main installer or another binary on PATH. Prepare the Workspace on the owner host before choosing any service action."),
              softwareExternal("Set up the installed Messaging v0.7.0", "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#use-the-installed-messaging-v070"),
              softwareExternal("Configure the native Harness backend explicitly", url + "/blob/v0.7.0/docs/SETUP.md#soulsteads-native-harness-opt-in-acp"),
              btn("Plan Workspace registration", () => {
                if (!current(planSession) || target.transport !== "local") return;
                navigate("Setup", () => { setupDefaults = { task: "register", scope: "existing", node: target.id,
                  kind: "messaging", access: "local", policy: "", id: "", workspaceOnly: true }; });
                focusContent();
              }, "inspect"));
          } else if (entry.kind === "harness" && version === "v0.2.0") {
            guidance.append(text("Use the installed Harness binary from its local receipt. Review its model, workspace and tool grants locally; neither this install nor the Messaging v0.7.0 guided setup configures the native Harness."),
              softwareExternal("Set up the installed Harness v0.2.0", "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#use-the-installed-harness-v020"),
              softwareExternal("Review the tagged Harness setup guide", url + "/blob/v0.2.0/docs/START-HERE.md#run-a-read-only-task"));
          } else if (entry.kind === "router" && version === "v0.4.0") {
            guidance.append(text("This released Router requires an already running same-host OpenAI-compatible model server. It cannot initialize an empty model catalog."),
              text("On the selected host, use install-receipt.json in the enrolled versioned directory. Append /soulsteads-router to its install_directory and pass that absolute path with --binary. Do not rely on PATH or use --download."),
              softwareExternal("Set up the installed Model Router v0.4.0", "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/managed-software.md#use-the-installed-model-router-v040"),
              softwareExternal("Review the tagged Router setup script", url + "/blob/v0.4.0/install.sh"));
          } else {
            guidance.append(softwareExternal(`Setup and usage for ${version}`, url + "/blob/" + entry.tag + "/" + setupGuide));
          }
        };
        const base = !target ? "" : entry.kind === "messaging"
          ? `messaging-install/${encodeURIComponent(target.id)}`
          : `native-install/${encodeURIComponent(target.id)}/${entry.kind}`;
        const current = ownerSession => status.isConnected && session === ownerSession &&
          $("machine").value === target?.id;
        const failed = error => {
          if (error.message === "401") {
            logout(authMode === "account" ? "Your session ended. Sign in again." : "Access key not accepted.");
            return true;
          }
          return false;
        };
        async function preview(digest, version, ownerSession) {
          if (!current(ownerSession)) return;
          controls.replaceChildren();
          guidance.replaceChildren();
          inspect.disabled = true;
          status.textContent = "Preparing a one-use installation review…";
          try {
            const result = await api(base + "/preview", {});
            if (!current(ownerSession)) return;
            if (result.release !== version || result.archive_sha256 !== digest ||
                !/^[0-9a-f-]{36}$/.test(result.ticket || "")) throw Error("invalid review");
            const directory = result.install_directory;
            if (remote && (typeof directory !== "string" || !directory.startsWith("/"))) throw Error("missing SSH install destination");
            status.textContent = `Install only ${label} ${version} on ${machineLabel(target)}${remote ? " over enrolled SSH" : " into the owner's enrolled unused directory"}. Existing versions and state are not replaced; switching versions is a separate host-owner step. No service starts. Review expires in five minutes.`;
            if (remote) status.append(" Destination: ", el("code", directory));
            status.append(" SHA-256: ", el("code", digest));
            controls.append(btn(`Confirm ${label} installation`, async () => {
              if (!current(ownerSession)) return;
              controls.replaceChildren();
              if (remote) {
                status.textContent = `See the ${label} install result above.`;
                await confirmRemoteSsh(target, base, result, ownerSession, failed, label, entry.kind);
                return;
              }
              inspect.disabled = true;
              status.textContent = `Installing the reviewed ${label} binary…`;
              const unconfirmed = "Installation outcome unconfirmed. Check the local installation receipt before retrying.";
              try {
                const response = await api(base + "/confirm", { ticket: result.ticket, release: result.release });
                if (!current(ownerSession)) return;
                status.textContent = response.outcome === "installed"
                  ? `${label} binary and receipt verified. No user service was started. Check the installation receipt before continuing setup.`
                  : unconfirmed;
                if (response.outcome === "installed") nextSetup(version);
              } catch (error) {
                if (!current(ownerSession) || failed(error)) return;
                status.textContent = unconfirmed;
              } finally {
                if (current(ownerSession)) inspect.disabled = false;
              }
            }, "primary"));
            controls.append(btn("Cancel review", async () => {
              if (!current(ownerSession)) return;
              controls.replaceChildren();
              inspect.disabled = true;
              try {
                await api(base + "/cancel", { ticket: result.ticket });
                if (current(ownerSession)) status.textContent = "Review canceled. No install request was submitted.";
              } catch (error) {
                if (!current(ownerSession) || failed(error)) return;
                status.textContent = "Review cancellation unconfirmed. Check the selected host's installation status.";
              } finally {
                if (current(ownerSession)) inspect.disabled = false;
              }
            }));
          } catch (error) {
            if (!current(ownerSession) || failed(error)) return;
            status.textContent = "Review declined. Check the current host grant, archive, prerequisites and destination.";
          } finally {
            if (current(ownerSession)) inspect.disabled = false;
          }
        }
        const inspect = btn(`Check ${lane} ${label} install`, async () => {
          if (!supported) return;
          const ownerSession = session;
          controls.replaceChildren();
          guidance.replaceChildren();
          inspect.disabled = true;
          status.textContent = "Checking the selected machine…";
          try {
            const result = await api(base);
            if (!current(ownerSession)) return;
            const descriptions = {
              not_enrolled: "No host-owner install observation grant. Ask the selected host's owner to enroll a staged archive.",
              unavailable: `The selected host's ${label} installation status is unavailable.`,
              archive_rejected: "The staged archive is missing, unsupported, or differs from the reviewed release.",
              archive_verified: `Staged archive verified for ${result.release}. Installation still requires explicit owner confirmation.`,
              receipt_matches: "Installed binary matches its recorded receipt. Runtime and service health remain unverified.",
              existing_unverified: "A versioned destination exists but does not match a valid receipt. Review it on the selected host before any install.",
            };
            status.textContent = descriptions[result.outcome] || descriptions.unavailable;
            const details = {
              unsupported_host: " This native installer supports Linux x86-64 and ARM64 only.",
              unsupported_libc: " The required glibc version could not be verified on this machine.",
              root_unavailable: " The enrolled installation parent is unavailable or is not an existing canonical private directory.",
              archive_missing: " The enrolled archive path is missing. Ask the host owner to stage the matching package.",
              archive_invalid: " The enrolled archive could not be verified against its pinned name, length and checksum.",
              destination_unavailable: " The versioned destination could not be inspected. Review it locally before continuing.",
            };
            if (Object.hasOwn(details, result.detail)) status.append(details[result.detail]);
            if (result.detail === "unsupported_libc" && Number.isInteger(result.min_glibc_minor) &&
                result.min_glibc_minor >= 0 && result.min_glibc_minor < 1000)
              status.append(` Requires glibc 2.${result.min_glibc_minor} or newer.`);
            if ((result.outcome === "not_enrolled" || result.outcome === "archive_rejected") &&
                /^[A-Za-z0-9_.-]+\.tar\.gz$/.test(result.expected_asset || ""))
              status.append(" Expected archive: ", el("code", result.expected_asset));
            if (result.outcome === "not_enrolled" || result.outcome === "archive_rejected") stageGuide();
            if (result.outcome === "receipt_matches") nextSetup(result.release);
            if (result.outcome === "archive_verified" && /^[a-f0-9]{64}$/.test(result.archive_sha256 || "") && /^v[0-9]+\.[0-9]+\.[0-9]+$/.test(result.release || "")) {
              status.append(" SHA-256: ", el("code", result.archive_sha256));
              if (result.install_granted)
                controls.append(btn(`Review ${label} installation`, () => preview(result.archive_sha256, result.release, ownerSession), "inspect"));
              else {
                status.append(" This host permits observation only.");
                stageGuide();
              }
            }
          } catch (error) {
            if (!current(ownerSession) || failed(error)) return;
            status.textContent = "The selected machine did not return an install observation. Check the SSH connection and upgrade the restricted node helper before trying again.";
          } finally {
            if (current(ownerSession)) inspect.disabled = false;
          }
        }, "inspect");
        if (remote && supported) {
          if (entry.kind === "workboard") inspect.id = "workboard-ssh-inspect";
          inspect.dataset.node = target.id;
          inspect.dataset.remoteInstall = entry.kind;
        }
        inspect.disabled = !supported || (remote && remoteSshInstalls.get(`${target?.id}/${entry.kind}`)?.outcome === "pending");
        card.append(inspect, status, controls, guidance);
        if (entry.kind === "messaging" && remote && supported) card.append(messagingActivationPanel(target));
      }
      if (entry.kind === "hindsight") {
        card.append(text("Install on the owning Linux machine. For an existing installation, register it for observation without adopting it."));
        card.append(btn("Set up Hindsight", () => {
          navigate("Setup", () => { setupDefaults = { task: "hindsight", node: host || null }; });
          focusContent();
        }, "inspect"));
      }
      if (entry.kind === "skillstore") {
        const target = host ? machines.find((m) => m.id === host) : null;
        const openInstall = btn("Open managed Skillstore install", () => {
          navigate("Setup", () => { setupDefaults = { skillstore: { node: target?.id || "" } }; });
          focusContent();
        }, "inspect");
        openInstall.disabled = host ? !target?.online : !machines.some((m) => m.online);
        card.append(openInstall);
        if (openInstall.disabled)
          card.append(text(host ? "Reconnect the selected machine before reviewing an install." : "Connect a machine before reviewing an install."));
        card.append(text("Requires a host owner to approve a pinned native Linux artifact."));
      }
      list.append(card);
    }
    if (cards.length) out.append(list);
    else out.append(text("No matching Soulsteads products. Clear the search or product filter."));
  }
  const dashboard = window.ManagerDashboard({api: async (path, body) => {
    const current = session;
    try { return await api(path, body); }
    catch (error) {
      if (current === session && error.message === "401") logout("Your session ended. Sign in again.");
      throw error;
    }
  }, el, box, btn, badge, text, names, agentIds, observations,
    agentApps, chatLink, launch, bindingKey, inspectAgent, navigate, softwareCatalog});
  function render(preserveReading = false) {
    if ($("shell").hidden) return;
    for (const b of document.querySelectorAll("nav button"))
      b.setAttribute("aria-current", b.textContent === tab ? "page" : "false");
    if (!backupScope && requestedBackup) openBackup(requestedBackup, null, false);
    if (tab !== "Dashboard" || backupScope) dashboard.leave();
    if (backupScope) {
      showBackupShell();
      return;
    }
    refreshSetup = null;
    const agentInspection = tab === "Agents" && inspectedAgent,
      machineInspection = tab === "Machines" && inspectedMachine,
      group = $("group").value,
      host = $("machine").value,
      kind = $("product").value,
      q = $("query").value.toLowerCase().trim();
    const out = $("content");
    if (tab !== "Product settings" && productSettingsCleanup) { productSettingsCleanup(); productSettingsCleanup = null; }
    if (["Settings", "Team access", "Product settings"].includes(tab) && out.dataset.settingsActive === tab && out.firstChild) return;
    delete out.dataset.settingsActive;
    if (policyDraft?.target !== (machineInspection || null)) policyDraft = null;
    const active = document.activeElement;
    const focusedLaunch = active?.closest("details[data-launch-mode]");
    const launchLink = active?.dataset.launchLink;
    const oldLaunch = launchView;
    if (launchView?.target !== machineInspection) launchView = null;
    else if (launchView) {
      const details = [...out.querySelectorAll("details[data-launch-mode]")];
      if (details.length)
        launchView.open = new Set(details.filter((detail) => detail.open).map((detail) => detail.dataset.launchMode));
    }
    const focusedPolicyField = active?.dataset.policyField;
    const oldDraft = policyDraft;
    const selection = focusedPolicyField === "name" ?
      [active.selectionStart, active.selectionEnd, active.selectionDirection] : null;
    if (oldDraft) {
      const open = out.querySelector("details:has([data-policy-field])");
      if (open) oldDraft.open = open.open;
    }
    if (tab !== "Dashboard" && (tab !== "Activity" || !available.history)) {
      delete out.dataset.view;
      out.replaceChildren();
    }
    if ($("title").textContent !== tab) $("title").textContent = tab;
    $("filters").dataset.view = views[tabs.indexOf(tab)];
    const overview = $("overviewSummary");
    overview.hidden = tab !== "Overview" || !available.fleet;
    $("overviewMetrics").replaceChildren();
    $("scope").textContent = agentInspection ? "All machines"
      : machineInspection ? hostLabel(inspectedMachine.id)
        : [group, hostLabel(host)].filter(Boolean).join(" / ") || "All machines";
    $("product").hidden =
      !!runtimeViews[tab] || ["Machines", "Activity", "MCP Registry"].includes(tab);
    $("serviceState").hidden = tab !== "Services";
    $("finding").hidden = tab !== "Overview";
    $("outcome").hidden = tab !== "Activity";
    $("group").disabled = !available.fleet;
    $("filters").hidden = ["Dashboard", "Setup", "Vault", "Settings", "Team access", "Product settings"].includes(tab) || !!agentInspection || !!machineInspection;
    $("tools").hidden = ["Setup", "Storage", "Vault", "Settings", "Team access", "Product settings"].includes(tab);
    $("time").hidden = ["Vault", "Containers"].includes(tab);
    $("notice").hidden = ["Storage", "Vault", "Containers"].includes(tab);
    out.hidden = ["Storage", "Vault", "Containers"].includes(tab);
    updateFilters();
    syncDiscovery(host);
    if (tab !== "Containers") containers.hide();
    if (tab !== "Vault" && !$("view-vault").hidden) {
      vault?.leave();
      $("view-vault").hidden = true;
    }
    if (tab === "Storage") {
      $("filters").hidden = true;
      const selection = storageSelection;
      storageSelection = null;
      storage.show(selection);
      return;
    }
    storage.hide();
    if (tab === "Containers") {
      $("filters").hidden = true;
      containers.show(requestedContainer);
      return;
    }
    if (tab === "Vault") {
      $("scope").textContent = "Credentials";
      if ($("view-vault").hidden) {
        $("view-vault").hidden = false;
        vault?.show();
      }
      return;
    }
    if (tab === "Dashboard") {
      $("scope").textContent = "Widgets";
      dashboard.show(out, {fleet, apps, receipts, readAt, available, loading, vaultFleetPending});
      return;
    }
    if (tab === "Software") {
      renderSoftware(out, {group, host, kind, q});
      return;
    }
    if (tab === "Product settings") {
      $("scope").textContent = "Host-granted configuration";
      out.dataset.settingsActive = tab;
      productSettingsCleanup = window.ManagerProductSettings.render(out, { api, names, onApplied: loadPreferences });
      return;
    }
    if (tab === "Team access") {
      $("scope").textContent = "Identity and permissions";
      out.dataset.settingsActive = tab;
      if (teamAccess && !desktop) {
        window.ManagerSettings.access(out, { teamAccess, api, el, text, box, btn,
          accountChanged: message => logout(message || "Sign in again.") });
      } else {
        out.append(text("Open the owner web console with team access configured to manage permissions."));
      }
      return;
    }
    if (tab === "Settings") {
      $("scope").textContent = "Configuration";
      out.dataset.settingsActive = tab;
      settingsDirty = window.ManagerSettings.render(out, { teamAccess, api, el, text, box, btn, accountChanged: message => logout(message || "Owner account changed. Sign in again."), openProductSettings: () => { navigate("Product settings"); focusContent(); } });
      out.append(box("row", btn("Tailnet", openTailnet)));
      return;
    }
    if (tab === "Setup") {
      $("scope").textContent = "Operator guides";
      refreshSetup = setupGuide(out, names, setupDefaults, checkHermesHelper, viewMessagingServices, setupSkillstore, () => {
        navigate("Containers");
        focusContent();
      });
      out.append(box("row", btn("Open Settings", () => { navigate("Settings"); focusContent(); }, "inspect")));
      if (backup) out.append(box("row", btn("Back up skills to Skillstore", () => {
        navigate("Hermes");
        focusContent();
      })));
      setupDefaults = null;
      return;
    }
    const columns = {
      Overview: ["Resource or machine", "Product", "Observation", "Actions"],
      Agents: ["Agent", "Products", "Coverage", "Actions"],
      Machines: ["Machine", "State", "Inventory", "Actions"],
      Services: ["Service or resource", "Product", "Observation", "Actions"],
      "MCP Registry": ["Server and machine", "Transport", "Observation", "Actions"],
      Applications: ["Application", "Binding", "", "Actions"],
    };
    function grid(cards, empty) {
      out.append(cards.length ? directory(cards, agentInspection || machineInspection
        ? columns.Overview : columns[tab]) : el("p", empty, "empty-state"));
    }
    if (agentInspection) {
      renderAgent(out, grid, agentInspection);
      return;
    }
    if (machineInspection) {
      renderMachine(out, grid, machineInspection);
      if (focusedLaunch && oldLaunch?.target === machineInspection) {
        const detail = oldLaunch === launchView && [...out.querySelectorAll("details[data-launch-mode]")]
          .find((candidate) => candidate.dataset.launchMode === focusedLaunch.dataset.launchMode);
        const link = detail && launchLink && [...detail.querySelectorAll("[data-launch-link]")]
          .find((candidate) => candidate.dataset.launchLink === launchLink);
        (link || (detail && detail.querySelector("summary")) || $("machine-detail-title")).focus({ preventScroll: true });
      }
      if (oldDraft && oldDraft === policyDraft && focusedPolicyField) {
        const next = out.querySelector(`[data-policy-field="${focusedPolicyField}"]`);
        if (next) {
          next.focus({ preventScroll: true });
          if (selection) next.setSelectionRange(...selection);
        }
      }
      return;
    }
    if (tab === "Machines") out.append(box("row",
      btn("Add machine", () => openMachineEnrollment(), "primary"),
      btn("Tailnet", openTailnet)));
    const source = { Applications: "apps", Activity: "history" }[tab] || "fleet";
    if (!available[source]) {
      out.append(text(loading.has(source) ? `Checking ${sources[source]}…` : {
        apps: "Application bindings unavailable.",
        history: "Activity receipts unavailable.",
        fleet: "No current observations.",
      }[source]));
      return;
    }
    const match = (...x) => x.join(" ").toLowerCase().includes(q);
    const groupMachines = new Set(fleet.filter((m) => m.group === group).map((m) => m.id));
    const inScope = (id) => (!host || host === id) && (!group || groupMachines.has(id));
    const machines = fleet.filter((m) => inScope(m.id));
    const all = machines.flatMap((m) => m.resources.map((r) => ({ m, r })));
    const rows = all.filter(
      ({ m, r }) =>
        (!kind || kind === r.kind) &&
        match(machineLabel(m), m.id, m.group, r.id, hermesLabel(m, r), names[r.kind], r.kind, r.unit, ...r.agents),
    );
    if (tab === "MCP Registry") {
      out.append(text("Host-enrolled servers only. Service and port observations do not verify the MCP protocol."));
      const entries = machines.flatMap((m) => {
        if (!m.online) return match(machineLabel(m), m.id, m.group) ? [{ m }] : [];
        return m.resources.filter((r) => r.kind === "mcp"
          && match(machineLabel(m), m.id, m.group, r.id, r.unit, r.mcp_transport,
            mcpTransports[r.mcp_transport], ...r.agents)).map((r) => ({ m, r }));
      });
      paginate(entries, (page) => grid(page.map(({ m, r }) => {
        const chips = r ? observations(r) : [badge("Inventory unavailable", "warn")];
        if (r && !chips.length) chips.push(badge("Configured only"));
        return box("card inventory-row",
          box("item-identity", el("h3", r?.id || machineLabel(m)),
            el("small", r ? [machineLabel(m), m.group].filter(Boolean).join(" · ")
              : "MCP inventory unknown for this machine")),
          box("item-kind", badge(r ? mcpTransports[r.mcp_transport] || "Unknown transport" : "Machine")),
          box("item-observations", ...chips,
            ...(r?.agents.length ? [el("small", "Agents: " + r.agents.join(", "))] : [])),
          box("row controls", inspectMachineButton(m.id)),
        );
      })), q || group || host ? "No matching MCP servers reported." : "No MCP servers are enrolled.");
      return;
    }
    if (tab === "Overview") {
      const selectedFinding = $("finding").value;
      const offline = machines.filter((m) => !m.online);
      const matchingOffline = offline.filter((m) => match(machineLabel(m), m.id, m.group, m.transport));
      const inventory = rows.map((row) => ({ ...row, findings: resourceFindings(row.r) }));
      const issues = inventory.filter((row) => row.findings.length);
      const stats = box("stats");
      for (const [label, count, finding] of [
        ["Machines reporting", `${number.format(machines.length - offline.length)} / ${number.format(machines.length)}`],
        ["Unavailable machines", number.format(offline.length), "offline"],
        ["Observed resources", number.format(inventory.length)],
        ["Resources with findings", number.format(issues.length)],
      ]) {
        const reading = box("stat", el("small", label), el("strong", count));
        if (finding) {
          const action = btn(label, () => applyFinding(finding, true), "stat-action");
          action.setAttribute("aria-label", "View unavailable machines");
          action.setAttribute("aria-pressed", String(selectedFinding === finding));
          action.replaceChildren(...reading.childNodes);
          action.lastElementChild.id = "unavailable-count";
          action.setAttribute("aria-describedby", "unavailable-count");
          stats.append(action);
        } else stats.append(reading);
      }
      const findingCounts = [
        ["attention", "Need attention", issues.length + matchingOffline.length],
        ["unit", "Unit findings", inventory.filter((row) => row.findings.includes("unit")).length],
        ["path", "Path findings", inventory.filter((row) => row.findings.includes("path")).length],
        ["tcp", "TCP findings", inventory.filter((row) => row.findings.includes("tcp")).length],
      ];
      if (inventory.some(({ r }) => typeof r.messaging_web_responded === "boolean")) {
        findingCounts.push(["messagingWeb", "Messaging web findings",
          issues.filter((row) => row.findings.includes("messagingWeb")).length]);
      }
      if (inventory.some(({ r }) => typeof r.hindsight_ready === "boolean")) {
        findingCounts.push(["hindsightHealth", findings.hindsightHealth,
          issues.filter((row) => row.findings.includes("hindsightHealth")).length]);
      }
      $("overviewMetrics").append(
        stats,
        box(
          "row findings",
          ...findingCounts.map(([value, label, count]) => {
            const b = btn(`${label} · ${number.format(count)}`, () => applyFinding(value));
            b.setAttribute("aria-pressed", String(selectedFinding === value));
            b.dataset.finding = value;
            return b;
          }),
        ),
      );
      const visibleMachines = ["", "attention", "offline"].includes(selectedFinding)
        ? matchingOffline.map((m) => ({ m })) : [];
      let visibleRows = [];
      if (!selectedFinding)
        visibleRows = [...issues, ...inventory.filter((row) => !row.findings.length)];
      else if (selectedFinding === "attention")
        visibleRows = issues;
      else if (selectedFinding !== "offline")
        visibleRows = issues.filter((row) => row.findings.includes(selectedFinding));
      const firstRun = !selectedFinding && !q && !group && !host && !kind && machines.length && !offline.length &&
        all.every(({ r }) => r.kind === "manager");
      if (firstRun) {
        const local = machines.find((machine) => machine.transport === "local");
        const go = (view, defaults = null) => {
          navigate(view, () => { setupDefaults = defaults; });
          focusContent();
        };
        out.append(box("card",
          el("h2", "Manager is running. Add your first team tool."),
          text("No team components are registered yet. Connect Messaging for chat, register a Workboard for shared work, or browse optional tools. Each product can also run independently."),
          box("row controls",
            ...(local ? [
              btn("Connect Messaging", () => go("Settings"), "primary"),
              btn("Register Workboard", () => go("Setup", {
                task: "register", scope: "existing", node: local.id, kind: "workboard",
                id: "team-board", agent: "team", port: "7878", app: "http://127.0.0.1:7878/",
              }), "inspect"),
            ] : [btn("Review remote software", () => go("Software"), "primary")]),
            btn("Browse Software", () => go("Software"), "inspect"),
            btn("Add machine", () => go("Machines"), "inspect"),
          ),
        ));
      }
      out.append(el("h2", selectedFinding ? findings[selectedFinding] : "Inventory results"));
      paginate([...visibleMachines, ...visibleRows], (page) => grid(page.map((row) => {
        if (row.r) return resource(row);
        return box("card inventory-row offline-card",
          box("item-identity", el("h3", machineLabel(row.m)),
            el("small", [row.m.group, row.m.transport.toUpperCase()].filter(Boolean).join(" · "))),
          box("item-kind", badge("Machine")),
          box("item-observations", badge("Inventory unavailable", "warn")),
          box("row controls", inspectMachineButton(row.m.id)),
        );
      })), selectedFinding ? "No matching findings."
        : q || group || host || kind ? "No matching resources reported."
          : "No resources reported by the current machines.");
    } else if (runtimeViews[tab]) {
      const { kind: runtime, root, roots, setup, note, showEmptyMachines } =
        runtimeViews[tab];
      const product = names[runtime];
      out.append(
        el("h2", runtime === "hermes" ? "Registered profiles and services" : "Registered state roots and services"),
        text(`Inspect reported ${root}s and their linked ${product} services.`),
      );
      const linkage = el("details", null, "runtime-note");
      linkage.append(el("summary", "How Manager links services"), text(
        `Only ${product} services (kind="${runtime}") can link to ${root}s. A ${root}'s own unit is linked directly. A separate ${product} unit on the same machine must explicitly list a ${root} agent ID (the ${root}'s own ID if none are set). Generic Gateway services (kind="gateway") are listed separately in Services. A running ${product} gateway does not establish that an agent is responding.`,
      ));
      if (note) linkage.append(text(note));
      out.append(linkage);
      const entries = [];
      for (const m of machines) {
        if (!m.online) {
          if (match(machineLabel(m), m.id, m.group, m.transport))
            entries.push({ m, label: "offline" });
          continue;
        }
        const runtimeResources = m.resources.filter((r) => r.kind === runtime);
        const selected = runtimeResources.filter((r) =>
          match(machineLabel(m), m.id, m.group, r.id, hermesLabel(m, r), r.unit, ...r.agents),
        );
        if (!selected.length) {
          if ((showEmptyMachines || host === m.id) && !q) entries.push({ m, label: "empty" });
          continue;
        }
        const units = runtimeResources.filter((r) => r.unit);
        const stateRoots = selected.filter((r) => r.presence !== "unconfigured");
        const linked = new Set(selected.filter((r) => r.unit));
        for (const r of stateRoots) {
          const links = units.filter((u) => linkedUnit(r, u));
          for (const link of links) linked.add(link);
          entries.push({ m, r, links, label: roots });
        }
        for (const r of linked)
          if (!stateRoots.includes(r)) entries.push({ m, r, label: "User services" });
        for (const r of selected)
          if (!r.unit && r.presence === "unconfigured")
            entries.push({ m, r, label: "Connection probes" });
      }
      paginate(entries, (page) => {
        let currentMachine;
        let currentLabel;
        let section;
        for (const entry of page) {
          const { m, r, links, label } = entry;
          if (label === "offline") {
            out.append(box("warning", el("strong",
              `${machineLabel(m)} · Inventory unavailable. ${cap(root)} and service states unknown.`,
            )));
            continue;
          }
          if (m.id !== currentMachine) {
            currentMachine = m.id;
            currentLabel = null;
            out.append(el("h2", machineLabel(m)));
          }
          if (label === "empty") {
            out.append(text(`No ${product} entries reported on this machine.`));
            continue;
          }
          if (label !== currentLabel) {
            currentLabel = label;
            section = directory([], ["Resource", "Product", "Observation", "Actions"]);
            out.append(el("h3", label), section);
          }
          const card = resource(entry);
          if (links) {
            const observations = card.querySelector(".item-observations");
            if (!links.length) observations.append(badge(`No linked ${product} service`, "warn"));
            if (links.length > 1) observations.append(badge("Multiple service links · review ownership", "warn"));
            for (const u of links)
              if (u !== r) observations.append(text(`Linked ${product} service: ${u.id} · ${serviceState(u)}`));
          }
          section.append(card);
        }
      }, `No matching ${product} entries reported. ${setup}`);
    } else if (tab === "Machines") {
      const label = (m) => machineLabel(m);
      const matches = machines.filter((m) => match(label(m), m.id, m.group, m.transport));
      paginate(matches, (page) => grid(page.map((m) =>
        box("card inventory-row",
          box("item-identity", el("h3", label(m)), el("small", [m.group, m.vault_ssh ? "Vault-backed SSH" : m.transport.toUpperCase()].filter(Boolean).join(" · "))),
          box("item-kind", badge(m.online ? "Reporting" : "Unavailable", m.online ? "good" : "warn")),
          box("item-observations", el("small", m.online ? `${number.format(m.resources.length)} resources` : "No inventory")),
          box("row controls", inspectMachineButton(m.id)),
        ))), "No matching machines.");
    } else if (tab === "Agents") {
      const index = new Map();
      for (const row of rows) {
        for (const id of new Set(agentIds(row.r))) {
          if (!index.has(id)) index.set(id, []);
          index.get(id).push(row);
        }
      }
      const offline = machines.filter((m) => !m.online).length;
      if (!index.size && !q && !group && !host && !kind && machines.length && !offline) {
        const go = (view) => {
          navigate(view);
          focusContent();
        };
        out.append(box("card",
          el("h2", "No agents registered yet"),
          text("Manager shows agents that your machines are configured to report. It does not discover them automatically."),
          text("Start with an agent on this machine, or open Machines to add another host."),
          box("row controls",
            btn("Open setup guide", () => go("Setup"), "primary"),
            btn("Open Machines", () => go("Machines"), "inspect"),
          ),
        ));
        return;
      }
      if (offline) out.append(el("p",
        `${number.format(offline)} ${offline === 1 ? "machine in scope is" : "machines in scope are"} unavailable. Agent IDs on ${offline === 1 ? "that machine are" : "those machines are"} unknown.`,
        "warning"));
      paginate(sorted(index.keys()), (page) => grid(page.map((id) => {
        const items = index.get(id);
        const hostCount = new Set(items.map(({ m }) => m.id)).size;
        const bindings = agentApps(id, items);
        const chats = bindings.filter(item => item.chat);
        const others = bindings.filter(item => !item.chat);
        const shortcuts = chats.map(({ app }) => chatLink(id, app, chats.length > 1));
        if (others.length === 1) shortcuts.push(launch(others[0].app));
        else if (others.length) shortcuts.push(btn(`Apps (${others.length})`, () => inspectAgent(id)));
        const inspect = btn("Inspect agent", () => inspectAgent(id), "inspect");
        inspect.setAttribute("aria-label", `Inspect agent ${id}`);
        inspect.dataset.agentId = id;
        return box("card inventory-row",
          box("item-identity", el("h3", id)),
          box("row item-kind", ...sorted(new Set(items.map(({ r }) => names[r.kind]))).map((name) => badge(name))),
          box("item-observations", el("small", `${number.format(items.length)} matching ${items.length === 1 ? "resource" : "resources"} across ${number.format(hostCount)} reporting ${hostCount === 1 ? "machine" : "machines"}`)),
          box("row controls", ...shortcuts, inspect),
        );
      })), "No matching agents reported.");
    } else if (tab === "Services") {
      const services = rows.filter(
        ({ r }) => r.unit || r.listening != null || !isProfile(r),
      );
      const filter = $("serviceState").value;
      const counts = ["Running", "Stopped", "Failed", "Unavailable", "Other"].map(
        (label) =>
          box(
            "stat",
            el(
              "strong",
              number.format(services.filter(({ r }) => serviceState(r) === label).length),
            ),
            el("small", label),
          ),
      );
      out.append(
        box("stats", ...counts),
        text(
          "Last check · Counts reflect matching units before state filtering. Refresh for current uptime. Running does not confirm application health.",
        ),
        text("Use Restart on a running service to see which registered agents may be affected before confirming."),
      );
      const serviceHelp = el("a", "Set up service controls");
      serviceHelp.href = "https://github.com/soulsteads/soulsteads-agent-manager/blob/main/docs/operations.md#service-status-and-control";
      serviceHelp.target = "_blank";
      serviceHelp.rel = "noopener noreferrer";
      out.append(serviceHelp);
      for (const m of machines.filter((m) => !m.online))
        out.append(
          box(
            "warning",
            el(
              "strong",
              `${machineLabel(m)} · Inventory unavailable. Service states unknown and excluded from counts.`,
            ),
          ),
        );
      paginate(services.filter(({ r }) => !filter || serviceState(r) === filter),
        (page) => grid(page.map(resource)), "No matching services reported.");
    } else if (tab === "Applications") {
      out.append(
        text(
          "Native applications keep their own sign-in and sessions. Use a new tab if embedding is blocked.",
        ),
      );
      if (kind)
        out.append(text("Product filtering includes bindings whose resource was reported in inventory."));
      const matches = apps.filter((a) => inScope(a.node) &&
        (!kind || all.some(({ r, m }) => a.node === m.id && a.resource === r.id && kind === r.kind)) &&
        match(a.name, a.node, a.resource, a.url),
      );
      paginate(matches, (page) => grid(
        page.map((a) => {
            const state = bindingState(a);
            return box(
              "card inventory-row",
              box("item-identity", el("h3", a.name), el("small", a.node + " / " + a.resource)),
              box("item-kind", badge(state, state === "Resource reported" ? "good" : "warn")),
              box("item-observations", absentBindings.has(bindingKey(a))
                ? text("Check the binding against the current node policy.") : ""),
              box("row controls", absentBindings.has(bindingKey(a)) ? "" : launch(a)),
            );
          })),
        "No matching application bindings.");
    } else {
      const outcome = $("outcome").value;
      const matching = receipts.filter((i) =>
        inScope(i.node) && (!outcome || outcome === i.outcome) &&
        match(i.node, i.id, i.action, i.outcome, i.ticket),
      );
      renderActivity(matching, preserveReading);
    }
  }
  const navIcons = {
    Dashboard: "M3 3h11v8H3zM17 3h4v8h-4zM3 14h5v7H3zM11 14h10v7H11z",
    Overview: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
    Agents: "M16 21v-2a4 4 0 0 0-4-4H8a4 4 0 0 0-4 4v2M20 21v-2a4 4 0 0 0-2-3.5M14 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0zM17 4a3 3 0 0 1 0 6",
    Machines: "M3 4h18v7H3zM3 13h18v7H3zM6 7.5h1M6 16.5h1M11 7.5h6M11 16.5h6",
    Storage: "M3 6h18v12H3zM3 13h18M17 15.5h1M6 15.5h6",
    Containers: "M12 3l9 4.5v9L12 21l-9-4.5v-9zM3 7.5l9 4.5 9-4.5M12 12v9M7.5 5.25l9 4.5",
    Services: "M3 12h4l3-7 4 14 3-7h4",
    Applications: "M3 4h18v16H3zM3 8h18M6 6h1",
    "MCP Registry": "M8 3v5m8-5v5M5 8h14v3a7 7 0 0 1-7 7v3m-7-13h14",
    Software: "M3 4h18v5H3zM5 9v11h14V9M10 13h4",
    Hermes: "M3 5h7l3 4h8v10H3zM8 14h8",
    OpenClaw: "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5M12 12v10",
    Activity: "M7 3h13v18H7zM4 6v12M10 8h7M10 12h7M10 16h5",
    Vault: "M6 10h12a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-7a2 2 0 0 1 2-2zM8 10V7a4 4 0 1 1 8 0v3M12 14v3",
    Setup: "M9 4h6v3h4v13H5V7h4zM9 7h6M9 12h6M9 16h6",
    Settings: "M4 6h16M4 12h16M4 18h16M8 4v4M16 10v4M10 16v4",
    "Team access": "M12 2 4 5v6c0 5 4 9 8 11 4-2 8-6 8-11V5L12 2zM8 12l3 3 5-6",
    "Product settings": "M4 4h16v16H4zM8 8h8M8 12h8M8 16h5",
  };
  let teamNavigation;
  for (const [label, routes] of Object.entries(navSections)) {
    const group = box("nav-group", el("span", label, "nav-label"));
    for (const name of routes) {
      const button = menuButton(name, navIcons[name], () => {
        if (tab !== name || inspectedAgent || inspectedMachine || backupScope) navigate(name);
        expand("menu", false);
        window.scrollTo(0, 0);
        focusContent();
      });
      if (name === "Team access") {
        teamNavigation = button;
        button.hidden = true;
      }
      group.append(button);
    }
    $("navigation").querySelector("nav").append(group);
  }
  for (const id of ["menu", "filterToggle"]) {
    $(id).onclick = () => expand(id, $(id).getAttribute("aria-expanded") !== "true");
  }
  for (const [container, control] of [["navigation", "menu"], ["filters", "filterToggle"]]) {
    const collapse = (event) => {
      if (event.key !== "Escape" || $(control).getAttribute("aria-expanded") !== "true") return;
      event.preventDefault();
      expand(control, false);
      $(control).focus();
    };
    $(container).addEventListener("keydown", collapse);
    if (!$(container).contains($(control))) $(control).addEventListener("keydown", collapse);
  }
  select("finding", findings[""], Object.entries(findings).filter(([id]) => id));
  select("serviceState", "All service states", serviceStates.map((s) => [s, s]));
  select("outcome", "All outcomes", outcomes.map((s) => [s, cap(s)]));
  for (const id of filters) {
    $(id).oninput = () => {
      if (id === "group" && $("group").value && $("machine").value &&
          !fleet.some((m) => m.id === $("machine").value && m.group === $("group").value)) {
        $("machine").value = "";
      }
      if (id === "machine" && $("group").value && $("machine").value &&
          !fleet.some((m) => m.id === $("machine").value && m.group === $("group").value)) {
        $("group").value = "";
      }
      pageNumber = 1;
      updateRoute();
      render();
    };
  }
  $("resetFilters").onclick = () => {
    for (const id of filters) $(id).value = "";
    pageNumber = 1;
    updateRoute();
    render();
    $("query").focus();
  };
  $("skip").onclick = (event) => {
    event.preventDefault();
    focusContent(backupScope ? "view-skillstore-backup"
      : tab === "Storage" ? "storage" : tab === "Containers" ? "containers" : tab === "Vault" ? "view-vault" : "content");
  };
  $("manualHermes").onclick = () => manualHermes($("machine").value);
  window.addEventListener("popstate", (event) => {
    const destination = tabs[views.indexOf(new URLSearchParams(location.search).get("view"))] || "Overview";
    if (destination !== tab && unsavedSettings() && !window.confirm("Discard unsaved settings changes?")) {
      updateRoute(true);
      return;
    }
    if ($("confirm").open) cancelConfirmation();
    if ($("workspace").open) $("workspace").close();
    const formerAgent = inspectedAgent;
    closeBackup();
    restoreRoute(event.state);
    if ($("shell").hidden) return;
    render();
    if (tab === "Containers") {
      containers.show(requestedContainer, true);
      return;
    }
    if (formerAgent && !inspectedAgent && tab === "Agents") {
      const opener = [...$("content").querySelectorAll("[data-agent-id]")].find(
        (b) => b.dataset.agentId === formerAgent,
      );
      if (opener) {
        opener.focus();
        return;
      }
    }
    focusContent(inspectedAgent ? "agent-detail-title" : inspectedMachine ? "machine-detail-title" : "title");
  });
  restoreRoute(history.state);
  setInterval(() => {
    if ($("shell").hidden || busy) return;
    if (tab === "Containers") { containers.tick(autoRefreshSeconds); return; }
    if (autoRefreshSeconds && readAt && Date.now() - readAt >= autoRefreshSeconds * 1000 && !["Settings", "Team access", "Product settings", "Setup", "Vault"].includes(tab)) { void refresh(); return; }
    if (tab === "Storage") { storage.tick(); return; }
    const updated = formatReadTime();
    if ($("time").textContent !== updated) $("time").textContent = updated;
  }, 5000);
  $("refresh").onclick = () => tab === "Vault" ? vault?.refresh() : tab === "Containers" ? containers.refresh() : refresh();
  window.addEventListener("pagehide", () => {
    backup?.sessionChanged();
    vaultPage++;
    lockVaultSession(key, activeVaultSession());
    setVaultSession("");
    vault?.clear();
    $("view-vault").hidden = true;
  });
  window.addEventListener("pageshow", (event) => {
    if (event.persisted && !$("shell").hidden) {
      render();
      void refreshVaultInventory();
    }
  });
  $("logout").onclick = async () => {
    if (unsavedSettings() && !window.confirm("Discard unsaved settings changes?")) return;
    if (!desktop) return logout();
    // Wait for revocation before showing the sign-in form. An interrupted
    // request can otherwise leave a live cookie behind for the next launch.
    const current = session;
    const binding = key;
    const signoutStatus = $("signout-problem").querySelector('[role="alert"]');
    expand("menu", false);
    $("signout-problem").hidden = false;
    $("retry-signout").hidden = true;
    signoutStatus.textContent = "Signing out…";
    $("logout").disabled = true;
    $("logout").textContent = "Signing out…";
    try {
      await lockVaultSession(binding, activeVaultSession(), true);
      if (current !== session) return;
      setVaultSession("");
      await ownerRequest("logout", {}, binding);
    } catch (error) {
      if (error.message !== "401") {
        if (current === session) {
          expand("menu", false);
          $("signout-problem").hidden = false;
          signoutStatus.textContent = "Could not confirm sign-out. Check the Manager service and try again.";
          $("retry-signout").hidden = false;
          $("retry-signout").focus();
          if (tab === "Vault") vault?.refresh();
        }
        return;
      }
    } finally {
      $("logout").disabled = false;
      $("logout").textContent = "Sign out";
    }
    if (current === session) logout();
  };
  $("retry-signout").onclick = () => $("logout").click();
  $("key").oninput = () => {
    $("key").removeAttribute("aria-invalid");
    $("problem").classList.remove("error");
    $("problem").textContent = "";
  };
  let authMode = "loading";
  let teamAccess = false;
  let passkeysAvailable = false;
  const ownerRequest = async (path, body, bearer = "") => {
    const request = async signal => {
      const response = await fetch("/api/owner" + (path ? "/" + path : ""), {
      method: body ? "POST" : "GET", cache: "no-store", redirect: "error",
      credentials, keepalive: path === "logout",
      ...(signal ? { signal } : {}),
      headers: {
        ...(body ? { "Content-Type": "application/json" } : {}),
        ...authHeaders(bearer),
      },
      body: body ? JSON.stringify(body) : undefined,
      });
      if (!response.ok) throw new Error(String(response.status));
      return response.status === 204 ? null : response.json();
    };
    return desktop && ["", "logout", "login", "verify", "legacy-login"].includes(path)
      ? desktopDeadline(request) : request();
  };
  function showAuth(mode) {
    authMode = mode;
    const unavailable = mode === "unavailable";
    const setup = mode === "required" || mode === "enroll" || mode === "enrollment";
    const account = mode === "account";
    const withKey = setup || mode === "legacy";
    $("key-field").hidden = !withKey;
    $("key").required = withKey;
    $("key-label").textContent = mode === "enrollment" ? "One-time enrollment code" : setup ? "Private setup key" : "Access key";
    $("owner-heading").textContent = setup ? "Create the first owner account" : "Sign in";
    $("enrollment-help").hidden = mode !== "enrollment";
    $("enrollment-help").open = false;
    $("access-key-help").hidden = mode !== "legacy";
    $("access-key-help").open = false;
    $("username-field").hidden = !(setup || account);
    $("owner-username").required = setup || account;
    $("generate-field").hidden = !setup;
    $("owner-generate").checked = false;
    $("generated-field").hidden = true;
    $("generated-password").value = "";
    $("signin-intro").textContent = unavailable ? "Manager could not check your sign-in."
      : mode === "enrollment"
      ? "Enter the one-time enrollment code from the Manager host to create your username and password."
      : setup ? "Create the owner account. Enter the private setup key from this Manager's host."
      : desktop ? "This app keeps you signed in for up to 8 hours. Sign out before sharing this computer."
      : "Sign in to view your private Agent inventory.";
    $("signin-intro").hidden = false;
    $("signin-submit").textContent = setup ? "Create account" : "Sign in";
    $("signin-submit").hidden = unavailable;
    $("signin-retry").hidden = !unavailable;
    $("signin-submit").disabled = mode === "loading" || mode === "unavailable";
    $("owner-enroll").hidden = mode !== "legacy";
    $("passkey-login").hidden = !account || !passkeysAvailable || !window.ManagerFactors?.supported;
    toggleGenerated();
  }
  function toggleGenerated() {
    const setup = authMode === "required" || authMode === "enroll" || authMode === "enrollment";
    const needed = authMode === "account" || (setup && !$("owner-generate").checked);
    const password = $("owner-password");
    $("password-field").hidden = !needed;
    password.required = needed;
    password.autocomplete = setup ? "new-password" : "current-password";
    password.minLength = setup ? 15 : 0;
    if (!needed) password.value = "";
  }
  $("owner-generate").onchange = toggleGenerated;
  $("owner-enroll").onclick = () => {
    showAuth("enroll");
    $("key").focus();
  };
  $("generated-saved").onclick = () => {
    showAuth("account");
    $("owner-password").focus();
  };
  const sessionKey = "manager-session";
  const opaqueSession = value => desktop ? desktopBinding(value)
    : typeof value === "string" && /^owner\.[a-f0-9]{64}$/.test(value);
  function savedSession() {
    if (desktop) return "";
    try {
      const stored = sessionStorage.getItem(sessionKey);
      if (opaqueSession(stored)) return stored;
      if (stored !== null) sessionStorage.removeItem(sessionKey);
    } catch { /* Session storage can be unavailable. */ }
    return "";
  }
  function rememberSession(token) {
    if (desktop) return;
    try {
      if (opaqueSession(token)) sessionStorage.setItem(sessionKey, token);
      else sessionStorage.removeItem(sessionKey);
    } catch { /* In-memory access remains available. */ }
  }
  function beginSession(token, restoring = false) {
    if (!opaqueSession(token)) throw new Error("Invalid session");
    key = token;
    rememberSession(token);
    session++;
    restoreRoute(history.state);
    $("problem").classList.remove("error");
    $("problem").textContent = "Connecting…";
    void refresh("", restoring);
  }
  const restored = savedSession();
  async function checkSignIn() {
    $("signin-retry").hidden = true;
    $("signin-intro").hidden = true;
    $("problem").textContent = "Checking your sign-in…";
    try {
      const result = await ownerRequest("", null, restored);
      passkeysAvailable = result.webauthn === true;
      showAuth(result.mode);
      teamAccess = result.team_access === true;
      $("team-link").hidden = teamNavigation.hidden = !teamAccess || desktop;
      $("problem").textContent = "";
      $("local-setup-help").hidden = !(result.mode === "enrollment" && result.local_setup_available);
      if (desktop && desktopBinding(result.desktop_binding)) beginSession(result.desktop_binding, true);
      else if (restored && result.session_active === true) beginSession(restored, true);
      else if (restored) logout("Your session ended. Sign in again.");
      else ($("username-field").hidden ? $("key") : $("owner-username")).focus();
    } catch {
      showAuth("unavailable");
      $("problem").textContent = "Check the Manager service and try again.";
      $("signin-retry").focus();
    }
  }
  let authReady = checkSignIn();
  $("signin-retry").onclick = () => { authReady = checkSignIn(); };
  if (desktop) {
    // A window left in the background may have been signed out in a
    // different window. Check its own binding without adopting a newer one.
    let checking = false;
    const recheck = async () => {
      if (checking || document.hidden || !desktopBinding(key) || $("logout").disabled) return;
      const current = session;
      checking = true;
      try {
        const status = await ownerRequest("", null, key);
        if (session === current && status.session_active !== true) {
          showAuth(status.mode);
          logout("Your session ended. Sign in again.");
        }
      } catch { /* A temporary outage does not mean the session ended. */ }
      finally { checking = false; }
    };
    window.addEventListener("focus", recheck);
    document.addEventListener("visibilitychange", recheck);
  }
  $("passkey-login").onclick = async () => {
    if (busy || authMode !== "account") return;
    const username = $("owner-username").value.trim();
    if (!username) { $("owner-username").reportValidity(); return; }
    $("owner-password").value = "";
    lock(true);
    let token;
    try {
      const verify = body => ownerRequest("verify", body);
      const step = await verify({op:"passkey",username});
      const result = await window.ManagerFactors.complete(step,verify);
      if (!opaqueSession(result.session)) throw new Error();
      token = result.session;
    } catch {
      $("problem").textContent = "Passkey sign-in did not complete. Check your username and try again.";
    } finally { lock(false); }
    if (token) beginSession(token);
  };
  $("signin").onsubmit = async (e) => {
    e.preventDefault();
    if (busy) return;
    const typedKey = $("key").value.trim();
    await authReady;
    if (busy) return;
    const legacy = authMode === "legacy";
    const setup = authMode === "required" || authMode === "enroll" || authMode === "enrollment";
    if ((legacy || setup) && !typedKey) return;
    if (!legacy && !setup && authMode !== "account") return;
    const username = $("owner-username").value.trim();
    const password = $("owner-password").value;
    const generate = setup && $("owner-generate").checked;
    $("key").value = "";
    $("owner-password").value = "";
    lock(true);
    if (desktop && !setup) $("problem").textContent = "Signing in…";
    let token;
    try {
      let result = legacy
        ? await ownerRequest("legacy-login", {}, typedKey)
        : await ownerRequest(setup ? "setup" : "login",
          generate ? { username, generate } : { username, password }, setup ? typedKey : "");
      if (setup) {
        showAuth("account");
        if (result.generated_password) {
          $("password-field").hidden = true;
          $("owner-password").required = false;
          $("generated-field").hidden = false;
          $("generated-password").value = result.generated_password;
          $("signin-submit").hidden = true;
          $("generated-password").select();
        } else $("owner-password").focus();
        $("problem").textContent = "Account created. Sign in with your username and password.";
        return;
      }
      if (result.challenge) {
        result = await window.ManagerFactors.complete(result, body => ownerRequest("verify",body));
        if (result.changed) { $("problem").textContent = window.ManagerFactors.enrolled; return; }
      }
      if (!opaqueSession(result.session)) throw new Error("Invalid session");
      token = result.session;
    } catch (error) {
      if (error.message === "409") showAuth("account");
      if (legacy && error.message === "401") logout("Access key not accepted.");
      else $("problem").textContent = error.message === "429"
        ? "Please wait a moment and try again."
        : error.message === "409"
          ? "Sign in with your username and password."
          : desktop && !setup && error.message !== "401"
            ? "Could not confirm sign-in. Check the Manager service, then try again."
          : setup
            ? authMode === "enrollment"
              ? "Account setup did not complete. Check the one-time enrollment code or issue a new one on the host. Use a valid username and a password of at least 15 characters."
              : "Account setup did not complete. Check the setup key and use a valid username and a password of at least 15 characters."
            : legacy ? "Could not sign in. Try again." : "Sign-in failed. Check your credentials and verification method.";
      return;
    } finally {
      lock(false);
    }
    beginSession(token);
  };
})();
