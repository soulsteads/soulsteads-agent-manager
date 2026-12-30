"use strict";

function containerView(root, hooks) {
  const hostLabel = hooks.hostLabel || ((id) => id);
  const states = ["created", "running", "paused", "restarting", "removing", "exited", "dead", "other"];
  const labels = {
    not_enrolled: "Docker observation is off",
    unavailable: "Unable to reach Docker",
    permission_denied: "Docker socket access denied",
    incompatible_helper: "Upgrade the machine helper",
    unsupported_engine: "Docker Engine API 1.44 unavailable",
    malformed: "Invalid Docker response",
    policy_unavailable: "Node policy could not be validated",
    access_required: "SSH authorization required",
  };
  const effects = {
    start: "Docker will start this container.",
    stop: "Docker will stop this container using its configured stop settings.",
    restart: "Docker will stop and start this container using its configured stop settings.",
  };
  const receiptLabels = {
    pending: "Awaiting receipt",
    verified: "Verified by Docker",
    refused: "Refused by Manager or Docker",
    unknown: "Outcome unconfirmed",
    conflict: "Request not admitted",
  };
  const ageLimit = 90_000;
  const pageSize = 30;
  const receiptConcurrency = 4;
  const fmt = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });
  const time = (value) => {
    const date = new Date(value);
    return value && Number.isFinite(date.getTime()) ? fmt.format(date) : "—";
  };
  const cap = (value) => value[0].toUpperCase() + value.slice(1);
  const make = (tag, value, cls) => {
    const node = document.createElement(tag);
    if (value !== undefined) node.textContent = value;
    if (cls) node.className = cls;
    return node;
  };
  const box = (cls, ...children) => {
    const node = make("div", undefined, cls);
    node.append(...children);
    return node;
  };
  const button = (label, activate, cls) => {
    const node = make("button", label, cls);
    node.type = "button";
    node.onclick = activate;
    return node;
  };
  const chip = (label, tone = "") => make("span", label, `badge ${tone}`);
  const field = (name, control) => {
    const label = make("label", undefined, "container-filter");
    label.append(make("span", name), control);
    return label;
  };
  const select = (choices) => {
    const node = make("select");
    options(node, choices);
    return node;
  };
  function options(control, choices) {
    if (control.options.length === choices.length && choices.every(([value, label], i) =>
      control.options[i].value === value && control.options[i].text === label)) return;
    const selected = control.value;
    control.replaceChildren(...choices.map(([value, label]) => new Option(label, value)));
    if (choices.some(([value]) => value === selected)) control.value = selected;
  }

  const query = make("input");
  query.type = "search";
  query.placeholder = "Name, image or ID";
  const group = select([["", "All groups"]]);
  const machine = select([["", "All machines"]]);
  const state = select([["", "All states"], ...states.map((value) => [value, cap(value)])]);
  const access = select([["", "Any access"], ["control", "Actions available"], ["observe", "Observation only"]]);
  const filters = box("container-filters", field("Search containers", query), field("Group", group),
    field("Machine", machine), field("Lifecycle", state), field("Access", access));
  const clearFilters = button("Clear filters", () => {
    for (const control of [query, group, machine, state, access]) control.value = "";
    listLimit = pageSize;
    render();
    query.focus();
  }, "container-quiet");
  const setup = button("Docker setup", hooks.setup, "container-quiet");
  const status = make("p", undefined, "container-summary-text");
  status.setAttribute("role", "status");
  const summary = box("container-summary", status, box("container-tools", clearFilters, setup));
  const coverage = make("details", undefined, "container-coverage");
  const coverageTitle = make("summary");
  const coverageList = make("ul");
  coverage.append(coverageTitle, coverageList);
  const list = make("section", undefined, "container-list");
  list.setAttribute("aria-label", "Container inventory");
  list.tabIndex = -1;
  const detail = make("section", undefined, "container-detail");
  const back = button("Back to containers", () => hooks.select(null, true), "container-quiet");
  const detailHeader = make("div", undefined, "container-detail-heading");
  const detailData = make("div");
  const detailControls = make("div");
  const detailReceipt = make("div");
  detail.append(back, detailHeader, detailData, detailControls, detailReceipt);
  const modal = make("dialog", undefined, "container-modal");
  const modalTitle = make("h2");
  modalTitle.id = "container-confirm-title";
  const modalEffect = make("p");
  modalEffect.id = "container-confirm-effect";
  const modalFacts = make("dl", undefined, "container-facts");
  const cancel = button("Cancel", () => closeConfirmation());
  cancel.autofocus = true;
  const confirm = button("Confirm", dispatch, "primary");
  modal.setAttribute("aria-labelledby", modalTitle.id);
  modal.setAttribute("aria-describedby", modalEffect.id);
  modal.append(modalTitle, modalEffect, modalFacts, box("container-actions", cancel, confirm));
  root.append(filters, summary, coverage, list, detail, modal);

  let machines = [];
  const received = new Map();
  const readbacks = new Map();
  const pending = new Map();
  const fetchingTickets = new Map();
  let receiptRefresh = { queue: [], workers: 0 };
  let selection = null;
  let lastTarget = null;
  let confirmation = null;
  let modalOpener = null;
  let queuedMachine = "";
  let listLimit = pageSize;
  let open = false;
  let loaded = false;
  let loading = false;
  let error = false;
  let request = 0;
  let session = 0;
  let aging = "";
  let checkedAt = 0;
  let announcement = "";

  for (const control of [query, group, machine, state, access]) {
    control.addEventListener("input", () => {
      if (control === group && machine.value && !machines.some((entry) =>
        entry.node === machine.value && (!group.value || group.value === entry.group))) machine.value = "";
      listLimit = pageSize;
      render();
    });
  }

  modal.addEventListener("cancel", (event) => {
    event.preventDefault();
    closeConfirmation();
  });

  function closeConfirmation(restoreFocus = true) {
    const opener = modalOpener;
    confirmation = null;
    modalOpener = null;
    modal.close();
    if (restoreFocus && !root.hidden && selection) {
      if (opener?.isConnected) opener.focus();
      else focusDetail();
    }
  }

  function replace(node, ...children) {
    const next = node.cloneNode(false);
    next.append(...children);
    if (node.isEqualNode(next)) return;
    const active = document.activeElement;
    const focus = node.contains(active) && active.dataset.containerFocus;
    node.replaceChildren(...next.childNodes);
    if (focus) {
      const replacement = [...node.querySelectorAll("[data-container-focus]")]
        .find((entry) => entry.dataset.containerFocus === focus);
      (replacement || (selection ? detailHeader.firstElementChild : list))?.focus({ preventScroll: true });
    }
  }

  function announce(message) {
    if (message !== status.textContent) status.textContent = message;
  }

  function ready(entry) {
    const saved = received.get(entry.node);
    return !error && entry.report.status === "ready" && !!saved && performance.now() - saved.mark < ageLimit;
  }

  function byOwner(node) {
    return machines.find((entry) => entry.node === node);
  }

  function row(entry, id) {
    return received.get(entry?.node)?.rows.find((container) => container.id === id);
  }

  function label(entry) {
    return `${hostLabel(entry.node)} · ${entry.transport === "ssh" ? "SSH" : "Local"}`;
  }

  function displayName(container) {
    return container.name || container.id.slice(0, 12);
  }

  function titleFor(container) {
    return container.name || "Container";
  }

  function layoutChoices() {
    const groups = [...new Set(machines.map((entry) => entry.group).filter(Boolean))].sort();
    options(group, [["", "All groups"], ...groups.map((name) => [name, name])]);
    const peers = machines.filter((entry) => !group.value || group.value === entry.group);
    options(machine, [["", "All machines"], ...peers.map((entry) => [entry.node, hostLabel(entry.node)])]);
    if (queuedMachine && peers.some((entry) => entry.node === queuedMachine)) {
      machine.value = queuedMachine;
      queuedMachine = "";
    }
    return peers.filter((entry) => !machine.value || machine.value === entry.node);
  }

  function renderCoverage(peers) {
    coverage.hidden = !peers.length;
    const fresh = peers.filter(ready).length;
    const degraded = peers.filter((entry) => entry.report.status !== "not_enrolled" && (!ready(entry)
      || entry.report.truncated || entry.report.partial)).length;
    const attention = degraded ? ` · ${degraded} ${degraded === 1 ? "needs" : "need"} attention` : "";
    const text = `Machine coverage · ${fresh} of ${peers.length} reporting${attention}`;
    if (coverageTitle.textContent !== text) coverageTitle.textContent = text;
    replace(coverageList, ...peers.map((entry) => {
      const saved = received.get(entry.node);
      const isReady = ready(entry);
      const reason = entry.report.status !== "ready" ? labels[entry.report.status]
        : error ? "Refresh failed"
          : !isReady ? "Reading is stale"
            : entry.report.truncated ? "Latest 200 containers shown"
              : entry.report.partial ? "Some containers changed during this read"
                : saved?.rows.length ? `${saved.rows.length} reported` : "No containers";
      const item = make("li");
      item.append(make("strong", label(entry)), make("span", reason || "Unavailable"));
      if (saved) item.append(make("small", `${isReady ? "Checked" : "Last known"} ${time(saved.at)}`));
      return item;
    }));
  }

  function matches(entry, container, search) {
    if (state.value && state.value !== container.state) return false;
    const canAct = ready(entry) && container.actions.length > 0;
    if (access.value && (access.value === "control") !== canAct) return false;
    return [container.name, container.id, container.image, container.image_id, entry.node, entry.group]
      .filter(Boolean).some((value) => value.toLowerCase().includes(search));
  }

  function lifecycle(container, isReady) {
    const health = container.health ? chip(cap(container.health), container.health === "unhealthy" ? "bad" : "") : "";
    return box("container-chips", chip(cap(container.state), isReady && container.state === "running" ? "good"
      : container.state === "dead" ? "bad" : container.state === "paused" ? "warn" : ""), health,
    isReady ? "" : chip("Last known", "warn"));
  }

  function listRow(entry, container) {
    const isReady = ready(entry);
    const inspect = button(displayName(container), () => hooks.select({ node: entry.node, id: container.id }, true), "container-link");
    inspect.setAttribute("aria-label", `Inspect ${titleFor(container)} ${container.id.slice(0, 12)} on ${hostLabel(entry.node)}`);
    inspect.dataset.containerFocus = `${entry.node}/${container.id}`;
    return box("container-list-row",
      box("container-identity", inspect, make("code", container.id.slice(0, 12))),
      box("container-owner", make("strong", entry.node), make("small", entry.transport === "ssh" ? "SSH" : "Local")),
      make("span", container.image || "Image reference unavailable", "container-image"),
      lifecycle(container, isReady),
      make("span", isReady && container.actions.length ? container.actions.map(cap).join(" · ") : "Read only", "container-access"));
  }

  function renderList(peers) {
    const search = query.value.toLowerCase().trim();
    const rows = peers.flatMap((entry) => (received.get(entry.node)?.rows || [])
      .filter((container) => matches(entry, container, search)).map((container) => [entry, container]));
    clearFilters.hidden = ![query, group, machine, state, access].some((control) => control.value);
    let message = `${rows.length} ${rows.length === 1 ? "container" : "containers"}`;
    if (loading) message = loaded ? "Refreshing Docker inventory…" : "Checking Docker on assigned machines…";
    else if (error) message = "Docker refresh failed. Last known readings are read only.";
    announce(announcement || message);
    if (!rows.length) {
      const anyFresh = peers.some(ready);
      const enrolled = peers.some((entry) => entry.report.status !== "not_enrolled");
      let heading = "No matching containers";
      let explanation = "Change the search or filters to see more results.";
      if (!loaded && loading) {
        heading = "Checking Docker engines";
        explanation = "Results appear when the enrolled machines respond.";
      } else if (error || (enrolled && !anyFresh)) {
        heading = "Docker inventory unavailable";
        explanation = "Check machine coverage for details, then refresh.";
      } else if (!anyFresh) {
        heading = "No Docker engines enrolled in this scope";
        explanation = "The owner of each machine can enable observation in its node policy.";
      } else if (!clearFilters.hidden && !peers.some((entry) => received.get(entry.node)?.rows.length)) {
        heading = "No containers reported";
        explanation = "The Docker engines that reported are empty or the selected scope is incomplete.";
      } else if (clearFilters.hidden) {
        heading = "No containers reported";
        explanation = "Create containers through your normal Docker workflow, then refresh.";
      }
      const empty = box("container-empty", make("h2", heading), make("p", explanation));
      replace(list, empty);
      return;
    }
    const header = box("container-list-head", ...["Container", "Machine", "Image", "Lifecycle", "Current actions"]
      .map((name) => make("span", name)));
    header.setAttribute("aria-hidden", "true");
    const children = [header, ...rows.slice(0, listLimit).map(([entry, container]) => listRow(entry, container))];
    if (rows.length > listLimit) {
      const more = button(`Show more · ${listLimit} of ${rows.length}`, () => {
        const [entry, container] = rows[listLimit];
        listLimit += pageSize;
        render();
        [...list.querySelectorAll("[data-container-focus]")].find((node) =>
          node.dataset.containerFocus === `${entry.node}/${container.id}`)?.focus();
      }, "container-more");
      more.dataset.containerFocus = "more";
      children.push(more);
    }
    replace(list, ...children);
  }

  function fact(label, value, code = false) {
    const description = make("dd");
    if (code) description.append(make("code", value));
    else description.textContent = value;
    return [make("dt", label), description];
  }

  function copyable(id) {
    const value = make("code", id);
    value.tabIndex = 0;
    value.dataset.containerFocus = "full-id";
    const copy = button("Copy ID", async () => {
      try {
        await navigator.clipboard.writeText(id);
        announce("Full container ID copied.");
      } catch (_) {
        value.focus();
        const range = document.createRange();
        range.selectNodeContents(value);
        const selected = window.getSelection();
        selected.removeAllRanges();
        selected.addRange(range);
        announce("Full container ID selected. Use your keyboard’s copy command.");
      }
    });
    copy.dataset.containerFocus = "copy";
    const control = box("container-id", value, copy);
    return control;
  }

  function unresolved(entry, container, action) {
    return [...readbacks.values()].some((receipt) => receipt.node === entry.node && receipt.id === container.id
      && receipt.revision === container.revision && receipt.action === `container_${action}`
      && receipt.outcome === "unknown");
  }

  function machinePending(node) {
    return pending.has(node) || [...readbacks.values()].some((receipt) =>
      receipt.node === node && receipt.outcome === "pending");
  }

  function canAct(entry, container, action) {
    return !!entry && !!container && ready(entry) && !loading && !machinePending(entry.node)
      && container.actions.includes(action) && !unresolved(entry, container, action);
  }

  function renderReceipt() {
    const ticket = selection?.ticket;
    const receipt = ticket && readbacks.get(ticket);
    if (!ticket || (receipt && (receipt.node !== selection.node || receipt.id !== selection.id))) {
      replace(detailReceipt);
      return;
    }
    const outcome = receipt?.outcome || "pending";
    const prose = {
      pending: "The exact ticket is pending or has not reached the console yet. You can check the receipt without repeating the action.",
      verified: "The owning engine reported the expected lifecycle change. Check the workload separately for readiness.",
      refused: "Review the owner policy and refresh the container before requesting another action.",
      unknown: "Refresh to see the current Docker state. Verify the effect on the owning engine before initiating another action.",
      conflict: "This machine has a pending operation, the ticket already exists, or this exact state and action are still unconfirmed. Check Activity before proceeding.",
    };
    const tone = outcome === "verified" ? "good" : outcome === "refused" ? "bad" : "warn";
    const checking = fetchingTickets.has(ticket);
    const update = button(checking ? "Checking receipt…" : "Check receipt", () => void readReceipt(selection), "container-quiet");
    update.setAttribute("aria-disabled", String(checking));
    update.dataset.containerFocus = "receipt";
    const activity = button("Activity", hooks.activity, "container-quiet");
    activity.dataset.containerFocus = "activity";
    const receiptPanel = box("container-receipt", box("container-chips",
      make("strong", receipt?.action ? `${cap(receipt.action.replace("container_", ""))} receipt` : "Container receipt"),
      chip(receiptLabels[outcome] || "Unconfirmed", tone)),
    make("p", prose[outcome] || prose.unknown), make("code", ticket), box("container-actions", update, activity));
    replace(detailReceipt, receiptPanel);
  }

  function renderDetail() {
    const { node, id } = selection;
    const entry = byOwner(node);
    const container = row(entry, id);
    const heading = make("h2", container ? displayName(container) : "Container details");
    heading.tabIndex = -1;
    heading.dataset.containerFocus = "heading";
    const isReady = !!entry && ready(entry);
    const subtitle = make("p", entry ? label(entry) : node);
    if (entry?.group) subtitle.append(` · ${entry.group}`);
    replace(detailHeader, heading, subtitle, ...(container ? [lifecycle(container, isReady)] : []));
    const facts = make("dl", undefined, "container-facts");
    facts.append(make("dt", "Full container ID"));
    const idField = make("dd");
    idField.append(copyable(id));
    facts.append(idField);
    if (container) {
      const saved = received.get(node);
      facts.append(...fact("Image", container.image || "Reference unavailable"), ...fact("Image ID", container.image_id, true),
        ...fact("Created", time(container.created_at)), ...fact("Last started", time(container.started_at)),
        ...fact("Last finished", time(container.finished_at)), ...fact(isReady ? "Checked" : "Last known", time(saved.at)));
    } else {
      facts.append(...fact("Availability", loading ? "Checking Docker…" : entry?.report.status === "ready"
        ? (entry.report.truncated ? "Outside the latest 200 containers or no longer present" : "ID no longer reported")
        : labels[entry?.report.status] || "Owning machine unavailable"));
    }
    replace(detailData, facts);
    const reason = !container ? "" : !isReady ? "Refresh the inventory before using lifecycle actions."
      : loading ? "Checking the current lifecycle state…"
        : machinePending(node) ? "An action is pending on this machine."
          : !container.actions.length ? "Observation only. This state and owner policy offer no lifecycle actions."
            : container.actions.some((action) => unresolved(entry, container, action))
              ? "An exact action remains unconfirmed for this observation. Check the owning engine and Activity."
              : "Use only the actions enabled by the owning machine’s policy.";
    const buttons = !container ? [] : container.actions.map((action) => {
      const control = button(cap(action), () => {
        const owner = byOwner(selection?.node);
        confirmAction(owner, row(owner, selection?.id), action);
      }, "container-action");
      control.setAttribute("aria-disabled", String(!canAct(entry, container, action)));
      control.dataset.containerFocus = `action-${action}`;
      return control;
    });
    replace(detailControls, ...(reason ? [make("p", reason)] : []), ...(buttons.length ? [box("container-actions", ...buttons)] : []));
    renderReceipt();
  }

  function focusDetail() {
    detailHeader.firstElementChild?.focus({ preventScroll: true });
  }

  function render() {
    if (root.hidden) return;
    filters.hidden = !!selection;
    coverage.hidden = !!selection;
    detail.hidden = !selection;
    list.hidden = !!selection;
    clearFilters.hidden = !!selection || ![query, group, machine, state, access].some((control) => control.value);
    const peers = layoutChoices();
    hooks.scope((selection?.node && hostLabel(selection.node)) || [group.value, hostLabel(machine.value)].filter(Boolean).join(" / ") || "All machines");
    if (selection) {
      announce(announcement || (loading ? "Refreshing Docker inventory…" : error ? "Docker refresh failed." : ""));
      renderDetail();
    } else {
      renderCoverage(peers);
      renderList(peers);
    }
    if (confirmation) {
      const entry = byOwner(confirmation.node);
      const current = row(entry, confirmation.id);
      if (current?.revision !== confirmation.revision || !canAct(entry, current, confirmation.action)) {
        confirm.setAttribute("aria-disabled", "true");
        modalEffect.textContent = "This observation is no longer current. Cancel and check the latest state.";
      }
    }
  }

  function confirmAction(entry, container, action) {
    if (!canAct(entry, container, action) || modal.open) return;
    modalOpener = document.activeElement;
    confirmation = { node: entry.node, id: container.id, revision: container.revision, action };
    modalTitle.textContent = `${cap(action)} ${titleFor(container)}?`;
    modalEffect.textContent = effects[action];
    modalFacts.replaceChildren(...fact("Machine", label(entry)), ...fact("Container", titleFor(container)), ...fact("Full ID", container.id, true),
      ...fact("Observed state", cap(container.state)));
    confirm.textContent = `${cap(action)} container`;
    confirm.removeAttribute("aria-disabled");
    modal.showModal();
    cancel.focus();
  }

  function receiptPath(target) {
    return `containers/${encodeURIComponent(target.node)}/receipts/${target.ticket}`;
  }

  function validReceipt(record, target) {
    return record?.ticket === target.ticket && record.node === target.node && record.id === target.id
      && Number.isSafeInteger(record.time) && /^[a-f0-9]{64}$/.test(record.revision)
      && ["pending", "verified", "refused", "unknown"].includes(record.outcome)
      && ["container_start", "container_stop", "container_restart"].includes(record.action)
      && (!target.revision || record.revision === target.revision)
      && (!target.action || record.action === target.action);
  }

  function selectedReceipt(target) {
    return selection?.ticket === target.ticket && selection.node === target.node && selection.id === target.id;
  }

  function finalReceipt(record) {
    return Number.isSafeInteger(record?.time) && record.outcome !== "pending";
  }

  function readReceipt(target) {
    if (!target?.ticket) return;
    const { ticket } = target;
    if (fetchingTickets.has(ticket)) return fetchingTickets.get(ticket);
    const current = session;
    const before = readbacks.get(ticket);
    const expected = { ...target, action: before?.action, revision: before?.revision };
    const read = (async () => {
      try {
        const record = await hooks.api(receiptPath(target));
        if (current !== session || readbacks.get(ticket) !== before) return;
        if (!validReceipt(record, expected)) throw new Error("unmatched receipt");
        if (finalReceipt(before) && record.outcome !== before.outcome) return;
        readbacks.set(ticket, record);
        if (selectedReceipt(target)) announcement = receiptLabels[record.outcome];
      } catch (_) {
        if (current === session && readbacks.get(ticket) === before && selectedReceipt(target)) {
          announcement = "The exact receipt is unavailable. Check again from this ticket or Activity.";
        }
      } finally {
        if (current === session) {
          fetchingTickets.delete(ticket);
          render();
        }
      }
    })();
    fetchingTickets.set(ticket, read);
    render();
    return read;
  }

  function receiptInScope(target) {
    if (!open) return false;
    if (selection) return selection.node === target.node;
    if (machine.value) return machine.value === target.node;
    return !group.value || byOwner(target.node)?.group === group.value;
  }

  function refreshReceipts() {
    const batch = receiptRefresh;
    const targets = new Map();
    if (selection?.ticket) targets.set(selection.ticket, selection);
    for (const receipt of readbacks.values()) {
      if (receipt.outcome === "pending" && receiptInScope(receipt)) targets.set(receipt.ticket, receipt);
    }
    batch.queue = [...targets.values()];
    const count = Math.min(batch.queue.length, receiptConcurrency - batch.workers);
    for (let i = 0; i < count; i++) void checkReceipts(batch);
  }

  async function checkReceipts(batch) {
    batch.workers++;
    try {
      while (batch === receiptRefresh && batch.queue.length) {
        const target = batch.queue.shift();
        if (!receiptInScope(target)) continue;
        // An older in-flight read may have captured pending before the explicit Refresh.
        await fetchingTickets.get(target.ticket);
        if (batch === receiptRefresh && receiptInScope(target)
          && (selectedReceipt(target) || readbacks.get(target.ticket)?.outcome === "pending")) {
          await readReceipt(target);
        }
      }
    } finally {
      batch.workers--;
    }
  }

  async function dispatch() {
    const intent = confirmation;
    if (!intent || confirm.getAttribute("aria-disabled") === "true") return;
    const entry = byOwner(intent.node);
    const latest = row(entry, intent.id);
    if (latest?.revision !== intent.revision || !canAct(entry, latest, intent.action)) {
      render();
      return;
    }
    const current = session;
    const ticket = crypto.randomUUID();
    const target = { node: intent.node, id: intent.id, ticket };
    const localReceipt = { ...target, action: `container_${intent.action}`, revision: intent.revision };
    closeConfirmation(false);
    pending.set(intent.node, ticket);
    readbacks.set(ticket, { ...localReceipt, outcome: "pending" });
    hooks.select(target, false);
    announcement = `${cap(intent.action)} request pending…`;
    render();
    try {
      const body = { id: intent.id, revision: intent.revision, action: intent.action, ticket };
      const result = await hooks.api(`containers/${encodeURIComponent(intent.node)}`, body);
      if (current !== session) return;
      if (!validReceipt(result, localReceipt) || result.outcome === "pending") {
        throw new Error("unmatched receipt");
      }
      readbacks.set(ticket, result);
      if (selectedReceipt(target)) announcement = receiptLabels[result.outcome];
    } catch (failure) {
      if (current !== session || finalReceipt(readbacks.get(ticket))) return;
      if (failure.message === "409") {
        readbacks.set(ticket, { ...localReceipt, outcome: "conflict" });
        if (selectedReceipt(target)) announcement = receiptLabels.conflict;
      } else if (["400", "403", "404", "422", "423"].includes(failure.message)) {
        readbacks.set(ticket, { ...localReceipt, outcome: "refused" });
        if (selectedReceipt(target)) announcement = receiptLabels.refused;
      } else {
        if (!Number.isSafeInteger(readbacks.get(ticket)?.time)) {
          readbacks.set(ticket, { ...localReceipt, outcome: "unknown" });
        }
        await readReceipt(target);
      }
    } finally {
      if (current === session) {
        pending.delete(intent.node);
        const observation = received.get(intent.node);
        if (observation) observation.mark = -Infinity;
        request++;
        loading = false;
        if (open) void refresh();
      }
    }
  }

  async function refresh() {
    if (loading) return;
    const sequence = ++request;
    loading = true;
    render();
    try {
      const observations = await hooks.api("containers");
      if (sequence !== request) return;
      const inspectedAt = Date.now();
      const mark = performance.now();
      machines = observations;
      for (const entry of machines) {
        if (entry.report.status === "ready") {
          received.set(entry.node, { rows: entry.report.containers, at: inspectedAt, mark });
        } else if (["not_enrolled", "permission_denied", "policy_unavailable", "access_required"].includes(entry.report.status)) {
          received.delete(entry.node);
        }
      }
      error = false;
    } catch (_) {
      if (sequence !== request) return;
      error = true;
      announcement = "";
    } finally {
      if (sequence === request) {
        loading = false;
        loaded = true;
        checkedAt = performance.now();
        render();
      }
    }
  }

  return {
    show(target = null, focus = false) {
      const previous = selection;
      const entering = !open;
      open = true;
      selection = target;
      root.hidden = false;
      if (previous?.ticket !== target?.ticket || previous?.id !== target?.id) announcement = "";
      if (modal.open && (previous?.node !== target?.node || previous?.id !== target?.id)) closeConfirmation(false);
      render();
      if (entering) void refresh();
      if (target?.ticket && !readbacks.has(target.ticket)) void readReceipt(target);
      if (focus && selection) focusDetail();
      if (focus && !selection) {
        const key = lastTarget && `${lastTarget.node}/${lastTarget.id}`;
        ([...list.querySelectorAll("[data-container-focus]")].find((item) => item.dataset.containerFocus === key) || list).focus();
      }
      lastTarget = target || lastTarget;
    },
    hide() {
      open = false;
      root.hidden = true;
      if (modal.open) closeConfirmation(false);
    },
    clear() {
      this.hide();
      request++;
      session++;
      loading = loaded = error = false;
      selection = lastTarget = null;
      announcement = "";
      queuedMachine = "";
      machines = [];
      received.clear();
      readbacks.clear();
      pending.clear();
      fetchingTickets.clear();
      receiptRefresh = { queue: [], workers: 0 };
      for (const field of [query, group, machine, state, access]) field.value = "";
    },
    scopeMachine(node) {
      for (const field of [query, group, state, access]) field.value = "";
      queuedMachine = node;
      listLimit = pageSize;
    },
    vaultChanged() {
      request++;
      loading = false;
      for (const entry of machines) {
        if (!entry.vault_ssh) continue;
        received.delete(entry.node);
        entry.report = { status: "access_required", containers: [] };
      }
      if (open) void refresh();
    },
    tick(intervalSeconds) {
      if (open && loaded && intervalSeconds > 0 && !document.hidden && !loading &&
          !modal.open && !pending.size && performance.now() - checkedAt >= intervalSeconds * 1000) {
        void refresh();
        return;
      }
      const snapshot = machines.filter(ready).map((entry) => entry.node).join(" ");
      if (snapshot === aging) return;
      aging = snapshot;
      render();
    },
    refresh() {
      announcement = "";
      void refresh();
      refreshReceipts();
    },
  };
}
