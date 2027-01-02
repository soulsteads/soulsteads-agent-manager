"use strict";

window.ManagerVault = { create: createManagerVault };

function createManagerVault(section, {api, refreshFleet}) {
  const SSH = "ssh_private_key";
  const size = new TextEncoder();
  const displayTime = new Intl.DateTimeFormat(undefined, {dateStyle: "medium", timeStyle: "short"});
  const states = {
    disabled: "Unavailable in this build",
    uninitialized: "Setup required",
    locked: "Locked",
    unlocked: "Unlocked",
    unknown: "Status unknown",
    loading: "Checking status…",
  };
  const kindName = kind => kind === SSH ? "SSH private key" : "API secret";

  function el(tag, text, className) {
    const node = document.createElement(tag);
    if (text) node.textContent = text;
    if (className) node.className = className;
    return node;
  }

  function block(tag, className, ...children) {
    const node = el(tag, null, className);
    node.append(...children);
    return node;
  }

  function button(text, action, className, focusKey) {
    const control = el("button", text, className);
    control.type = "button";
    if (focusKey) control.dataset.vaultFocus = focusKey;
    if (action) control.onclick = () => { if (!flight && !providerFlight) action(control); };
    if (flight || providerFlight) control.setAttribute("aria-disabled", "true");
    return control;
  }

  function note(label, value, wide = false) {
    return block("div", wide ? "vault-fact vault-fact-wide" : "vault-fact", el("dt", label), el("dd", value));
  }

  function field(label, input, helpText) {
    const name = el("span", label, "vault-label");
    const labelNode = block("label", "", name, input);
    if (helpText) {
      const help = el("p", helpText, "vault-hint");
      help.id = "vault-" + input.id + "-help";
      input.setAttribute("aria-describedby", help.id);
      return block("div", "vault-field", labelNode, help);
    }
    return block("div", "vault-field", labelNode);
  }

  function input(id, type) {
    const control = el("input");
    control.id = id;
    control.type = type;
    control.autocomplete = "off";
    control.autocapitalize = "off";
    control.spellcheck = false;
    control.required = true;
    return control;
  }

  function form(className) {
    const node = el("form", null, className);
    node.autocomplete = "off";
    return node;
  }

  let visible = false, epoch = 0, identity = 0;
  let snapshot = null, status = "loading", deadline = 0, timer = 0, flight = null;
  let providerFlight = null;
  let screenKey = "", clearScreenSecret = () => {}, draft = null;

  const statusText = el("strong");
  const expiry = el("span", null, "vault-expiry");
  const notice = el("p", null, "vault-notice");
  notice.setAttribute("role", "status");
  notice.setAttribute("aria-atomic", "true");
  const recheck = button("Recheck status", () => refresh(), "vault-secondary", "recheck");
  const toolbarActions = block("div", "vault-actions", recheck);
  const statusBox = block("div", "vault-status",
    block("div", "vault-status-main", el("span", "Vault status", "vault-label"), statusText, expiry),
    toolbarActions);
  const content = el("div", null, "vault-content");
  const providerHost = el("div", null, "vault-provider-host");
  providerHost.hidden = true;
  const dialog = el("dialog", null, "vault-dialog");
  dialog.setAttribute("aria-labelledby", "vault-dialog-title");
  dialog.setAttribute("aria-describedby", "vault-dialog-description");
  section.append(block("div", "vault-shell", statusBox, notice, content, providerHost), dialog);
  const providerUi = window.ManagerVaultProviders?.create(providerHost, {
    api: providerApi,
    refreshVault: next => next ? undefined : refresh(),
    refreshFleet,
  });

  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    closeDraft(true);
  });

  function announce(message, tone = "") {
    notice.textContent = message;
    notice.dataset.tone = tone;
  }

  function clearSecrets() {
    clearScreenSecret();
    draft?.clear();
  }

  function closeDraft(returnFocus = false) {
    if (!draft) return;
    const {opener, key} = draft;
    draft.clear();
    draft = null;
    if (dialog.open) dialog.close();
    dialog.replaceChildren();
    if (returnFocus && visible) focusKey(key, opener);
  }

  function focusKey(key, preferred) {
    if (preferred?.isConnected && !preferred.hidden) {
      preferred.focus({preventScroll: true});
      return;
    }
    const control = [...section.querySelectorAll("[data-vault-focus]")]
      .find(node => node.dataset.vaultFocus === key);
    (control || recheck).focus({preventScroll: true});
  }

  function setBusy(blocked) {
    content.setAttribute("aria-busy", String(blocked));
    for (const control of section.querySelectorAll("button:not([data-vault-cancel])")) {
      if (providerHost.contains(control) || control.closest("[data-vault-provider-action]")) continue;
      if (blocked) control.setAttribute("aria-disabled", "true");
      else control.removeAttribute("aria-disabled");
    }
  }

  function updateClock() {
    if (status !== "unlocked") {
      expiry.textContent = "";
      return;
    }
    const seconds = Math.max(0, Math.ceil((deadline - performance.now()) / 1000));
    if (seconds === 0) {
      clearSecrets();
      const key = dialog.contains(document.activeElement) ? draft?.key : null;
      closeDraft();
      snapshot = null;
      status = "locked";
      deadline = 0;
      clearInterval(timer);
      announce("The unlock period ended. Unlock the vault to continue.", "warning");
      render();
      if (key) focusKey(key);
      if (!flight) updateFleet();
      return;
    }
    const minutes = Math.floor(seconds / 60);
    expiry.textContent = `Locks in ${minutes}:${String(seconds % 60).padStart(2, "0")}`;
  }

  function accept(next, elapsed) {
    if (!next || !Object.hasOwn(states, next.status) || ["unknown", "loading"].includes(next.status)) {
      throw new Error("response");
    }
    if (next.status === "unlocked"
        && (!Number.isFinite(next.expires_in_seconds) || !Array.isArray(next.records) || !Array.isArray(next.targets))) {
      throw new Error("response");
    }
    if (next.status === "unlocked" && snapshot) {
      const revoked = new Set(next.records.filter(record => record.source?.state === "revoked").map(record => record.id));
      const affected = snapshot.targets.filter(target => revoked.has(target.credential_id)).map(target => target.machine);
      if (affected.length) void Promise.resolve().then(() => refreshFleet(affected)).catch(() => {});
    }
    status = next.status;
    snapshot = status === "unlocked" ? next : null;
    deadline = snapshot ? performance.now() + Math.max(0, snapshot.expires_in_seconds * 1000 - elapsed) : 0;
    clearInterval(timer);
    if (status === "unlocked") timer = setInterval(updateClock, 1000);
    updateClock();
  }

  function updateFleet() {
    void Promise.resolve().then(refreshFleet).catch(() => {});
  }

  const confirmations = {
    initialize: "Vault created and unlocked.",
    unlock: "Vault unlocked.",
    lock: "Vault locked. Vault-backed SSH access ended.",
    add: "Credential added.",
    generate_ssh: "Dedicated SSH key created. Review its machine binding below.",
    prepare_host: "Restricted SSH inventory verified. Open Software to review staged packages.",
    rotate: "Credential rotated.",
    delete: "Credential deleted.",
    bind_ssh: "SSH binding approved.",
    unbind_ssh: "SSH binding revoked.",
  };

  function failure(body, error) {
    const code = error?.message;
    if (body?.op === "prepare_host" && draft && ["400", "424", "502", "504"].includes(code)) {
      draft.error.textContent = ({
        "400": "Use a different authorized setup key and verify the host identity.",
        "424": "Manager could not verify a package download. Check HTTPS access and try again.",
        "502": "Setup could not be confirmed. Inspect the target before retrying: its helper, policy, archives or restricted login may already have changed.",
        "504": "The restricted inventory check failed. Refresh Machines and verify the host’s SSH policy before retrying.",
      })[code];
      draft.first.focus();
      return false;
    }
    if (!body || !["400", "403", "422", "429"].includes(code)) clearInterval(timer);
    if (code === "423") {
      closeDraft();
      snapshot = null;
      status = "locked";
      deadline = 0;
      announce("This unlock session ended or was replaced. Unlock again to continue.", "warning");
      updateFleet();
      return true;
    }
    if (code === "503") {
      closeDraft();
      snapshot = null;
      status = "disabled";
      deadline = 0;
      announce("");
      return true;
    }
    if (!body || !["400", "403", "422", "429"].includes(code)) {
      closeDraft();
      snapshot = null;
      status = "unknown";
      deadline = 0;
      announce(body
        ? "The result could not be confirmed. Recheck status and review the current records before retrying."
        : "Vault status could not be verified. Recheck status to continue.", "warning");
      updateFleet();
      return true;
    }
    let message = "Manager rejected the credential or approval. Check the fields and try again.";
    if (code === "429") message = "Vault validation is busy. Wait a moment before retrying.";
    else if (code === "403") message = "Manager rejected this request. Use the console from its configured origin.";
    else if (body.op === "unlock") message = "The passphrase was rejected. Enter it again.";
    else if (body.op === "initialize") message = "Enter a passphrase between 12 and 256 UTF-8 bytes.";
    else if (draft && (body.op === "add" || body.op === "rotate") && draft.ssh?.()) {
      message = "Manager could not read this key. Paste a complete, unencrypted SSH private key.";
    }
    if (draft) {
      draft.error.textContent = message;
      draft.first.focus({preventScroll: true});
    } else announce(message, "warning");
    return false;
  }

  function send(body) {
    if (!visible || flight || providerFlight) return;
    const stamp = epoch;
    const session = identity;
    const priorStatus = status;
    const origin = document.activeElement?.dataset.vaultFocus;
    const modalOrigin = draft?.key;
    const started = performance.now();
    clearSecrets();
    if (draft) draft.error.textContent = "";
    announce(body?.op === "prepare_host" ? "Preparing the SSH host and checking restricted access…" : body ? "Saving change…" : priorStatus === "loading" ? "" : "Checking vault status…");
    const request = Promise.resolve().then(() => {
      const pending = api(body);
      if (body?.op === "prepare_host") delete body.setup_key;
      return pending;
    });
    const task = request.then(next => {
      if (session === identity && body) updateFleet();
      if (!visible || stamp !== epoch) return;
      const dialogFocused = dialog.contains(document.activeElement);
      accept(next, performance.now() - started);
      closeDraft();
      if (next.status !== "unlocked" || status === "unlocked") {
        const message = body?.op === "prepare_host" && body.docker
          ? confirmations.prepare_host + " Check Containers for Docker availability and inventory."
          : body ? confirmations[body.op] : priorStatus === "loading" ? "" : "Vault status updated.";
        announce(message);
      }
      render();
      if (!body && priorStatus !== status) updateFleet();
      if (dialogFocused) focusKey(modalOrigin || origin);
    }).catch(error => {
      if (!visible || stamp !== epoch) return;
      const dialogFocused = dialog.contains(document.activeElement);
      if (failure(body, error)) {
        render();
        if (dialogFocused) focusKey(modalOrigin || origin);
      }
    }).finally(() => {
      if (flight !== task) return;
      flight = null;
      setBusy(false);
      if (draft) draft.cancel.textContent = "Cancel";
    });
    flight = task;
    if (draft) draft.cancel.textContent = "Close";
    setBusy(true);
    return task;
  }

  function providerApi(body) {
    if (!visible || status !== "unlocked") return Promise.reject(new Error("423"));
    if (flight || providerFlight) return Promise.reject(new Error("429"));
    announce("");
    const stamp = epoch;
    const started = performance.now();
    const operation = body?.op;
    const request = api(body, () => epoch !== stamp);
    body = undefined;
    const task = Promise.resolve(request).then(next => {
      if (!visible || stamp !== epoch) throw new Error("423");
      accept(next, performance.now() - started);
      render();
      return next;
    }).catch(error => {
      if (visible && stamp === epoch && error.providerRevoked && snapshot) {
        const revoked = error.providerRevoked;
        snapshot = {...snapshot, review: undefined,
          records: snapshot.records.map(record => record.id === revoked && record.source
            ? {...record, fingerprint: null, revision: null, source: {...record.source, state: "revoked"}} : record),
          targets: snapshot.targets.map(target => target.credential_id === revoked
            ? {...target, credential_id: null, revision: null} : target),
        };
        render();
      }
      if (visible && stamp === epoch && error.message === "423") {
        failure(operation ? {op: operation} : undefined, error);
        render();
      }
      throw error;
    }).finally(() => {
      if (providerFlight === task) {
        providerFlight = null;
        setBusy(Boolean(flight));
      }
    });
    providerFlight = task;
    setBusy(true);
    return task;
  }

  function refresh() {
    if (!visible || flight || providerFlight) return;
    return send();
  }

  function credentialInput(kind, id) {
    const control = input(id, "password");
    if (kind !== SSH) {
      return {
        control,
        field: field("Secret value", control, "Enter the replacement or new value. Stored values are never displayed."),
        get: () => control.value,
        clear: () => { control.value = ""; },
      };
    }

    let pasted = "";
    control.inputMode = "none";
    const feedback = el("p", null, "vault-hint");
    feedback.setAttribute("role", "status");
    const clear = () => {
      pasted = "";
      control.value = "";
      feedback.textContent = "";
    };
    control.addEventListener("paste", event => {
      event.preventDefault();
      if (flight || providerFlight) return;
      clear();
      const value = event.clipboardData?.getData("text/plain") || "";
      if (!value || size.encode(value).length > 16_384) {
        feedback.textContent = "Paste a private key of up to 16 KiB.";
        return;
      }
      pasted = value;
      control.value = "••••••••";
      feedback.textContent = "Private key pasted.";
    });
    control.addEventListener("input", clear);
    control.addEventListener("drop", event => event.preventDefault());
    return {
      control,
      field: block("div", "", field("SSH private key", control,
        "Paste the complete unencrypted private key, including its header and footer. The pasted text stays masked."), feedback),
      get: () => pasted,
      clear,
    };
  }

  function openDraft(opener, {title, description, action, danger, fields = [], focus, payload, ssh, clear = () => {}}) {
    const titleNode = el("h2", title);
    titleNode.id = "vault-dialog-title";
    const desc = el("p", description);
    desc.id = "vault-dialog-description";
    const error = el("p", null, "vault-dialog-error");
    error.setAttribute("role", "alert");
    const cancel = button("Cancel", null, "vault-secondary");
    cancel.dataset.vaultCancel = "";
    cancel.onclick = () => closeDraft(true);
    const submit = button(action, null, danger ? "vault-danger" : "vault-primary");
    submit.type = "submit";
    const editor = form("vault-editor");
    const first = focus || cancel;
    draft = {opener, key: opener.dataset.vaultFocus, clear, error, first, cancel, ssh};
    editor.append(...fields, error, block("div", "vault-actions vault-dialog-actions", cancel, submit));
    editor.addEventListener("submit", event => {
      event.preventDefault();
      if (flight) return;
      const value = payload(error);
      if (value) send(value);
    });
    dialog.replaceChildren(titleNode, desc, editor);
    dialog.showModal();
    first.focus();
  }

  function checkedSecret(editor, error) {
    const value = editor.get();
    if (value && size.encode(value).length <= 16_384) return value;
    editor.clear();
    error.textContent = "Enter a credential value of up to 16 KiB.";
    editor.control.focus();
    return null;
  }

  function openAdd(opener) {
    const label = input("vault-credential-label", "text");
    const type = el("select");
    type.id = "vault-kind";
    type.append(new Option("API secret", "api_secret"), new Option("SSH private key", SSH),
      new Option("Generate a dedicated SSH key", "generate_ssh"));
    const slot = el("div");
    let editor = null;
    function pickEditor() {
      editor?.clear();
      if (type.value === "generate_ssh") {
        editor = null;
        slot.replaceChildren(el("p", "Manager generates an Ed25519 key inside Vault. Use it for one machine only.", "vault-hint"));
        return;
      }
      editor = credentialInput(type.value, "vault-new-secret");
      slot.replaceChildren(editor.field);
    }
    type.addEventListener("change", pickEditor);
    pickEditor();
    openDraft(opener, {
      title: "Add credential",
      description: "Name the credential so you can identify it later. Adding an SSH private key leaves all machine access unchanged.",
      action: "Save credential",
      fields: [field("Credential name", label), field("Credential type", type), slot],
      focus: label,
      clear: () => editor?.clear(),
      ssh: () => type.value === SSH,
      payload: error => {
        const name = label.value.trim();
        if (!name || [...name].length > 80 || /\p{Cc}/u.test(name)) {
          error.textContent = "Enter a name of 1 to 80 characters.";
          label.focus();
          return null;
        }
        if (type.value === "generate_ssh") return {op: "generate_ssh", label: name};
        const secret = checkedSecret(editor, error);
        return secret ? {op: "add", kind: type.value, label: name, secret} : null;
      },
    });
  }

  function openRotate(opener, record, bound) {
    const editor = credentialInput(record.kind, "vault-rotation-secret");
    const description = record.kind === SSH && bound
      ? `Authorize the new public key on the bound machines first. Rotating ${record.label} ends active SSH connections and applies the new key to future approved calls.`
      : `Replace the stored value for ${record.label}. A rejected replacement leaves the current record intact.`;
    openDraft(opener, {
      title: "Rotate credential", description, action: "Rotate credential",
      fields: [editor.field], focus: editor.control, clear: editor.clear,
      ssh: () => record.kind === SSH,
      payload: error => {
        const secret = checkedSecret(editor, error);
        return secret ? {op: "rotate", id: record.id, revision: record.revision, secret} : null;
      },
    });
  }

  function openDelete(opener, record) {
    openDraft(opener, {
      title: "Delete credential",
      description: `Permanently remove the stored credential ${record.label} from this vault.`,
      action: "Delete credential",
      danger: true,
      payload: () => ({op: "delete", id: record.id, revision: record.revision}),
    });
  }

  function targetIdentity(target) {
    if (!target.host || !target.user || !target.port) return "";
    const host = target.host.includes(":") ? `[${target.host}]` : target.host;
    return `${target.user}@${host}:${target.port}`;
  }

  function openBind(opener, target, keys) {
    const select = el("select");
    select.id = "vault-bind-key";
    select.required = true;
    select.append(new Option("Choose an SSH key", ""));
    for (const key of keys) {
      select.append(new Option(key.label + (key.fingerprint ? ` · ${key.fingerprint}` : ""), key.id));
    }
    // Full names and fingerprints are available for long options on narrow phones.
    const details = el("p", null, "vault-bind-selection");
    select.addEventListener("change", () => {
      const key = keys.find(item => item.id === select.value);
      details.textContent = key ? [key.label, key.fingerprint].filter(Boolean).join(" · ") : "";
    });
    const confirm = input("vault-bind-confirm", "checkbox");
    openDraft(opener, {
      title: "Approve SSH binding",
      description: `Allow this key for ${target.machine} at ${targetIdentity(target)} using the configured host-key pin. For a new Linux host, use Prepare host after approval to authorize the dedicated public key.`,
      action: "Approve SSH binding",
      fields: [
        field("SSH credential", select), details,
        ...(target.host_fingerprint ? [block("dl", "vault-facts", note("Host-key fingerprint", target.host_fingerprint, true))] : []),
        block("label", "vault-confirm", confirm, el("span", "I reviewed this machine and its SSH identity.")),
      ],
      focus: select,
      payload: () => {
        const key = keys.find(entry => entry.id === select.value);
        return key ? {op: "bind_ssh", machine: target.machine, id: key.id, revision: key.revision} : null;
      },
    });
  }

  function openSetup(opener, target, key) {
    const editor = credentialInput(SSH, "vault-setup-key");
    const confirm = input("vault-setup-confirm", "checkbox");
    const packages = el("details");
    packages.append(el("summary", "Stage optional packages"),
      el("p", "Choose packages during initial setup. To retry, select the same packages. Manager downloads pinned archives and grants installation for the selected products only. Manager also observes the selected binary paths except ACP and Computer. Confirm each installation later in Software.", "vault-hint"));
    const choices = new Map();
    for (const [name, version] of target.packages) {
      const box = input("setup-" + name, "checkbox");
      box.required = false;
      choices.set(name, box);
      packages.append(block("label", "vault-confirm", box, el("span", name + " " + version)));
    }
    const docker = el("select");
    docker.id = "setup-docker";
    docker.append(new Option("Off", ""), new Option("Rootless · /run/user/<uid>/docker.sock", "rootless"),
      new Option("System · /run/docker.sock", "system"));
    docker.addEventListener("change", () => { confirm.checked = false; });
    const service = input("setup-workboard-service", "checkbox");
    service.required = false;
    service.disabled = true;
    const workboard = choices.get("workboard");
    workboard?.addEventListener("change", () => {
      service.disabled = !workboard.checked;
      if (service.disabled) service.checked = false;
    });
    packages.addEventListener("change", () => { confirm.checked = false; });
    packages.append(block("label", "vault-confirm", service,
      el("span", "Prepare a Workboard user service (optional)")),
      el("p", "Creates ~/.config/systemd/user/soulsteads-managed-workboard.service and observes the unit and 127.0.0.1:7878. You still need to install Workboard, initialize the board and start the service separately. Manager leaves service controls off.", "vault-hint"));
    openDraft(opener, {
      title: "Prepare SSH host",
      description: "Use an existing non-root login on a Linux host matching this Manager’s architecture. Manager installs its helper under ~/.soulsteads-node and adds the dedicated key to authorized_keys with a forced command. No service is started.",
      action: "Install restricted helper",
      fields: [
        block("dl", "vault-facts",
          note("Machine", target.machine + " · " + targetIdentity(target), true),
          note("Host-key fingerprint", target.host_fingerprint, true),
          note("Dedicated key", key.fingerprint, true),
          note("Access", "Manager " + target.helper_version + " · no service controls", true)),
        packages,
        field("Docker discovery", docker, "Read-only inventory. Choose an engine the SSH account can already access. No container controls are granted."),
        el("p", "Paste the existing login key for this setup only. Use a trusted private connection. Manager does not store the setup key. Keep the dedicated key separate.", "vault-hint"),
        editor.field,
        block("label", "vault-confirm", confirm, el("span", "I verified this host and approve the listed changes.")),
      ],
      focus: editor.control,
      clear: editor.clear,
      payload: error => {
        const secret = checkedSecret(editor, error);
        return secret && confirm.checked ? {op: "prepare_host", machine: target.machine,
          revision: target.revision, credential_revision: key.revision,
          host_fingerprint: target.host_fingerprint, setup_key: secret,
          workboard_service: service.checked, docker: docker.value || null,
          packages: [...choices].filter(([, control]) => control.checked).map(([name]) => name)} : null;
      },
    });
  }

  function openUnbind(opener, target) {
    const identity = targetIdentity(target);
    const machine = identity ? `${target.machine} at ${identity}` : target.machine;
    openDraft(opener, {
      title: "Revoke SSH binding",
      description: `End vault-backed SSH for ${machine}. Active connections end and future vault-backed calls require a new approval.`,
      action: "Revoke SSH binding",
      danger: true,
      payload: () => ({op: "unbind_ssh", machine: target.machine, revision: target.revision}),
    });
  }

  function recordCard(record, boundTargets) {
    const title = el("h3", record.label);
    title.tabIndex = -1;
    title.dataset.vaultFocus = "credential-" + record.id;
    const actions = block("div", "vault-actions");
    if (!record.source) {
      actions.append(button("Rotate", opener => openRotate(opener, record, boundTargets.length),
        "vault-secondary", "rotate-" + record.id));
    } else {
      const controls = providerUi?.recordActions?.(record, boundTargets.length);
      if (controls) {
        controls.dataset.vaultProviderAction = "";
        actions.append(controls);
      }
    }
    if (record.revision && !boundTargets.length && (!record.source || record.source.state === "revoked")) {
      actions.append(button("Delete", opener => openDelete(opener, record), "vault-text-danger", "delete-" + record.id));
    }
    const facts = [];
    if (record.fingerprint) facts.push(note("Key fingerprint", record.fingerprint, true));
    if (record.kind === "api_secret") facts.push(note("Credential ID", record.id, true));
    if (Number.isFinite(record.updated_ms)) facts.push(note("Updated", displayTime.format(record.updated_ms)));
    if (record.source) {
      const provider = snapshot.providers?.find(item => item.id === record.source.provider);
      facts.push(note("Provider", provider?.label || record.source.provider));
      facts.push(note("Source item", "…" + record.source.item_suffix));
      if (Number.isFinite(record.source.refreshed_ms)) facts.push(note("Last refreshed", displayTime.format(record.source.refreshed_ms)));
    }
    if (boundTargets.length) facts.push(note("SSH bindings", boundTargets.map(target => target.machine).join(", ")));
    const card = block("article", "vault-card",
      block("div", "vault-card-title", title, el("span", kindName(record.kind), "vault-chip")),
      block("dl", "vault-facts", ...facts));
    if (record.source?.state === "revoked") card.append(el("p", "Provider import revoked.", "vault-hint"));
    if (record.source?.state === "policy_changed") card.append(el("p", "Provider policy changed. Revoke this import before replacing it.", "vault-hint"));
    if (boundTargets.length) card.append(el("p", "Revoke its SSH bindings before deleting this credential.", "vault-hint"));
    card.append(actions);
    return card;
  }

  function targetCard(target, records, keys) {
    const key = records.get(target.credential_id);
    const bound = Boolean(target.credential_id);
    const identity = targetIdentity(target);
    const state = !identity ? "Target removed" : target.policy_changed ? "Policy changed" : bound ? "Approved" : "Unbound";
    const chip = el("span", state, "vault-chip");
    chip.dataset.state = target.policy_changed ? "warning" : bound ? "approved" : "";
    const row = block("article", "vault-card",
      block("div", "vault-card-title", el("h3", target.machine), chip),
      block("dl", "vault-facts", ...(identity ? [note("SSH identity", identity, true)] : []),
        ...(target.host_fingerprint ? [note("Host-key fingerprint", target.host_fingerprint, true)] : []),
        ...(bound ? [note("Credential", key?.label || "Unavailable")] : [])));
    if (target.policy_changed) {
      row.append(el("p", identity
        ? "Vault-backed SSH is blocked for this approval. Revoke it and review the current identity before approving again."
        : "This machine is no longer configured for vault-backed SSH. Revoke its previous approval.", "vault-hint"));
    }
    if (bound && identity && key && target.helper_version && target.user !== "root" && !target.policy_changed) {
      row.append(button("Prepare host", opener => openSetup(opener, target, key), "vault-primary", "setup-" + target.machine));
    }
    if (bound) {
      row.append(block("div", "vault-actions", button("Revoke binding", opener => openUnbind(opener, target),
        "vault-secondary", "unbind-" + target.machine)));
    } else if (identity && keys.length) {
      row.append(block("div", "vault-actions", button("Review binding", opener => openBind(opener, target, keys),
        "vault-secondary", "bind-" + target.machine)));
    } else {
      row.append(el("p", "Add an SSH private key to review a binding.", "vault-hint"));
    }
    return row;
  }

  function unlocked() {
    const records = new Map(snapshot.records.map(record => [record.id, record]));
    const keys = snapshot.records.filter(record => record.kind === SSH && (!record.source || record.source.state === "active"));
    const bindings = new Map();
    for (const target of snapshot.targets) {
      if (!bindings.has(target.credential_id)) bindings.set(target.credential_id, []);
      bindings.get(target.credential_id).push(target);
    }
    const credentials = block("section", "vault-group",
      block("header", "vault-section-header",
        block("div", "", el("h2", "Credentials"), el("p", "Manage API secrets and SSH private keys stored in this vault.")),
        button("Add credential", openAdd, "vault-primary", "add")),
      snapshot.records.length
        ? block("div", "vault-list", ...snapshot.records.map(record => recordCard(record, bindings.get(record.id) || [])))
        : el("p", "No credentials yet.", "vault-empty"));
    const targets = block("section", "vault-group",
      block("header", "vault-section-header",
        block("div", "", el("h2", "SSH bindings"), el("p", "Approve which key Manager can use for each opted-in machine."))),
      snapshot.targets.length
        ? block("div", "vault-list", ...snapshot.targets.map(target => targetCard(target, records, keys)))
        : el("p", "No machines are configured for vault-backed SSH.", "vault-empty"));
    return block("div", "vault-inventory", credentials, targets);
  }

  function accessForm(setup) {
    const passphrase = input("vault-passphrase", "password");
    clearScreenSecret = () => { passphrase.value = ""; };
    const action = setup ? "Create vault" : "Unlock vault";
    const submit = button(action, null, "vault-primary", "access");
    submit.type = "submit";
    const editor = form("vault-editor");
    editor.append(field("Vault passphrase", passphrase, setup ? "Use 12 to 256 UTF-8 bytes." : null),
      block("div", "vault-actions", submit));
    editor.addEventListener("submit", event => {
      event.preventDefault();
      if (flight) return;
      const value = passphrase.value;
      const length = size.encode(value).length;
      if (length < 12 || length > 256) {
        clearScreenSecret();
        announce("Enter a passphrase between 12 and 256 UTF-8 bytes.", "warning");
        passphrase.focus();
        return;
      }
      send({op: setup ? "initialize" : "unlock", passphrase: value});
    });
    return block("section", "vault-gate",
      el("h2", setup ? "Set up the local vault" : "Unlock the local vault"),
      el("p", setup
        ? "Create a vault for this Manager. Keep the passphrase somewhere safe. Losing it means losing access to stored credentials."
        : "Unlock this tab to manage credentials and use approved vault-backed SSH connections."),
      editor);
  }

  function openLock(opener) {
    openDraft(opener, {
      title: "Lock vault",
      description: "Locking ends vault-backed SSH access and closes active vault-backed connections.",
      action: "Lock vault",
      payload: () => ({op: "lock"}),
    });
  }

  function render() {
    const active = document.activeElement;
    const hadFocus = active instanceof HTMLElement && section.contains(active) && !dialog.contains(active);
    const key = active?.dataset.vaultFocus;
    statusText.textContent = states[status];
    statusBox.dataset.state = status;
    providerHost.hidden = !providerUi || status !== "unlocked";
    if (!providerHost.hidden) providerUi.show(snapshot);
    else providerUi?.leave();
    if (status !== "unlocked") expiry.textContent = "";
    const signature = JSON.stringify([status, snapshot?.records, snapshot?.targets,
      snapshot?.providers?.map(({id, label}) => [id, label])]);
    if (screenKey !== signature) {
      screenKey = signature;
      clearScreenSecret();
      clearScreenSecret = () => {};
      const lock = toolbarActions.querySelector("[data-vault-focus=lock]");
      if (status === "unlocked" && !lock) {
        toolbarActions.append(button("Lock vault", openLock, "vault-secondary", "lock"));
      } else if (status !== "unlocked") lock?.remove();
      if (status === "unlocked") content.replaceChildren(unlocked());
      else if (status === "uninitialized" || status === "locked") content.replaceChildren(accessForm(status === "uninitialized"));
      else if (status === "disabled") content.replaceChildren(block("section", "vault-gate",
        el("h2", "Vault unavailable"), el("p", "This Manager build has local Vault disabled.")));
      else content.replaceChildren();
      if (hadFocus && !active.isConnected) focusKey(key);
    }
    setBusy(Boolean(flight || providerFlight));
  }

  return {
    show() {
      if (visible) return;
      visible = true;
      const stamp = ++epoch;
      status = "loading";
      snapshot = null;
      announce("");
      render();
      if (flight || providerFlight) {
        void (flight || providerFlight).catch(() => {}).then(() => { if (visible && epoch === stamp) refresh(); });
      } else refresh();
    },
    refresh,
    leave() {
      visible = false;
      epoch++;
      clearSecrets();
      providerUi?.leave();
      closeDraft();
      clearInterval(timer);
      status = "loading";
      snapshot = null;
      deadline = 0;
      announce("");
      render();
    },
    clear() {
      identity++;
      this.leave();
      flight = null;
      providerFlight = null;
      providerUi?.clear();
      setBusy(false);
    },
  };
}
