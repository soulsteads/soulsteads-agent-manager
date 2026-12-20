"use strict";

window.ManagerVaultProviders = {create: createVaultProviders};

function createVaultProviders(container, {api, refreshVault, refreshFleet}) {
  const API = "api_secret";
  const SSH = "ssh_private_key";
  const UUID = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/i;
  const SUFFIX = /^[0-9a-f]{8}$/;
  const scope = container.closest("#view-vault") || container.parentElement;
  const encoder = new TextEncoder();

  function node(tag, text, className) {
    const element = document.createElement(tag);
    if (text) element.textContent = text;
    if (className) element.className = className;
    return element;
  }

  function group(tag, className, ...children) {
    const element = node(tag, null, className);
    element.append(...children);
    return element;
  }

  function control(text, onClick, key, className = "vault-secondary") {
    const button = node("button", text, className);
    button.type = "button";
    if (key) button.dataset.vaultFocus = key;
    if (pending) button.setAttribute("aria-disabled", "true");
    if (onClick) button.addEventListener("click", () => {
      if (!busy() && button.getAttribute("aria-disabled") !== "true") onClick(button);
    });
    return button;
  }

  function field(label, input, id) {
    input.id = "vault-provider-" + id;
    input.dataset.providerField = id;
    return group("div", "vault-field", group("label", "", node("span", label, "vault-label"), input));
  }

  function input(type, maxLength) {
    const element = node("input");
    element.type = type;
    element.autocomplete = "off";
    element.autocapitalize = "off";
    element.spellcheck = false;
    element.maxLength = maxLength;
    element.required = true;
    return element;
  }

  function fact(label, value, code = false) {
    return group("div", "vault-provider-fact", node("dt", label),
      group("dd", "", node(code ? "code" : "span", value)));
  }

  function kindName(kind) {
    return kind === SSH ? "SSH private key" : "API secret";
  }

  const title = node("h2", "Provider connections");
  title.id = "vault-provider-heading";
  title.tabIndex = -1;
  const notice = node("p", "", "vault-notice vault-provider-notice");
  notice.setAttribute("role", "status");
  notice.setAttribute("aria-atomic", "true");
  const cards = node("div", null, "vault-provider-list");
  const dialog = node("dialog", null, "vault-dialog vault-provider-dialog");
  dialog.setAttribute("aria-labelledby", "vault-provider-dialog-title");
  dialog.setAttribute("aria-describedby", "vault-provider-dialog-description");
  const section = group("section", "vault-group vault-provider-section",
    group("header", "vault-section-header", group("div", "", title,
      node("p", "Review an exact item from Vaultwarden before saving a sealed copy in the local vault."))),
    notice, cards);
  section.setAttribute("aria-labelledby", title.id);
  container.append(section, dialog);
  container.hidden = true;

  let providers = new Map();
  let records = new Map();
  let reviewId = null;
  let flow = null;
  let pending = null;
  let active = false;
  let timer = 0;
  let cardSignature = "";
  const expired = new Set();

  function busy() {
    return Boolean(pending || scope.querySelector('.vault-content[aria-busy="true"]'));
  }

  function announce(message, warning = false) {
    notice.textContent = message;
    notice.dataset.tone = warning ? "warning" : "";
  }

  function focusKey(key, fallback = title, scroll = false) {
    const target = [...scope.querySelectorAll("[data-vault-focus]")]
      .find(element => element.dataset.vaultFocus === key && element.getClientRects().length);
    (target || fallback)?.focus({preventScroll: !scroll});
  }

  function closeEditor(restore = false) {
    if (!flow) return;
    const key = flow.opener;
    const finishing = pending?.editor === flow;
    flow.clearPrivate?.();
    flow = null;
    if (dialog.open) dialog.close();
    dialog.replaceChildren();
    if (restore && active) {
      if (finishing) announce("The provider request is still in progress.");
      focusKey(key);
    }
  }

  function recover() {
    void Promise.resolve().then(() => refreshVault(null)).catch(() => {
      if (active) announce("Status could not be checked. Try Recheck status again.", true);
    });
  }

  function errorMessage(op, code) {
    if (code === "422") return "Vaultwarden rejected the credentials. Enter both fields again.";
    if (code === "429") return "Vault is busy. Wait a moment before trying again.";
    if (code === "409") return "The review or local credential changed, expired, or was already used. Check the local vault before reviewing again.";
    if (code === "404") return "This exact item is no longer available from the provider. Check its enrollment and the local copy.";
    if (code === "503") return "The provider could not complete the request. Check the connection before trying again.";
    if (code === "403" && op === "connect_provider") {
      return "Manager could not verify the configured provider or account. Ask the owner to check the setup.";
    }
    if (code === "403" && op === "inspect_provider_item") {
      return "Owner policy did not allow the requested item or action. Check the exact UUID and credential type.";
    }
    if (code === "403") return "Owner policy did not allow this action. Check the current record and provider setup.";
    if (code === "400") return "Manager could not accept the item or fields. Check the credential type and try again.";
    return "The outcome could not be confirmed. Check current vault status before trying again.";
  }

  function setBusy() {
    section.setAttribute("aria-busy", String(Boolean(pending)));
    for (const element of scope.querySelectorAll(
      ".vault-provider-actions button, .vault-provider-record-actions button, .vault-provider-dialog button:not([data-provider-dismiss])"
    )) {
      if (pending) element.setAttribute("aria-disabled", "true");
      else element.removeAttribute("aria-disabled");
    }
    const dismiss = dialog.querySelector("[data-provider-dismiss]");
    if (dismiss) {
      dismiss.removeAttribute("aria-disabled");
      dismiss.textContent = pending ? "Close" : dismiss.dataset.providerDismiss;
    }
    for (const field of dialog.querySelectorAll('input[type="password"]')) field.readOnly = Boolean(pending);
  }

  function send(body, {progress, success, complete, fleet = false} = {}) {
    if (!active || pending) return;
    const op = body.op;
    const current = flow;
    const request = {op, provider: body.provider, editor: current};
    pending = request;
    if (current) {
      current.clearPrivate?.();
      current.feedback = progress || "Checking with Vaultwarden…";
      current.warning = false;
      updateFeedback();
    } else {
      announce(progress || "Checking with Vaultwarden…");
    }
    setBusy();

    let response;
    try {
      response = api(body);
    } catch (error) {
      response = Promise.reject(error);
    }
    body = null;

    void Promise.resolve(response).then(next => {
      if (pending !== request || !active) return;
      if (next?.status !== "unlocked") throw new Error(next?.status === "locked" ? "423" : "");
      if (current === flow) success?.(next);
      const opener = complete && current === flow ? current?.opener : null;
      if (opener) closeEditor();
      refreshVault(next);
      if (complete) announce(complete);
      else if (current && current !== flow) announce("");
      if (op === "connect_provider" && opener) focusKey("provider-inspect-" + request.provider);
      else if (op === "revoke_provider_import" && opener) focusKey("credential-" + current.record.id);
      else if (opener) focusKey(opener);
      if (fleet) void Promise.resolve().then(refreshFleet).catch(() => {});
    }).catch(error => {
      if (pending !== request || !active) return;
      const code = error?.message;
      if (code === "401" || code === "423") {
        leave();
        recover();
        return;
      }
      const recheck = !["403", "422", "429"].includes(code) || op.startsWith("approve_provider_");
      if (current && current === flow) {
        current.clearPrivate?.();
        const previousReview = current.review;
        if (recheck || op.startsWith("approve_provider_")) current.review = null;
        current.needsRecheck = recheck && !["400", "404", "409", "503"].includes(code);
        current.revoked = Boolean(error.providerRevoked);
        if (current.revoked) current.opener = "credential-" + error.providerRevoked;
        current.feedback = error.providerRevoked
          ? "This exact item is no longer available from the provider. Its local copy and any SSH bindings were revoked."
          : errorMessage(op, code);
        current.warning = true;
        if (current.revoked || current.needsRecheck || (previousReview && !current.review)) renderEditor("title");
        else updateFeedback();
      } else {
        announce(error.providerRevoked ? "The unavailable provider item and any SSH bindings were revoked." : errorMessage(op, code), true);
      }
      if (recheck) {
        return Promise.resolve(refreshVault(null)).catch(() => {}).finally(() => {
          if (pending === request && current && flow === current && current.needsRecheck) {
            current.feedback = "Check the local vault for the result before submitting a new request.";
            updateFeedback();
          }
        });
      }
    }).finally(() => {
      if (pending !== request) return;
      pending = null;
      setBusy();
    });
  }

  function providerState(provider) {
    if (provider.state === "connected" && performance.now() >= provider.deadline) {
      expired.add(provider.id);
      return "expired";
    }
    if (provider.state === "disconnected" && expired.has(provider.id)) return "expired";
    return provider.state;
  }

  function paintCards() {
    const visible = [...providers.values()].map(provider => [provider, providerState(provider)]);
    const signature = JSON.stringify(visible.map(([{id, label, origin}, state]) => [id, label, origin, state]));
    if (signature !== cardSignature) {
      const focused = cards.contains(document.activeElement) ? document.activeElement.dataset.vaultFocus : null;
      cardSignature = signature;
      cards.replaceChildren(...(visible.length ? visible.map(([provider, state]) => providerCard(provider, state))
        : [group("div", "vault-empty vault-provider-empty",
          node("strong", "No Vaultwarden server configured"),
          node("p", "An owner can enroll a self-hosted Vaultwarden server in the Manager configuration.",
            "vault-hint"))]));
      if (focused) focusKey(focused);
    }
    for (const time of cards.querySelectorAll("[data-provider-time]")) {
      const provider = providers.get(time.dataset.providerTime);
      const remaining = Math.max(0, Math.ceil((provider.deadline - performance.now()) / 1000));
      time.textContent = remaining < 60 ? "Ends in less than a minute" : `Ends in ${Math.ceil(remaining / 60)} min`;
    }
  }

  function providerCard(provider, state) {
    const status = {
      connected: "Connected",
      disconnected: "Disconnected",
      expired: "Connection expired",
      unavailable: "Unavailable",
    };
    const chip = node("span", status[state], "vault-chip");
    if (state === "connected") chip.dataset.state = "approved";
    if (state === "unavailable" || state === "expired") chip.dataset.state = "warning";
    const time = node("span", null, "vault-provider-time");
    if (state === "connected") time.dataset.providerTime = provider.id;
    const buttons = group("div", "vault-actions vault-provider-actions");
    if (state === "connected") {
      buttons.append(control("Inspect item", opener => openEditor("import", opener, provider.id),
        "provider-inspect-" + provider.id, "vault-primary"),
      control("Disconnect", () => send({op: "disconnect_provider", provider: provider.id}, {
        progress: "Disconnecting Vaultwarden…",
        complete: "Provider disconnected. Imported copies remain in the local vault.",
      }), "provider-disconnect-" + provider.id));
    } else if (state === "unavailable") {
      buttons.append(control("Recheck connection", () => recover(), "provider-recheck-" + provider.id));
    } else {
      buttons.append(control("Review connection", opener => openEditor("connect", opener, provider.id),
        "provider-connect-" + provider.id, "vault-primary"));
    }
    return group("article", "vault-card vault-provider-card",
      group("div", "vault-card-title",
        group("div", "vault-provider-card-heading", node("h3", provider.label),
          node("code", provider.origin, "vault-provider-origin")),
        group("div", "vault-provider-status", chip, time)),
      state === "unavailable"
        ? node("p", "Manager cannot verify this provider setup. Ask the owner to check it, then recheck the connection.", "vault-hint")
        : node("p", "Provider changes reach local copies after an approved refresh.", "vault-hint"),
      buttons);
  }

  function openEditor(action, opener, provider, record, bound = false) {
    if (!active || flow) return;
    announce("");
    flow = {
      action, opener: opener.dataset.vaultFocus, provider, record, bound,
      itemId: "", kind: API, label: "", review: null, feedback: "", warning: false, needsRecheck: false,
    };
    renderEditor("title");
  }

  function updateFeedback() {
    const feedback = dialog.querySelector(".vault-provider-feedback");
    if (!feedback || !flow) return;
    feedback.textContent = flow.feedback;
    feedback.dataset.tone = flow.warning ? "warning" : "";
  }

  function showItemReview(next, draft) {
    const review = next.review;
    const suffix = draft.record?.source.item_suffix || draft.itemId.slice(-8).toLowerCase();
    const kind = draft.record?.kind || draft.kind;
    if (!review || !UUID.test(review.id) || review.operation !== draft.action || review.provider !== draft.provider
        || review.item_suffix !== suffix || review.kind !== kind || !Number.isFinite(review.expires_in_seconds)
        || (kind === SSH && !/^SHA256:[A-Za-z0-9+/]{43}=?$/.test(review.fingerprint))) {
      throw new Error("");
    }
    draft.review = {
      id: review.id,
      fingerprint: kind === SSH ? review.fingerprint : null,
      deadline: performance.now() + review.expires_in_seconds * 1000,
    };
    draft.feedback = "";
    draft.warning = false;
    renderEditor("title");
  }

  function inspect(draft) {
    const imported = draft.record;
    if (imported) {
      send({op: "inspect_provider_refresh", id: imported.id, revision: imported.revision},
        {success: next => showItemReview(next, draft)});
    } else {
      const itemId = draft.itemId.trim().toLowerCase();
      if (!UUID.test(itemId) || itemId === "00000000-0000-0000-0000-000000000000") {
        draft.feedback = "Enter the full item UUID as shown in Vaultwarden.";
        draft.warning = true;
        updateFeedback();
        dialog.querySelector("[data-provider-field=item]").focus();
        return;
      }
      draft.itemId = itemId;
      send({op: "inspect_provider_item", provider: draft.provider, item_id: itemId, kind: draft.kind},
        {success: next => showItemReview(next, draft)});
    }
  }

  function approve(draft) {
    if (!draft.review || performance.now() >= draft.review.deadline) {
      tick();
      return;
    }
    const id = draft.review.id;
    if (draft.action === "refresh") {
      send({op: "approve_provider_refresh", review: id}, {
        progress: "Verifying and refreshing the local copy…", complete: "Local copy refreshed.", fleet: true,
      });
      return;
    }
    const label = draft.label.trim();
    if (!label || [...label].length > 80 || /\p{Cc}/u.test(label)) {
      draft.feedback = "Enter a credential name of 1 to 80 characters.";
      draft.warning = true;
      updateFeedback();
      dialog.querySelector("[data-provider-field=label]").focus();
      return;
    }
    send({op: "approve_provider_import", review: id, label}, {
      progress: "Verifying and sealing the local copy…", complete: "Credential imported into the local vault.",
    });
  }

  function checkOutcome(draft) {
    const matching = [...records.values()].filter(record =>
      record.source.provider === draft.provider && record.source.item_suffix === draft.itemId.slice(-8)
      && record.kind === draft.kind && record.label === draft.label.trim());
    const imported = draft.record || (matching.length === 1 ? matching[0] : null);
    closeEditor();
    if (imported) focusKey("credential-" + imported.id, title, true);
    else if (draft.action === "connect") focusKey(draft.opener, title, true);
    else focusKey("recheck", title, true);
  }

  function renderEditor(focus = "") {
    const draft = flow;
    if (!draft) return;
    const provider = providers.get(draft.provider);
    const state = provider && providerState(provider);
    draft.stamp = editorStamp(draft, provider, state);
    const imported = draft.record;
    const kind = imported?.kind || draft.kind;
    const suffix = imported?.source.item_suffix || (draft.review || draft.warning ? draft.itemId.slice(-8) : "");
    const currentRecord = imported && records.get(imported.id);
    const sameRecord = !imported || (currentRecord?.revision === imported.revision
      && currentRecord.source.state === imported.source.state);
    let heading;
    let description;
    let action;
    let submit;
    const fields = [];
    const facts = [fact("Provider", provider?.label || imported?.source.provider || "Unavailable")];
    if (provider) facts.push(fact("Server", provider.origin, true));

    draft.clearPrivate?.();
    draft.clearPrivate = null;
    if (draft.revoked) {
      heading = "Local import revoked";
      description = "Close this review to see the credential and its current use in the local vault.";
    } else if (draft.needsRecheck) {
      heading = {
        "connect": "Check connection status",
        "import": "Check import outcome",
        "refresh": "Check refresh outcome",
        "revoke": "Check revocation outcome",
      }[draft.action];
      description = "Review the current details before trying this action again.";
      action = draft.action === "connect" ? "Check connection" : "Check local vault";
      submit = () => checkOutcome(draft);
      if (!imported && draft.label) facts.push(fact("Local credential", draft.label.trim()));
    } else if (draft.action === "connect") {
      heading = "Connect to Vaultwarden";
      description = "Review this server before entering the client secret and master password for the owner-enrolled account.";
      if (["disconnected", "expired"].includes(state)) {
        const secret = input("password", 1024);
        const password = input("password", 1024);
        fields.push(field("Personal API client secret", secret, "secret"),
          field("Vaultwarden master password", password, "password"));
        draft.clearPrivate = () => { secret.value = ""; password.value = ""; };
        action = "Connect";
        submit = () => {
          const clientSecret = secret.value;
          const passphrase = password.value;
          draft.clearPrivate();
          if (!clientSecret || !passphrase || encoder.encode(clientSecret).length > 1024
              || encoder.encode(passphrase).length > 1024) {
            draft.feedback = "Enter both provider credentials.";
            draft.warning = true;
            updateFeedback();
            secret.focus();
            return;
          }
          send({op: "connect_provider", provider: draft.provider, client_secret: clientSecret, passphrase},
            {progress: "Connecting to Vaultwarden…", complete: "Vaultwarden connected for this tab."});
        };
      } else {
        description = state === "connected" ? "This provider is already connected." : "Manager cannot verify this provider setup.";
      }
    } else if (draft.action === "revoke") {
      heading = "Revoke local import";
      description = sameRecord
        ? "Remove the sealed copy from use and end its active connections and SSH bindings. The item stays in Vaultwarden."
        : "This credential changed. Close this review and check its current record before revoking.";
      if (sameRecord) {
        action = "Revoke import";
        submit = () => send({op: "revoke_provider_import", id: imported.id, revision: imported.revision},
          {progress: "Revoking local import…", complete: "Local import revoked.", fleet: true});
      }
    } else {
      heading = draft.action === "refresh" ? "Refresh from provider" : draft.review ? "Review credential import" : "Inspect an item";
      if (!sameRecord) {
        description = "This credential changed. Close this review and check its current record before refreshing.";
      } else if (draft.review) {
        description = imported
          ? draft.bound
            ? "Approve to replace the sealed copy and end active SSH connections. Authorize the new public key on the bound machines first."
            : "Approve to replace the local sealed copy with the reviewed value."
          : kind === SSH
            ? "Approve to save a sealed copy. SSH use requires a separate machine binding."
            : "Approve to save a sealed copy in the local vault.";
        if (!imported) {
          const name = input("text", 160);
          name.value = draft.label;
          name.addEventListener("input", () => { draft.label = name.value; });
          fields.push(field("Credential name", name, "label"));
        }
        action = imported ? "Approve refresh" : "Approve import";
        submit = () => approve(draft);
      } else if (state !== "connected") {
        description = "Connect to this provider before inspecting the item. The local copy keeps its last reviewed state.";
        if (provider) {
          action = "Go to connection";
          submit = () => {
            closeEditor();
            focusKey("provider-connect-" + provider.id, title, true);
          };
        }
      } else if (imported) {
        description = "Inspect the latest value from Vaultwarden. A successful review is required to replace the local copy.";
        action = "Inspect latest item";
        submit = () => inspect(draft);
      } else {
        description = "Enter the full UUID and type of an item enrolled by the owner.";
        const item = input("text", 48);
        item.value = draft.itemId;
        item.addEventListener("input", () => { draft.itemId = item.value; });
        const type = node("select");
        type.append(new Option("API secret (Login password)", API), new Option("SSH private key (SSH key item)", SSH));
        type.value = draft.kind;
        type.addEventListener("change", () => { draft.kind = type.value; });
        fields.push(field("Item UUID", item, "item"), field("Credential type", type, "type"));
        action = "Inspect item";
        submit = () => inspect(draft);
      }
    }

    if (imported) facts.push(fact("Local credential", imported.label), fact("Credential type", kindName(kind)));
    else if (draft.review || (draft.needsRecheck && draft.action === "import")) facts.push(fact("Credential type", kindName(kind)));
    if (suffix && SUFFIX.test(suffix.toLowerCase())) facts.push(fact("Item UUID ending", suffix.toLowerCase(), true));
    if (draft.review?.fingerprint) facts.push(fact("Public key fingerprint", draft.review.fingerprint, true));

    const editorTitle = node("h2", heading);
    editorTitle.id = "vault-provider-dialog-title";
    editorTitle.tabIndex = -1;
    const editorDescription = node("p", description);
    editorDescription.id = "vault-provider-dialog-description";
    const feedback = node("p", "", "vault-provider-feedback");
    feedback.setAttribute("role", "status");
    feedback.setAttribute("aria-atomic", "true");
    const lifetime = node("p", null, "vault-provider-review-time");
    const cancel = control(action ? "Cancel" : "Close", null);
    cancel.dataset.providerDismiss = action ? "Cancel" : "Close";
    cancel.addEventListener("click", () => closeEditor(true));
    const actions = group("div", "vault-actions vault-dialog-actions", cancel);
    if (action) {
      const primary = control(action, null, null, draft.action === "revoke" ? "vault-danger" : "vault-primary");
      primary.type = "submit";
      actions.append(primary);
    }
    const editor = group("form", "vault-editor", group("dl", "vault-provider-facts", ...facts),
      ...fields, lifetime, feedback, actions);
    editor.autocomplete = "off";
    editor.noValidate = true;
    editor.addEventListener("submit", event => {
      event.preventDefault();
      if (!busy() && flow === draft) submit?.();
    });
    dialog.replaceChildren(editorTitle, editorDescription, editor);
    if (!dialog.open) dialog.showModal();
    if (focus === "title") editorTitle.focus({preventScroll: true});
    else if (focus) (editor.querySelector(`[data-provider-field="${focus}"]`) || editorTitle).focus({preventScroll: true});
    updateFeedback();
    updateReviewClock();
    setBusy();
  }

  dialog.addEventListener("cancel", event => {
    event.preventDefault();
    closeEditor(true);
  });

  function updateReviewClock() {
    const time = dialog.querySelector(".vault-provider-review-time");
    if (flow?.review && time) {
      const seconds = Math.max(0, Math.ceil((flow.review.deadline - performance.now()) / 1000));
      time.textContent = `Review expires in ${seconds}s`;
    }
  }

  function editorStamp(draft, provider, state) {
    const source = draft.record && records.get(draft.record.id);
    return JSON.stringify([provider?.label, provider?.origin, state, source?.revision, source?.source.state]);
  }

  function syncEditor() {
    if (!flow) return;
    if (pending?.editor === flow && ["approve_provider_import", "approve_provider_refresh", "revoke_provider_import"].includes(pending.op)) {
      return;
    }
    const provider = providers.get(flow.provider);
    const state = provider && providerState(provider);
    const expected = flow.record && records.get(flow.record.id);
    const stamp = editorStamp(flow, provider, state);
    const changed = flow.stamp !== stamp;
    flow.stamp = stamp;
    if (flow.review && (reviewId !== flow.review.id || state !== "connected"
        || performance.now() >= flow.review.deadline || (flow.record && (expected?.revision !== flow.record.revision
          || expected.source.state !== flow.record.source.state)))) {
      flow.review = null;
      flow.feedback = "This review ended. Check the item's current state before approving a new review.";
      flow.warning = true;
      renderEditor(document.activeElement?.dataset.providerField || "title");
    } else if (changed && dialog.open) {
      renderEditor(document.activeElement?.dataset.providerField || "title");
    }
  }

  function tick() {
    if (!active) return;
    paintCards();
    syncEditor();
    updateReviewClock();
  }

  function show(snapshot) {
    if (snapshot?.status !== "unlocked") {
      leave();
      return;
    }
    const now = performance.now();
    const nextProviders = new Map();
    for (const provider of snapshot.providers || []) {
      if (provider.kind && provider.kind !== "vaultwarden") continue;
      let origin;
      try { origin = new URL(provider.origin); } catch { continue; }
      if (origin.protocol !== "https:" || origin.origin !== provider.origin) continue;
      if (typeof provider.id !== "string" || typeof provider.label !== "string") continue;
      const remaining = provider.expires_in_seconds;
      const state = provider.state === "connected" && Number.isFinite(remaining) ? "connected"
        : ["disconnected", "unavailable"].includes(provider.state) ? provider.state : "unavailable";
      const previous = providers.get(provider.id);
      const reconnecting = pending?.op === "connect_provider" && pending.provider === provider.id && state === "connected";
      const disconnecting = pending?.op === "disconnect_provider" && pending.provider === provider.id && state === "disconnected";
      if (reconnecting || disconnecting || (state === "connected" && previous?.state !== "connected")) expired.delete(provider.id);
      const deadline = now + remaining * 1000;
      nextProviders.set(provider.id, {id: provider.id, label: provider.label, origin: origin.origin, state,
        deadline: !reconnecting && previous?.state === "connected" && state === "connected"
          ? Math.min(previous.deadline, deadline) : deadline});
    }
    providers = nextProviders;
    records = new Map(snapshot.records.filter(record => record.source).map(record => [record.id, record]));
    reviewId = snapshot.review?.id || null;
    flow?.clearPrivate?.();
    active = true;
    container.hidden = false;
    if (!timer) timer = setInterval(tick, 1000);
    tick();
  }

  function leave() {
    active = false;
    container.hidden = true;
    closeEditor();
    clearInterval(timer);
    timer = 0;
    pending = null;
    providers.clear();
    records.clear();
    expired.clear();
    reviewId = null;
    announce("");
    cards.replaceChildren();
    cardSignature = "";
    setBusy();
  }

  function recordActions(record, bound) {
    if (!record.source || record.source.state === "revoked") return null;
    const actions = node("div", null, "vault-actions vault-provider-record-actions");
    if (record.source.state === "active") {
      actions.append(control("Refresh from provider", opener =>
        openEditor("refresh", opener, record.source.provider, record, Boolean(bound)),
        "provider-refresh-" + record.id));
    }
    actions.append(control("Revoke import", opener =>
      openEditor("revoke", opener, record.source.provider, record),
      "provider-revoke-" + record.id, "vault-text-danger"));
    return actions;
  }

  return {show, leave, clear: leave, recordActions};
}
