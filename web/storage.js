"use strict";

function storageView(panel, request, openSetup, updateScope, hostLabel = (id) => id) {
  const freshFor = 5 * 60 * 1000;
  const perPage = 24;
  const namespace = "http://www.w3.org/2000/svg";
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
  const formatter = new Intl.NumberFormat(undefined, { maximumFractionDigits: 1 });
  const timeFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "medium" });
  const instantFormat = new Intl.DateTimeFormat(undefined, {
    month: "short", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric", fractionalSecondDigits: 3,
  });

  function el(tag, text, className) {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    if (className) node.className = className;
    return node;
  }

  function container(tag, className, ...children) {
    const node = el(tag, null, className);
    node.append(...children);
    return node;
  }

  function action(label, run, className) {
    const button = el("button", label, className);
    button.type = "button";
    button.onclick = run;
    return button;
  }

  function graphic(tag, attrs) {
    const node = document.createElementNS(namespace, tag);
    for (const [name, value] of Object.entries(attrs)) node.setAttribute(name, value);
    return node;
  }

  function bytes(value) {
    const amount = BigInt(value);
    let divisor = 1n;
    let unit = 0;
    while (amount >= divisor * 1024n && unit < units.length - 1) {
      divisor *= 1024n;
      unit++;
    }
    if (!unit) return formatter.format(amount) + " B";
    const rounded = Number((amount * 10n + divisor / 2n) / divisor) / 10;
    return formatter.format(rounded) + " " + units[unit];
  }

  function usage(sample) {
    const used = BigInt(sample.used);
    const usable = used + BigInt(sample.available);
    if (usable === 0n) return null;
    return Number((used * 1000n) / usable) / 10;
  }

  function date(at, format = timeFormat) {
    const stamp = new Date(at);
    const time = el("time", format.format(stamp));
    time.dateTime = stamp.toISOString();
    return time;
  }

  const status = el("p", "", "disk-status");
  status.setAttribute("role", "status");
  const refresh = action("Check storage", () => check());
  refresh.className = "primary disk-check";
  const setup = action("Set up storage", () => openSetup(machine.value), "disk-setup");
  const results = el("div", null, "disk-results");
  const totals = el("div", null, "disk-totals");
  const unreported = el("div", null, "disk-unreported");
  let unreportedKey = "";
  const toolbar = container("div", "disk-toolbar",
    container("div", "disk-actions", refresh, setup), status);
  const group = el("select");
  const machine = el("select");
  const search = el("input");
  search.type = "search";
  search.placeholder = "Filter";
  const sort = el("select");
  sort.append(new Option("Pressure", "pressure"), new Option("Machine name", "machine"));
  const filters = container("div", "disk-filters",
    container("label", "filter-field", el("span", "Group"), group),
    container("label", "filter-field", el("span", "Machine"), machine),
    container("label", "filter-field", el("span", "Filesystem"), search),
    container("label", "filter-field", el("span", "Sort by"), sort));
  const intro = el("p", "Available space across enrolled filesystems.", "disk-intro");
  const legend = container("div", "disk-legend",
    ...[["Used", "used"], ["Available", "available"], ["Reserved", "reserved"]].map(([label, tone]) =>
      container("span", "", el("i", null, "disk-swatch " + tone), label)));
  const threshold = container("details", "disk-thresholds",
    el("summary", "Thresholds"),
    el("p", "Attention starts at 85% used and Critical at 95%, based on used plus available space. The capacity bar includes reserved space. Shared filesystems may appear on more than one machine."));
  const metrics = container("div", "disk-metrics", totals, container("div", "disk-key", legend, threshold));
  const more = action("Show more filesystems", () => {
    const previous = limit;
    limit += perPage;
    draw();
    results.children[previous]?.querySelector("h2")?.focus();
  }, "disk-more");
  const scopeNotice = el("p", "", "disk-warning");
  scopeNotice.setAttribute("role", "status");
  const viewBody = container("div", "", intro, toolbar, metrics, filters, scopeNotice, results, more, unreported);

  const nodes = new Map();
  const cards = new Map();
  const failures = new Set();
  const vaultBlocked = new Set();
  let session = 0;
  let visible = false;
  let initialized = false;
  let loading = false;
  let unavailable = false;
  let checking = false;
  let checkFinished = false;
  let pending = 0;
  let totalChecks = 0;
  let selectedMachine = "";
  let selectedGroup = "";
  let lastStatus = "";
  let limit = perPage;

  function inScope() {
    return [...nodes.values()].filter((row) =>
      (!selectedMachine || selectedMachine === row.id) && (!selectedGroup || selectedGroup === row.group));
  }

  function options(field, entries, empty, selected) {
    const all = [["", empty], ...entries];
    if (field.options.length === all.length
      && all.every(([value, text], i) => field.options[i].value === value && field.options[i].text === text)) {
      field.value = selected;
      return;
    }
    field.replaceChildren(...all.map(([value, text]) => new Option(text, value)));
    field.value = selected;
  }

  function changeScope(byMachine) {
    limit = perPage;
    const row = nodes.get(selectedMachine);
    if (row && selectedGroup && row.group !== selectedGroup) {
      if (byMachine) selectedGroup = "";
      else selectedMachine = "";
    }
    updateScope([selectedGroup, hostLabel(selectedMachine)].filter(Boolean).join(" / "));
    draw();
  }

  group.onchange = () => { selectedGroup = group.value; changeScope(false); };
  machine.onchange = () => { selectedMachine = machine.value; changeScope(true); };
  search.oninput = sort.onchange = () => { limit = perPage; changeScope(false); };

  async function load() {
    if (loading || initialized) return;
    const stamp = session;
    loading = true;
    draw();
    try {
      const rows = await request("storage");
      if (stamp !== session) return;
      for (const row of rows) nodes.set(row.id, row);
      initialized = true;
      unavailable = false;
    } catch (error) {
      if (stamp !== session) return;
      unavailable = true;
    } finally {
      if (stamp === session) {
        loading = false;
        draw();
      }
    }
    if (stamp === session && visible && initialized) await check(true);
  }

  async function check(staleOnly = false) {
    if (checking || loading) return;
    if (!initialized) {
      await load();
      return;
    }
    const stamp = session;
    const scope = [selectedGroup, selectedMachine].join("/");
    const targets = inScope().filter((row) =>
      !staleOnly || !row.checked_at || Date.now() - row.checked_at >= freshFor);
    if (!targets.length) return;
    checking = true;
    checkFinished = false;
    const queue = targets.map((row) => row.id);
    pending = totalChecks = queue.length;
    draw();
    async function worker() {
      while (stamp === session && visible && queue.length && scope === [selectedGroup, selectedMachine].join("/")) {
        const id = queue.shift();
        try {
          const row = await request("storage/" + encodeURIComponent(id), {});
          if (stamp !== session) return;
          nodes.set(id, row);
          failures.delete(id);
          vaultBlocked.delete(id);
        } catch (error) {
          if (stamp !== session) return;
          if (error.vaultBlocked) vaultBlocked.add(id);
          else {
            vaultBlocked.delete(id);
            failures.add(id);
          }
        }
        pending--;
        draw();
      }
    }
    await Promise.all(Array.from({ length: Math.min(6, targets.length) }, worker));
    if (stamp === session) {
      checking = false;
      checkFinished = pending === 0;
      draw();
    }
  }

  function state(row, volume) {
    if (!volume.sample) return ["Unavailable", "warn"];
    if (!row.reachable || !volume.current || failures.has(row.id)
        || Date.now() - volume.sample.at >= freshFor) return ["Last known", "warn"];
    const percent = usage(volume.sample);
    if (percent === null) return ["Critical", "bad"];
    if (percent >= 95) return ["Critical", "bad"];
    if (percent >= 85) return ["Attention", "warn"];
    return ["Current", "good"];
  }

  function bar(sample, tone) {
    const svg = graphic("svg", {
      viewBox: "0 0 1000 10", preserveAspectRatio: "none", "aria-hidden": "true", class: "disk-bar",
    });
    let left = 0;
    let measured = 0n;
    const total = BigInt(sample.total);
    for (const key of ["used", "available", "reserved"]) {
      measured += BigInt(sample[key]);
      const end = Number(measured * 1000n / total);
      if (end > left) svg.append(graphic("rect", {
        x: left, width: end - left, height: 10, class: key + (key === "used" ? " " + tone : ""),
      }));
      left = end;
    }
    return svg;
  }

  function facts(sample) {
    const data = el("dl", null, "disk-facts");
    for (const [label, field] of [["Used", "used"], ["Reserved", "reserved"], ["Capacity", "total"]]) {
      data.append(container("div", "", el("dt", label), el("dd", bytes(sample[field]))));
    }
    return data;
  }

  function plot(samples) {
    const svg = graphic("svg", { viewBox: "0 0 320 116", "aria-hidden": "true", class: "disk-plot" });
    const first = samples[0].at;
    const span = Math.max(samples.at(-1).at - first, 1);
    for (const [percent, label] of [[100, "100%"], [50, "50%"], [0, "0%"]]) {
      const y = 10 + (100 - percent) * .96;
      svg.append(graphic("line", { x1: 38, x2: 312, y1: y, y2: y }));
      const axis = graphic("text", { x: 0, y: y + 4 });
      axis.textContent = label;
      svg.append(axis);
    }
    let last = null;
    for (const sample of samples) {
      const percent = usage(sample);
      if (percent === null) { last = null; continue; }
      const x = 40 + 267 * (sample.at - first) / span;
      const y = 10 + (100 - percent) * .96;
      if (last?.series === sample.series && sample.connected) {
        svg.append(graphic("line", { x1: last.x, x2: x, y1: last.y, y2: y, class: "trace" }));
      }
      svg.append(graphic("circle", { cx: x, cy: y, r: 3.7 }));
      last = { x, y, series: sample.series };
    }
    return svg;
  }

  function historyReport(samples) {
    if (!samples.length) return el("p", "No retained readings.");
    const parts = [];
    const previous = samples.at(-2);
    const latest = samples.at(-1);
    if (previous?.series === latest.series) {
      const difference = BigInt(latest.used) - BigInt(previous.used);
      const label = difference === 0n ? "Used space unchanged" :
        (difference > 0n ? "+" : "−") + bytes(difference > 0n ? difference : -difference) + " used";
      parts.push(container("p", "disk-delta", label, " since ", date(previous.at), "."));
    } else if (latest.series > 1) {
      parts.push(el("p", "The enrolled mount or device changed. Comparison starts with this series.", "disk-delta"));
    } else {
      parts.push(el("p", "Check again to compare this reading with a later one.", "disk-delta"));
    }
    if (samples.length > 1) {
      const format = latest.at - samples[0].at < 1000 ? instantFormat : timeFormat;
      parts.push(plot(samples),
        container("p", "disk-plot-dates", date(samples[0].at, format), date(latest.at, format)),
        el("p", "Usable space used at each check. Gaps mark interrupted readings or a different device.", "disk-plot-note"));
    }
    const list = el("ul", null, "disk-sample-list");
    for (const sample of [...samples].reverse()) {
      const percent = usage(sample);
      list.append(container("li", "", date(sample.at),
        ` · ${bytes(sample.used)} used · ${bytes(sample.available)} available` +
        (percent === null ? "" : ` · ${formatter.format(percent)}%`) +
        (sample.series > 1 ? ` · Series ${sample.series}` : "")));
    }
    const table = container("details", "disk-sample-details",
      el("summary", "Recorded readings (" + samples.length + ")"), list);
    parts.push(table);
    return container("div", "disk-history-content", ...parts);
  }

  function makeCard(key, row, volume) {
    const heading = el("h2", "", "disk-volume-name");
    const body = el("div", null, "disk-volume-body");
    heading.tabIndex = -1;
    const owner = el("p", "", "disk-owner");
    const chip = el("span", "", "badge");
    const history = el("details", null, "disk-history");
    const historyBody = el("div");
    const historyStatus = el("p");
    historyStatus.setAttribute("role", "status");
    const retry = action("Retry history", loadHistory);
    const summary = el("summary", "Usage history");
    summary.setAttribute("aria-label", "Usage history for " + volume.id + " on " + hostLabel(row.id));
    history.append(summary, historyBody);
    const prefix = container("div", "disk-card-head", heading, chip, owner);
    const card = container("article", "disk-card", prefix, body, history);
    card.dataset.disk = key;
    const view = { card, heading, body, owner, chip, history, historyBody };
    async function loadHistory() {
      const version = view.sampleVersion;
      if (!version || !history.open || !visible || view.historyVersion === version) return;
      const stamp = session;
      const pinned = view.historyVersion = version;
      if (retry.parentNode === historyBody) {
        retry.setAttribute("aria-disabled", "true");
        historyStatus.textContent = "Loading readings…";
      } else if (!historyBody.querySelector(".disk-history-content")) {
        historyStatus.textContent = "Loading readings…";
        historyBody.replaceChildren(historyStatus);
      }
      try {
        const samples = await request(`storage/${encodeURIComponent(row.id)}/${encodeURIComponent(volume.id)}/history`);
        if (session === stamp && view.historyVersion === pinned && view.sampleVersion === pinned) {
          const wasOpen = historyBody.querySelector(".disk-sample-details")?.open;
          const active = document.activeElement;
          const focused = visible && history.open && historyBody.contains(active);
          historyBody.replaceChildren(historyReport(samples));
          const sampleDetails = historyBody.querySelector(".disk-sample-details");
          if (sampleDetails) sampleDetails.open = wasOpen;
          if (focused) {
            const destination = active === retry ? summary : sampleDetails?.querySelector("summary") || summary;
            destination.focus({ preventScroll: true });
          }
        }
      } catch {
        if (session === stamp && view.historyVersion === pinned && view.sampleVersion === pinned) {
          view.historyVersion = null;
          retry.removeAttribute("aria-disabled");
          historyStatus.textContent = "History unavailable.";
          if (retry.parentNode !== historyBody) {
            const focused = visible && history.open && historyBody.contains(document.activeElement);
            historyBody.replaceChildren(historyStatus, retry);
            if (focused) summary.focus({ preventScroll: true });
          }
        }
      }
    }
    history.addEventListener("toggle", loadHistory);
    view.loadHistory = loadHistory;
    return view;
  }

  function updateCard(view, row, volume) {
    const [label, tone] = state(row, volume);
    const aliases = row.volumes.filter((entry) => entry.alias_of === volume.id).map((entry) => entry.label);
    const version = JSON.stringify([row.checked_at, label, volume, aliases]);
    if (view.version === version) return;
    view.version = version;
    view.sampleVersion = volume.sample ? volume.sample.at + ":" + volume.sample.series : null;
    view.heading.textContent = volume.label;
    const details = [row.group, row.transport === "ssh" ? "SSH" : "Local",
      volume.id !== volume.label ? volume.id : ""].filter(Boolean).join(" · ");
    view.owner.replaceChildren(el("strong", hostLabel(row.id)), " · " + details);
    view.chip.textContent = label;
    view.chip.className = "badge " + tone;
    const sample = volume.sample;
    view.history.hidden = !sample;
    if (!sample) {
      view.body.replaceChildren(el("p", "No reading. Check the enrolled mount on this machine."));
      return;
    }
    const pressure = usage(sample);
    const primary = container("div", "disk-primary",
      container("div", "", el("strong", bytes(sample.available)), el("span", " available")),
      el("p", pressure === null ? "No usable space" : formatter.format(pressure) + "% used of usable space", "disk-pressure"));
    const provenance = container("p", "disk-provenance", "Sampled ", date(sample.at));
    if (volume.series_changed) provenance.append(" · Device or enrollment changed");
    view.body.replaceChildren(primary, bar(sample, label === "Last known" ? "historical" : tone), facts(sample), provenance);
    if (aliases.length) view.body.append(el("p", "Also enrolled as " + aliases.join(", "), "disk-provenance disk-alias"));
    if (view.history.open) void view.loadHistory();
  }

  function draw() {
    if (!visible) return;
    const rows = inScope();
    const groups = [...new Set([...nodes.values()].map((row) => row.group).filter(Boolean))].sort();
    const machines = [...nodes.values()].filter((row) => !selectedGroup || row.group === selectedGroup)
      .map((row) => row.id).sort();
    options(group, groups.map(id => [id, id]), "All groups", selectedGroup);
    options(machine, machines.map(id => [id, hostLabel(id)]), "All", selectedMachine);
    refresh.setAttribute("aria-disabled", String(loading || checking || (initialized && !rows.length)));
    refresh.textContent = checking ? "Checking…" : "Check storage";
    filters.hidden = !initialized;
    const previous = Math.max(0, ...rows.map((row) => row.checked_at ?? 0));
    const skipped = rows.filter(row => vaultBlocked.has(row.id)).length;
    const statusKey = JSON.stringify([loading, checking, totalChecks, pending, previous, checkFinished, skipped]);
    if (statusKey !== lastStatus) {
      lastStatus = statusKey;
      status.replaceChildren(...(
        loading ? ["Loading storage…"] :
        checking ? [`Checking storage · ${totalChecks - pending} of ${totalChecks} machines`] :
        previous ? ["Last checked ", date(previous), checkFinished ? skipped ? " · Some checks skipped" : " · Check complete" : ""] :
        ["No storage checks yet"]
      ));
    }
    const allVolumes = rows.flatMap((row) => row.volumes.filter((volume) => !volume.alias_of)
      .map((volume) => ({row,volume})));
    for (const [key] of cards) {
      const [node, id] = key.split("/");
      if (!nodes.get(node)?.volumes.some((volume) => volume.id === id && !volume.alias_of)) cards.delete(key);
    }
    const reads = allVolumes.filter(({row,volume}) => !["Last known", "Unavailable"].includes(state(row,volume)[0])).length;
    const alerts = allVolumes.filter(({row,volume}) => ["Critical", "Attention"].includes(state(row,volume)[0])).length;
    const interrupted = rows.filter(row => failures.has(row.id) || (row.checked_at && !row.reachable)).length;
    totals.replaceChildren(
      ...[[reads, "Current readings"], [alerts, "Need attention"], [interrupted, "Machines unavailable"]]
        .map(([count, label]) => container("div", "disk-total", el("strong", count), el("small", label))));
    metrics.hidden = !allVolumes.length && !interrupted;
    scopeNotice.hidden = !unavailable && !interrupted && !skipped;
    const warning = unavailable
      ? "Storage records are unavailable. Check again to retry."
      : [
        interrupted ? `Storage unavailable on ${interrupted} ${interrupted === 1 ? "machine" : "machines"}. Check the connection or helper version.` : "",
        skipped ? `Vault access is required to check ${skipped} ${skipped === 1 ? "machine" : "machines"}. Review the unlock and SSH bindings in Vault.` : "",
      ].filter(Boolean).join(" ");
    if (scopeNotice.textContent !== warning) scopeNotice.textContent = warning;
    const term = search.value.toLowerCase().trim();
    const noVolumes = rows.filter((row) => !row.volumes.length && row.checked_at
      && (!term || [row.id, hostLabel(row.id), row.group].some(value => value.toLowerCase().includes(term))));
    const noVolumesKey = JSON.stringify(noVolumes.map(row => [row.id, row.reachable, row.checked_at, failures.has(row.id)]));
    if (noVolumesKey !== unreportedKey) {
      unreportedKey = noVolumesKey;
      unreported.hidden = !noVolumes.length;
      const list = el("ul");
      for (const row of noVolumes) {
        const label = row.reachable && !failures.has(row.id) ? "No filesystems enrolled" : "Storage unavailable";
        list.append(container("li", "",
          container("div", "", el("strong", hostLabel(row.id)), el("small", [row.group, row.transport === "ssh" ? "SSH" : "Local"].filter(Boolean).join(" · "))),
          el("span", label, "badge" + (label === "Storage unavailable" ? " warn" : ""))));
      }
      unreported.replaceChildren(el("h2", "Machines without readings"), list);
    }
    const matching = allVolumes.filter(({row,volume}) =>
      [row.id, row.group, volume.id, volume.label,
        ...row.volumes.filter((entry) => entry.alias_of === volume.id).flatMap((entry) => [entry.id, entry.label]),
      ].some(value => value.toLowerCase().includes(term)));
    matching.sort((a,b) => {
      const identity = a.row.id.localeCompare(b.row.id) || a.volume.id.localeCompare(b.volume.id);
      if (sort.value === "machine") return identity;
      const pressure = (item) => item.volume.sample ? usage(item.volume.sample) ?? 100 : -1;
      const severity = ({row,volume}) => ["Current","Attention","Critical"].includes(state(row,volume)[0]) ? 1 : 0;
      return severity(b) - severity(a) || pressure(b) - pressure(a) || identity;
    });
    more.hidden = matching.length <= limit;
    const active = document.activeElement;
    const oldCard = active?.closest(".disk-card");
    const oldTop = oldCard ? active.getBoundingClientRect().top : null;
    const want = [];
    for (const {row,volume} of matching.slice(0,limit)) {
      const key = row.id + "/" + volume.id;
      let view = cards.get(key);
      if (!view) {
        view = makeCard(key,row,volume);
        cards.set(key,view);
      }
      updateCard(view,row,volume);
      want.push(view.card);
    }
    if (!want.length) {
      let message = "Enroll a filesystem from Setup to start collecting storage readings.";
      if (loading || (checking && !rows.some(row => row.checked_at))) message = "Waiting for the first storage readings…";
      else if (unavailable || (!allVolumes.length && interrupted)) message = "No readings available in this scope.";
      else if (term || !rows.length) message = "No filesystems match this scope or search.";
      if (results.firstElementChild?.classList.contains("disk-empty")
          && results.firstElementChild.textContent === message) return;
      want.push(el("p", message, "disk-empty"));
    }
    const keep = new Set(want);
    for (const child of [...results.children]) if (!keep.has(child)) child.remove();
    want.forEach((card, index) => {
      if (results.children[index] !== card) results.insertBefore(card, results.children[index] || null);
    });
    if (oldCard && active.isConnected && active !== document.activeElement) {
      active.focus({ preventScroll: true });
      window.scrollBy(0, active.getBoundingClientRect().top - oldTop);
    }
    for (const view of cards.values()) {
      if (view.card.isConnected && view.history.open) void view.loadHistory();
    }
  }

  return {
    scope: () => ({ machine: selectedMachine, group: selectedGroup, search: search.value, sort: sort.value }),
    show(preselect) {
      const entered = !visible;
      visible = true;
      panel.hidden = false;
      if (entered) panel.append(viewBody);
      if (preselect) {
        selectedMachine = preselect.machine;
        selectedGroup = preselect.group;
        search.value = preselect.search || "";
        sort.value = preselect.sort || "pressure";
      }
      updateScope([selectedGroup, hostLabel(selectedMachine)].filter(Boolean).join(" / "));
      if (!initialized && !unavailable) void load();
      else {
        draw();
        if (entered && initialized) void check(true);
      }
    },
    tick() { if (visible && initialized && !checking) draw(); },
    hide() {
      if (!visible) return;
      visible = false;
      panel.hidden = true;
      viewBody.remove();
    },
    clear() {
      session++;
      nodes.clear();
      cards.clear();
      failures.clear();
      vaultBlocked.clear();
      for (const target of [results, group, machine, status, totals, scopeNotice, unreported]) target.replaceChildren();
      selectedGroup = selectedMachine = search.value = "";
      sort.value = "pressure";
      visible = initialized = loading = unavailable = checking = checkFinished = false;
      lastStatus = "";
      unreportedKey = "";
      panel.hidden = true;
      viewBody.remove();
    },
  };
}
