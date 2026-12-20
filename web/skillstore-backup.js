"use strict";

window.ManagerSkillstoreBackup = (() => {
  const limit = 32;
  const previewLimit = 128;
  const id = /^[a-z0-9][a-z0-9_.-]{0,63}$/i;
  const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
  const candidate = /^[0-9a-f]{64}$/;
  const digest = /^sha256:[0-9a-f]{64}$/;
  const skill = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
  const pathPart = /^[a-z0-9][a-z0-9_.+-]{0,63}$/i;
  const number = new Intl.NumberFormat();
  const owns = (object, key) => Object.prototype.hasOwnProperty.call(object, key);
  const matches = (pattern, value) => typeof value === "string" && pattern.test(value);
  const count = (value) => Number.isSafeInteger(value) && value >= 0;
  const previewStatus = {
    eligible: ["Eligible", "good"],
    invalid_skill: ["Invalid skill", "bad", "The directory could not be validated as a skill package."],
    unsupported_entry: ["Unsupported entry", "warn", "This entry cannot be included in a backup."],
    duplicate_name: ["Duplicate name", "bad", "More than one directory declares this skill name."],
    already_backed_up: ["Already backed up", "good", "This exact package already has initial coverage."],
    conflict: ["Conflict", "bad", "A different initial package already exists for this name."],
    unconfirmed: ["Unconfirmed", "warn", "Skillstore could not verify this skill’s initial state."],
  };
  const itemStatus = {
    pending: ["Pending", "warn", "Manager is waiting for a result."],
    saved: ["Backed up", "good", "Skillstore saved the initial private revision."],
    already_backed_up: previewStatus.already_backed_up,
    confirmed: ["Verified by readback", "good", "Skillstore confirmed the exact initial package."],
    conflict: previewStatus.conflict,
    source_changed: ["Source changed", "warn", "The source differed from the package you reviewed."],
    invalid_skill: previewStatus.invalid_skill,
    duplicate_name: previewStatus.duplicate_name,
    unconfirmed: ["Unconfirmed", "warn", "The initial save has not been verified."],
    refused: ["Refused", "bad", "Manager declined this item."],
  };
  const receiptStatus = {
    pending: "Backup requested. Refresh the receipt for the latest result.",
    complete: "Each skill has a final outcome.",
    unconfirmed: "Some results are unconfirmed. Check Skillstore before reviewing the same selection again.",
    refused: "The backup was refused. Review the outcome for each skill.",
    superseded: "A later backup replaced this ticket’s retry. The original intent and verified absence remain here.",
  };

  function el(tag, text, className) {
    const node = document.createElement(tag);
    if (text != null) node.textContent = text;
    if (className) node.className = className;
    return node;
  }

  function button(label, action, primary = false) {
    const node = el("button", label, primary ? "primary" : "");
    node.type = "button";
    node.addEventListener("click", () => {
      if (node.getAttribute("aria-disabled") !== "true") action();
    });
    return node;
  }

  function heading(tag, title) {
    const node = el(tag, title);
    node.tabIndex = -1;
    return node;
  }

  function group(className, ...children) {
    const node = el("div", null, className);
    node.append(...children);
    return node;
  }

  function scopeFacts(scope, destination) {
    const node = el("dl", null, "skillstore-backup-facts");
    for (const [key, value] of [
      ["Machine", scope.node], ["Connection", {local: "Local machine", ssh: "Attached via SSH"}[scope.transport]],
      ["Hermes root", scope.root], ["Discovered profile", scope.profile], ["Private destination", destination],
    ]) {
      if (value) node.append(group("", el("dt", key), el("dd", value)));
    }
    return node;
  }

  function relativePath(value) {
    return typeof value === "string" && value.length <= 192 &&
      value.split("/").every((part) => matches(pathPart, part)) ? value : null;
  }

  function parseItem(row, statuses, preview) {
    if (!row || !matches(candidate, row.candidate_id) || !owns(statuses, row.status)) throw new Error();
    const item = {
      id: row.candidate_id,
      name: matches(skill, row.name) && row.name.length <= 64 ? row.name : null,
      status: row.status,
      digest: matches(digest, row.digest) ? row.digest : null,
      initial: count(row.initial_revision) ? row.initial_revision : null,
      head: count(row.head_revision) ? row.head_revision : null,
      supersededBy: matches(uuid, row.superseded_by) ? row.superseded_by : null,
    };
    if (preview) {
      item.path = relativePath(row.relative_path);
      item.files = count(row.file_count) ? row.file_count : null;
      item.bytes = count(row.total_bytes) ? row.total_bytes : null;
    }
    if ((!preview || item.status === "eligible") && (!item.name || !item.digest)) throw new Error();
    return item;
  }

  function parseItems(rows, statuses, preview) {
    if (!Array.isArray(rows) || rows.length > (preview ? previewLimit : limit) ||
        (!preview && !rows.length)) throw new Error();
    const items = rows.map((row) => parseItem(row, statuses, preview));
    if (new Set(items.map((item) => item.id)).size !== items.length) throw new Error();
    return items;
  }

  function rowContent(item, statuses) {
    const [label, tone, description] = item.supersededBy
      ? ["Superseded", "warn", "Skillstore found no initial revision. A later backup replaced this skill’s retry."]
      : statuses[item.status];
    const node = group("skillstore-backup-item",
      group("skillstore-backup-item-head", el("strong", item.name || item.path || "Unnamed entry"),
        el("span", label, "badge " + tone)));
    if (item.path && item.path !== item.name) node.append(el("code", item.path, "skillstore-backup-path"));
    if (count(item.files) && count(item.bytes)) {
      node.append(el("small", `${number.format(item.files)} ${item.files === 1 ? "file" : "files"} · ${number.format(item.bytes)} bytes`));
    }
    if (description) node.append(el("p", description));
    if (item.supersededBy) {
      const successor = el("p", "Replacement ticket ");
      successor.append(el("code", item.supersededBy));
      node.append(successor);
    }
    if (item.initial > 0 || item.head > 0) {
      const revisions = [];
      if (item.initial > 0) revisions.push(`Initial revision ${number.format(item.initial)}`);
      if (item.head > 0) revisions.push(`Head revision ${number.format(item.head)}`);
      node.append(el("small", revisions.join(" · ")));
    }
    if (item.digest) {
      const details = el("details");
      details.append(el("summary", "Package digest"), el("code", item.digest));
      node.append(details);
    }
    return node;
  }

  function failure(error, phase) {
    if (error.vaultBlocked) return "SSH authorization is unavailable. Unlock Vault and reopen this exact selection.";
    switch (error.message) {
      case "401":
      case "403":
      case "423": return "Authorization is unavailable. Reopen this view after restoring access.";
      case "404": return phase === "receipt"
        ? "This receipt is unavailable. Keep the ticket and refresh the receipt before taking another backup action."
        : "This exact profile or destination is unavailable. Check its current enrollment in Agent inventory.";
      case "409": return "The approved scope has changed or this action is already active. Check the current review or receipt.";
      case "429": return "The machine is busy. Try this check again shortly.";
      case "503": return "Backup capability is unavailable. Ask the machine owner to verify the approved helper, connector and private Skillstore registry.";
      default: return "Manager could not complete this check. Verify the machine connection and try the check again.";
    }
  }

  function create(container, { api, onClose, onActivity }) {
    let active = null;
    let dialog = null;
    let ui = null;
    const current = (view) => active === view;
    const base = ({ node, root, profile }) => "skillstore-backup/" +
      [node, root, profile].map(encodeURIComponent).join("/");
    const destinationRoute = (view) => view.base + "/" + encodeURIComponent(view.destination);
    const receiptRoute = (view) => destinationRoute(view) + "/receipts/" + encodeURIComponent(view.ticket);

    function reset() {
      active = null;
      if (dialog?.open) dialog.close();
      dialog = null;
      container.replaceChildren();
      ui = null;
    }

    function makeShell(view) {
      container.classList.add("skillstore-backup");
      const title = heading("h2", view?.ticket ? "Skillstore backup receipt" : "Back up skills to Skillstore");
      const back = button("Back", () => { reset(); onClose(); });
      const scope = el("div");
      const controls = el("div");
      const status = el("p", null, "skillstore-backup-status");
      status.setAttribute("role", "status");
      status.setAttribute("aria-atomic", "true");
      const body = el("div");
      container.append(group("skillstore-backup-header", title, back), scope, controls, status, body);
      ui = { title, scope, controls, status, body };
      if (view) scope.append(scopeFacts(view, view.ticket && view.destination));
      title.focus();
    }

    function say(message, warning = false) {
      ui.status.textContent = message;
      ui.status.classList.toggle("warning", warning);
    }

    async function loadDestinations(view) {
      ui.controls.replaceChildren();
      ui.body.replaceChildren();
      say("Checking owner-approved backup destinations…");
      try {
        const data = await api(view.base);
        if (!current(view)) return;
        if (!Array.isArray(data?.destinations) || data.destinations.some((entry) => !matches(id, entry?.id))) throw new Error();
        const ids = data.destinations.map((entry) => entry.id);
        if (new Set(ids).size !== ids.length) throw new Error();
        if (!ids.length) {
          say("This profile has no approved backup destination. Ask the machine owner to enroll this exact Hermes profile for private Skillstore backups.");
          return;
        }
        if (!ids.includes(view.destination)) view.destination = ids.length === 1 ? ids[0] : "";
        showDestination(view, ids);
        if (view.refused) {
          say(refused, true);
        } else {
          say(ids.length === 1 ? "Preview the skills for this approved destination." : "Choose an approved destination to preview its skills.");
        }
      } catch (error) {
        if (!current(view)) return;
        say(view.refused ? refused + " " + failure(error, "destination") : failure(error, "destination"), true);
        ui.controls.append(button("Check approved destinations", () => void loadDestinations(view)));
      }
    }

    function showDestination(view, ids) {
      const select = el("select");
      select.append(new Option("Choose a destination", ""));
      for (const value of ids) select.append(new Option(value, value));
      select.value = view.destination;
      const field = el("label", null, "skillstore-backup-field");
      field.append(el("span", "Private destination"), select);
      const preview = button("Preview skills", () => void loadPreview(view), true);
      preview.disabled = !view.destination;
      select.addEventListener("change", () => {
        view.destination = select.value;
        view.request += 1;
        view.review = null;
        preview.disabled = !view.destination;
        preview.classList.add("primary");
        if (dialog?.open) dialog.close();
        ui.body.replaceChildren();
        say("Preview the skills for the selected destination.");
      });
      ui.controls.replaceChildren(group("skillstore-backup-controls", field, preview));
      view.previewButton = preview;
    }

    async function loadPreview(view, reapproval = false) {
      const request = ++view.request;
      const route = reapproval ? receiptRoute(view) + "/review" : destinationRoute(view) + "/preview";
      view.review = null;
      if (reapproval) ui.body.replaceChildren();
      else {
        view.previewButton.disabled = true;
        ui.body.replaceChildren();
      }
      say(reapproval ? "Checking the exact unresolved selection…" : "Checking the source and private destination…");
      let preview;
      try {
        const data = await api(route, reapproval ? {} : undefined);
        if (!current(view) || request !== view.request) return;
        if (!matches(uuid, data?.review)) throw new Error();
        preview = { id: data.review, items: parseItems(data.items, previewStatus, true), reapproval };
        if (reapproval) {
          const frozen = new Map(view.receipt.items.filter((item) => item.status === "unconfirmed" && !item.supersededBy)
            .map((item) => [item.id, item]));
          if (!preview.items.length || preview.items.length > limit || preview.items.some((item) => {
            const previous = frozen.get(item.id);
            return item.status !== "eligible" || previous?.name !== item.name || previous.digest !== item.digest;
          })) throw new Error();
        }
      } catch (error) {
        if (!current(view) || request !== view.request) return;
        if (reapproval) renderReceipt(view);
        else view.previewButton.disabled = false;
        const message = reapproval && error.message === "409"
          ? "This exact selection can no longer be reviewed on this ticket. If only a skill changed after its absence was verified, return to Hermes and preview the current package for a separate backup."
          : failure(error, reapproval ? "receipt" : "preview");
        say(message, true);
        return;
      }
      if (!reapproval) {
        view.previewButton.disabled = false;
        view.previewButton.classList.remove("primary");
      }
      view.review = preview;
      renderPreview(view, preview);
    }

    function renderPreview(view, preview) {
      const eligible = preview.items.filter((item) => item.status === "eligible");
      const selected = new Set(preview.reapproval ? eligible.map((item) => item.id) : []);
      const headingNode = heading("h3", preview.reapproval ? "Same selection review" : "Skill preview");
      const review = button("Review private backup", () => confirmSelection(view, preview, [...selected]), true);
      const all = button("Select all eligible", () => {
        for (const item of eligible) selected.add(item.id);
        updateSelection();
        focusIfDisabled(all, clear);
      });
      const clear = button("Clear selection", () => {
        selected.clear();
        updateSelection();
        focusIfDisabled(clear, all.disabled ? checks[0]?.input : all);
      });
      function focusIfDisabled(control, target) {
        if (control.disabled && document.activeElement !== target) target?.focus();
      }
      const selectionText = el("p", null, "skillstore-backup-count");
      selectionText.setAttribute("role", "status");
      selectionText.setAttribute("aria-atomic", "true");
      const selectionBar = group("skillstore-backup-selection", selectionText);
      if (eligible.length && !preview.reapproval) selectionBar.append(group("skillstore-backup-actions", all, clear));
      if (eligible.length) selectionBar.append(review);
      if (eligible.length > limit) selectionBar.append(el("p", "Choose up to 32 eligible skills for this backup."));
      const list = el("ul", null, "skillstore-backup-list");
      list.setAttribute("aria-label", "Discovered skills");
      const checks = [];
      for (const item of preview.items) {
        const row = el("li", null, "skillstore-backup-skill");
        row.append(rowContent(item, previewStatus));
        if (item.status === "eligible" && !preview.reapproval) {
          const check = el("input");
          check.type = "checkbox";
          check.setAttribute("aria-label", "Select " + item.name);
          check.addEventListener("change", () => {
            if (check.checked && selected.size < limit) selected.add(item.id);
            else selected.delete(item.id);
            updateSelection();
          });
          const label = el("label", null, "skillstore-backup-pick");
          label.append(check);
          row.prepend(label);
          checks.push({ input: check, item });
        }
        list.append(row);
      }

      function updateSelection() {
        for (const { input, item } of checks) {
          input.checked = selected.has(item.id);
          input.closest("li").classList.toggle("is-selected", input.checked);
          input.disabled = !input.checked && selected.size >= limit;
        }
        selectionText.textContent = `${selected.size} of ${number.format(eligible.length)} eligible selected`;
        review.disabled = !selected.size;
        all.disabled = !eligible.length || eligible.length > limit || selected.size === eligible.length;
        clear.disabled = !selected.size;
      }

      updateSelection();
      ui.body.replaceChildren(headingNode);
      if (preview.reapproval) {
        ui.body.append(el("p", "Review the unchanged packages that still need an initial save."),
          button("Return to receipt", () => { view.review = null; renderReceipt(view, true); }));
      }
      if (preview.items.length) ui.body.append(selectionBar, list);
      else ui.body.append(el("p", "No skills were found in this Hermes profile."));
      say(preview.reapproval ? "Fresh review is ready." : "Preview loaded. Select the skills to back up.");
      if (!eligible.length) say("No skills in this preview are eligible for a new backup.");
      headingNode.focus();
    }

    function confirmSelection(view, preview, selected) {
      if (!current(view) || view.review !== preview || !selected.length || selected.length > limit || dialog?.open) return;
      // Preserve preview order in the immutable request and its resulting receipt.
      const picked = preview.items.filter((item) => selected.includes(item.id));
      const titleId = "skillstore-backup-confirm-heading";
      dialog = el("dialog", null, "skillstore-backup-dialog");
      dialog.setAttribute("aria-labelledby", titleId);
      dialog.setAttribute("aria-describedby", "skillstore-backup-confirm-impact");
      const title = el("h2", "Confirm private backup");
      title.id = titleId;
      const impact = el("p", `Save ${picked.length} private initial ${picked.length === 1 ? "revision" : "revisions"} to Skillstore.`);
      impact.id = "skillstore-backup-confirm-impact";
      const names = el("ul", null, "skillstore-backup-confirm-names");
      names.setAttribute("aria-label", "Selected skills");
      for (const { name } of picked) names.append(el("li", name));
      const modal = dialog;
      const cancel = button("Cancel", () => modal.close());
      cancel.autofocus = true;
      const confirm = button("Save private backup", () => {
        if (!current(view) || view.review !== preview || !modal.open) return;
        // Reserve the one deliberate attempt before the first asynchronous step.
        let newId;
        try {
          newId = globalThis.crypto.randomUUID();
        } catch {
          modal.close();
          say("This browser cannot create a private backup receipt. Reopen Manager using a secure connection.", true);
          return;
        }
        view.review = null;
        modal.close();
        void submit(view, preview, picked.map((item) => item.id), newId);
      }, true);
      modal.append(title, impact, scopeFacts(view, view.destination), names);
      if (!preview.reapproval) {
        modal.append(el("p", "If a prior check found no initial revision for a selected changed skill, this backup replaces that skill’s retry on its earlier ticket."));
      }
      modal.append(group("skillstore-backup-actions", cancel, confirm));
      modal.addEventListener("close", () => {
        modal.remove();
        if (dialog === modal) dialog = null;
      }, { once: true });
      container.append(modal);
      modal.showModal();
    }

    function acceptReceipt(view, data) {
      if (data?.ticket !== view.ticket || data.node !== view.node || data.root !== view.root ||
          data.profile !== view.profile || data.destination !== view.destination ||
          !owns(receiptStatus, data.status) || typeof data.can_review_again !== "boolean" ||
          !["local", "ssh"].includes(data.transport)) throw new Error();
      const items = parseItems(data.items, itemStatus, false);
      view.transport = data.transport;
      showReceiptScope(view);
      view.receipt = { status: data.status, items, canReview: data.status === "unconfirmed" && data.can_review_again };
    }

    function terminalReceiptMatchesSelection(view, lastAttempt) {
      if (!matches(uuid, lastAttempt) || !view.awaitingSelection?.length ||
          !["complete", "refused", "superseded"].includes(view.receipt.status)) return false;
      const items = new Map(view.receipt.items.map((item) => [item.id, item]));
      // Admission requires the reviewed packages to still be unresolved and
      // verified absent. A terminal exact receipt closes that path even when
      // the browser never observed which request was admitted.
      return view.receipt.items.every((item) => {
        switch (item.status) {
          case "pending": return false;
          case "unconfirmed": return Boolean(item.supersededBy) && item.head === 0;
          case "saved":
          case "confirmed":
          case "already_backed_up": return item.initial === 1;
          default: return true;
        }
      }) && view.awaitingSelection.every((wanted) => {
        const item = items.get(wanted.id);
        return item?.name === wanted.name && item.digest === wanted.digest;
      });
    }

    const historicalOutcome = "The original save acknowledgement was unavailable.";
    const uncertain = "The save acknowledgement is unconfirmed. Refresh this exact receipt before taking another backup action.";
    const refused = "Manager refused this backup before creating a receipt. Preview the current selection again.";

    async function submit(view, preview, selected, newId) {
      if (!preview.reapproval) view.ticket = newId;
      const operation = preview.reapproval ? receiptRoute(view) + "/reapprove" : destinationRoute(view);
      const body = preview.reapproval
        ? { review: preview.id, attempt: newId, selected }
        : { review: preview.id, ticket: view.ticket, selected };
      view.posting = true;
      view.awaitingReceipt = true;
      view.awaitingAttempt = preview.reapproval ? newId : null;
      view.awaitingSelection = preview.reapproval ? preview.items.filter((item) => selected.includes(item.id)) : null;
      view.settledWithoutAcknowledgement = false;
      view.refusal = "";
      showReceiptScope(view);
      renderReceipt(view, true);
      say("Backup requested. Waiting for the receipt…");
      try {
        const data = await api(operation, body);
        if (!current(view)) return;
        acceptReceipt(view, data);
        view.awaitingReceipt = false;
        view.awaitingAttempt = null;
        view.awaitingSelection = null;
        // A delayed successful reapproval response may predate a check in another tab.
        if (preview.reapproval && view.receipt.status === "unconfirmed") await readReceipt(view);
        if (!current(view)) return;
      } catch (error) {
        if (!current(view)) return;
        if (error.backupDisposition === "not-admitted") {
          view.refusal = failure(error, "preview");
          if (preview.reapproval) view.awaitingAttempt = null;
          await readReceipt(view, false, view.refusal);
          if (!current(view)) return;
        }
      }
      view.posting = false;
      renderReceipt(view);
      if (view.awaitingReceipt) say(uncertain, true);
      else if (view.refusal && preview.reapproval) say(view.refusal, true);
    }

    function showReceiptScope(view) {
      ui.title.textContent = "Skillstore backup receipt";
      ui.scope.replaceChildren(scopeFacts(view, view.destination));
      ui.controls.replaceChildren();
    }

    function renderReceipt(view, focus = false) {
      const receipt = view.receipt;
      const previousFocus = document.activeElement;
      const title = heading("h3", "Backup results");
      const identity = el("p", null, "skillstore-backup-ticket");
      identity.append(el("strong", "Receipt ticket "), el("code", view.ticket));
      const refresh = button("Refresh receipt", () => void readReceipt(view));
      const check = button("Check Skillstore receipt", () => void readReceipt(view, true), true);
      const review = button("Review same selection again", () => {
        view.review = null;
        ui.controls.replaceChildren();
        void loadPreview(view, true);
      });
      const activity = button("View Activity", () => { reset(); onActivity(); });
      refresh.dataset.receiptAction = "refresh";
      check.dataset.receiptAction = "check";
      review.dataset.receiptAction = "review";
      activity.dataset.receiptAction = "activity";
      const controls = group("skillstore-backup-actions", refresh);
      if (!view.awaitingReceipt && receipt?.status === "unconfirmed") controls.append(check);
      if (!view.awaitingReceipt && receipt?.canReview) controls.append(review);
      controls.append(activity);
      refresh.disabled = view.posting;
      ui.body.replaceChildren(title, identity, controls);
      if (receipt) {
        const list = el("ul", null, "skillstore-backup-list");
        list.setAttribute("aria-label", "Per-skill backup results");
        for (const item of receipt.items) {
          const row = el("li", null, "skillstore-backup-skill");
          row.append(rowContent(item, itemStatus));
          list.append(row);
        }
        ui.body.append(list);
      }
      let message = "Waiting for the exact receipt.";
      if (receipt && !view.awaitingReceipt) {
        message = receipt.canReview
          ? "Skillstore found no initial revision for at least one unresolved skill. You can review the same selection again."
          : receiptStatus[receipt.status];
      }
      if (view.settledWithoutAcknowledgement) message = historicalOutcome + " " + message;
      say(message, !view.awaitingReceipt && ["unconfirmed", "refused"].includes(receipt?.status));
      const action = previousFocus?.dataset.receiptAction;
      if (focus || (action && !previousFocus.isConnected)) {
        const target = [...controls.children].find((control) => control.dataset.receiptAction === action);
        if (target && !target.disabled) target.focus();
        else title.focus();
      }
    }

    async function readReceipt(view, check = false, notice = "") {
      const request = ++view.request;
      const buttons = [...ui.body.querySelectorAll("button[data-receipt-action]")];
      for (const control of buttons) {
        if (control.dataset.receiptAction !== "activity") control.setAttribute("aria-disabled", "true");
      }
      say(check ? "Reading this exact ticket from Skillstore…" : "Refreshing this exact receipt…");
      try {
        const data = await api(receiptRoute(view) + (check ? "/check" : ""), check ? {} : undefined);
        if (!current(view) || request !== view.request) return;
        acceptReceipt(view, data);
        const observedAttempt = data.last_attempt === view.awaitingAttempt;
        const settled = view.awaitingAttempt && !observedAttempt &&
          terminalReceiptMatchesSelection(view, data.last_attempt);
        if (!view.awaitingAttempt || observedAttempt || settled) {
          view.awaitingReceipt = false;
          view.awaitingAttempt = null;
          view.awaitingSelection = null;
          if (settled) view.settledWithoutAcknowledgement = true;
        }
        renderReceipt(view);
        if (view.awaitingReceipt) say(uncertain, true);
        else if (notice) say(notice, true);
      } catch (error) {
        if (!current(view) || request !== view.request) return;
        if (!check && view.refusal && !view.awaitingAttempt && !view.receipt &&
            error.backupDisposition === "receipt-absent" && error.message === "404") {
          open({ ...view, ticket: null, refused: true });
          return;
        }
        say(view.awaitingReceipt ? uncertain : failure(error, "receipt"), true);
        for (const control of buttons) control.removeAttribute("aria-disabled");
      }
    }

    function open(scope) {
      reset();
      if (!scope || ![scope.node, scope.root, scope.profile].every((part) => matches(id, part)) ||
          (!scope.ticket && !["local", "ssh"].includes(scope.transport)) ||
          (scope.ticket && (!matches(uuid, scope.ticket) || !matches(id, scope.destination)))) {
        makeShell(null);
        say("Select an exact discovered Hermes profile in Agent inventory.", true);
        return;
      }
      const view = {
        node: scope.node, root: scope.root, profile: scope.profile, transport: scope.transport,
        destination: matches(id, scope.destination) ? scope.destination : "",
        ticket: scope.ticket || null, request: 0, review: null, receipt: null,
        posting: false, awaitingReceipt: Boolean(scope.ticket), awaitingAttempt: null, awaitingSelection: null,
        settledWithoutAcknowledgement: false, refusal: "", refused: scope.refused === true,
      };
      view.base = base(view);
      active = view;
      makeShell(view);
      if (view.ticket) {
        renderReceipt(view);
        void readReceipt(view);
      } else void loadDestinations(view);
    }

    return {
      open,
      close: reset,
      sessionChanged() {
        if (!active) return;
        reset();
        makeShell(null);
        say("Authorization changed. Reopen the exact profile or receipt to continue.", true);
      },
    };
  }

  return { create };
})();
