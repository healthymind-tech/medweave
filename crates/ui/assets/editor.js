/*
 * Resource editor (#264).
 *
 * This script is deliberately thin, and that is the whole architectural point.
 * It does not model the resource, it does not know what a choice type is, it
 * has never heard of cardinality, and it cannot tell an extension from a family
 * name. All of that lives in Rust, behind /ui/editor/render, where it is tested.
 *
 * What the script does:
 *   1. fetches the resource from the ordinary FHIR API,
 *   2. has the server render the editor body once for that document,
 *   3. mounts the JSON pane and the guided form over it
 *      (`resource-json-editor.js`, which pairs the CodeMirror editor with the
 *      guided form through `editor-pair.js` / `editor-form.js` -- the same
 *      loop the Resources modal and View Definitions use, so every form
 *      interaction and every JSON edit round-trips there, not here),
 *   4. saves the JSON pane's document through the ordinary FHIR API.
 *
 * The body is rendered whole only once per document; afterwards just the
 * guided-form card is swapped and the JSON pane is never replaced (loading a
 * version or installing the saved document goes through the editor as one
 * undoable transaction). The JSON pane's text (`#editor-source`) is the single
 * copy of the document. Nothing here derives from it, so nothing here can lose
 * a key it did not understand -- which is the failure mode of every
 * schema-driven editor we surveyed for #264.
 */
(function () {
  "use strict";

  /* Lifecycle (persistent shell, shell.js): this script loads once per
     document (`data-swap-safe`) and its page work runs in boot() for every
     arrival of its page — on a full load and after each in-place swap —
     with the listeners it puts on document / window and its timers removed
     when the page leaves (the cleanup boot returns). */
  function boot() {
  var offs = [];
  function on(target, type, fn, opts) {
    target.addEventListener(type, fn, opts);
    offs.push(function () { target.removeEventListener(type, fn, opts); });
  }
  function every(fn, ms) {
    var id = setInterval(fn, ms);
    offs.push(function () { clearInterval(id); });
    return id;
  }

  /* The effective tenant, stamped by the server (#344); FHIR calls carry it. */
  var TENANT = (document.querySelector('meta[name="hfs-tenant"]') || {}).content || "";
  /* The FHIR API's path prefix, stamped by the server from HFS_BASE_URL
     (`<meta name="hfs-fhir-base">`): "" at the origin root, "/fhir" behind a
     reverse proxy that mounts the server under a prefix. Root-relative FHIR
     paths are built on it; absolute URLs (a Bundle's paging links) and paths
     already carrying the prefix pass through untouched. */
  var FHIR_BASE = ((document.querySelector('meta[name="hfs-fhir-base"]') || {}).content || "")
    .replace(/\/+$/, "");
  function fhirUrl(path) {
    if (!FHIR_BASE || !/^\/(?!\/)/.test(path)) return path;
    if (path === FHIR_BASE || path.indexOf(FHIR_BASE + "/") === 0 || path.indexOf(FHIR_BASE + "?") === 0) {
      return path;
    }
    return FHIR_BASE + path;
  }
  function fhirHeaders(extra) {
    var h = { Accept: "application/fhir+json" };
    if (TENANT) h["X-Tenant-ID"] = TENANT;
    if (extra) for (var k in extra) h[k] = extra[k];
    return h;
  }

  var root = document.getElementById("editor");
  if (!root || !window.fetch) return;

  /* Replaced by every full render (`HfsResourceJsonEditor.render`), so always
   * read it through this variable. */
  var body = document.getElementById("editor-body");
  /* `{ view, pair, textarea }` of the mounted JSON pane (`null` pair without
   * editor-pair.js). */
  var session = { view: null, pair: null, textarea: null };
  var JsonEditor = window.HfsResourceJsonEditor;
  var status = document.getElementById("editor-status");
  var subject = document.getElementById("editor-subject");
  var messages = root.dataset;

  /* Unsaved-changes tracking (#1240): opt in lazily, once the document is in
   * scope, so `read` never runs before the fragment it reads exists. */
  var unsaved = null;
  function trackUnsaved() {
    if (unsaved || !window.HfsUnsaved) return;
    unsaved = window.HfsUnsaved.track({
      root: root,
      checkOnExit: true,
      read: readWithPending,
      cue: root.querySelector(".ds-editor__actions"),
    });
  }

  var resourceType = messages.type;
  var resourceId = messages.id;
  /* Both come from the page's query string and go into fetch paths. */
  var identityValid = window.HfsSaveTarget.isValidType(resourceType) &&
    (!resourceId || window.HfsSaveTarget.isValidId(resourceId));
  var confirmed = null;
  var saving = false;
  var deleting = false;
  var ready = false;
  var canonicalPending = null;
  var editRevision = 0;
  var rawReplacement = null;
  /* True while a document is installed into the editor from code (a version,
   * the saved canonical): that is not an edit by the user. */
  var applying = false;
  var saveButton = document.getElementById("editor-save");
  var deleteButton = document.getElementById("editor-delete");
  function updateActions() {
    saveButton.disabled = saving || deleting || !ready;
    if (saving) saveButton.setAttribute("aria-busy", "true");
    else saveButton.removeAttribute("aria-busy");
    deleteButton.hidden = !confirmed;
    deleteButton.disabled = saving || deleting;
    if (deleting) deleteButton.setAttribute("aria-busy", "true");
    else deleteButton.removeAttribute("aria-busy");
    body.inert = saving || deleting || !!canonicalPending;
  }
  /* While nothing is confirmed, the header says where the document will be
   * saved when it carries a valid id (#1751); empty otherwise. */
  function refreshSubject() {
    if (confirmed || resourceId) return;
    var doc;
    try { doc = JSON.parse(currentDocument()); } catch (invalidJson) { doc = null; }
    var text = window.HfsSaveTarget.notice(resourceType, doc, messages.msgSaveTarget || "{target}");
    subject.classList.toggle("ds-subject--target", !!text);
    subject.textContent = "";
    if (!text) return;
    var label = resourceType + "/" + doc.id;
    var at = text.indexOf(label);
    var code = document.createElement("code");
    code.textContent = label;
    subject.appendChild(document.createTextNode(text.slice(0, at)));
    subject.appendChild(code);
    subject.appendChild(document.createTextNode(text.slice(at + label.length)));
  }
  function confirmIdentity(resource) {
    if (!resource || resource.resourceType !== resourceType ||
        !window.HfsSaveTarget.isValidId(resource.id)) return;
    confirmed = { type: resourceType, id: resource.id, url: resource.url, code: resource.code };
    resourceId = resource.id;
    subject.classList.remove("ds-subject--target");
    subject.textContent = resourceType + "/" + resourceId +
      (resource.meta && resource.meta.lastUpdated
        ? "\u00a0·\u00a0" + new Date(resource.meta.lastUpdated).toLocaleString() : "");
    updateActions();
  }
  /* Capture phase: this must run before `editor-pair.js`'s own listener on
   * the plain textarea schedules its sync, so the version it captures already
   * includes this edit. */
  root.addEventListener("input", function (event) {
    if (applying || !event.target.matches("[data-set], #editor-source")) return;
    var isSource = event.target.id === "editor-source";
    if (isSource) refreshSubject();
    var projection = body.querySelector("#editor-pretty");
    // The guided form handing its own projection to the editor is not an
    // edit: the text equals what the server just rendered.
    if (isSource && projection && event.target.value === projection.value) {
      rawReplacement = null;
      return;
    }
    editRevision++;
    window.HfsEditorAdd.invalidateRefresh(body);
    rawReplacement = null;
    if (isSource) {
      var replacement = window.HfsEditorAdd.canonicalDocument(event.target.value);
      var previous = projection ? window.HfsEditorAdd.canonicalDocument(projection.value) : null;
      // Unparseable text is not a replacement; Save reports it normally.
      if (replacement !== null && replacement !== previous) {
        rawReplacement = { doc: event.target.value, version: window.HfsEditorAdd.documentVersion(body) };
      }
    }
  }, true);

  /* Once an explicitly authored replacement is the current projection, later
   * formatting edits must not resurrect a superseded failed mutation (#1751). */
  var supersedeObserver = new MutationObserver(function () {
    if (!rawReplacement || rawReplacement.version !== window.HfsEditorAdd.documentVersion(body)) return;
    var projected = body.querySelector("#editor-doc");
    if (projected && window.HfsEditorAdd.canonicalDocument(projected.value) ===
        window.HfsEditorAdd.canonicalDocument(rawReplacement.doc)) {
      window.HfsEditorAdd.supersedeCompletedMutations(body);
    }
  });
  supersedeObserver.observe(root, { childList: true, subtree: true });
  offs.push(function () { supersedeObserver.disconnect(); });
  updateActions();

  function fhirVersion() {
    return (document.querySelector('meta[name="hfs-fhir-version"]') || {}).content || "";
  }

  function say(text, kind) {
    status.textContent = text || "";
    // An error is a design-system danger alert (G6-29), not plain text.
    status.className = "ds-editor__status" + (kind ? " editor__status--" + kind : "") +
      (kind === "error" && text ? " ds-alert ds-alert--danger" : "");
  }

  /* A successful save is confirmed by the "Unsaved changes" pill going away,
   * not by visible text (#1649). `announce` hands the words to assistive
   * technology through the page's visually hidden live region; emptying it
   * first makes a repeated save re-announce instead of leaving identical
   * text in place. */
  var announcer = document.getElementById("editor-announce");
  function announce(text) {
    if (!announcer) return;
    announcer.textContent = "";
    window.setTimeout(function () {
      if (root.isConnected) announcer.textContent = text || "";
    }, 50);
  }

  /* ---- the document ---------------------------------------------------- */

  /* The JSON pane's text is the single copy; the guided form follows it. */
  function currentDocument() {
    var source = document.getElementById("editor-source");
    if (source) return source.value;
    var field = document.getElementById("editor-doc");
    return field ? field.value : "{}";
  }

  function readWithPending() {
    return window.HfsUnsaved.withPending(currentDocument(), body);
  }

  /* The whole body, rendered once for `text` and mounted. Also the fallback
   * when editor-pair.js is not there to swap the form in place. */
  function renderFull(text) {
    window.HfsEditorAdd.invalidateRefresh(body);
    return JsonEditor.render(body, text).then(function (rendered) {
      body = rendered.body;
      session = rendered.session;
      if (!session.pair) window.HfsEditorAdd.attach(body);
      updateActions();
      refreshSubject();
      return true;
    }).catch(function (error) { console.debug("Editor render failed", error); return false; });
  }

  /* Puts `text` into the editor as one undoable transaction and refreshes the
   * guided form for it. Resolves true when both show it. */
  function showDocument(text) {
    rawReplacement = null;
    if (!session.pair) return renderFull(text);
    applying = true;
    var shown;
    try { shown = JsonEditor.apply(session, text); } finally { applying = false; }
    return shown.then(function (ok) {
      refreshSubject();
      if (unsaved) unsaved.check();
      return ok;
    });
  }

  /* The validation render a Save runs before writing: the guided form for
   * exactly `text`, without touching the editor. */
  function validateDocument(text) {
    window.HfsEditorAdd.invalidateRefresh(body);
    if (!session.pair) return renderFull(text);
    // A pending JSON -> form sync would supersede this render.
    session.pair.host.beforeMutation();
    return JsonEditor.project(session, text);
  }

  /* ---- loading --------------------------------------------------------- */

  function load() {
    if (!identityValid) {
      say(messages.msgLoadError, "error");
      return Promise.resolve();
    }
    var resource = resourceId
      ? fetch(fhirUrl("/" + resourceType + "/" + resourceId), { headers: fhirHeaders() })
          .then(function (response) {
            if (!response.ok) throw new Error(String(response.status));
            // The text, not response.json(): a decimal's spelling (1.50) is
            // significant in FHIR and JSON.parse would drop it. The server
            // render keeps it (editor_json.rs).
            return response.text();
          })
      : Promise.resolve(JSON.stringify({ resourceType: resourceType }));
    return resource.then(function (text) {
      var doc = JSON.parse(text);
      return renderFull(text).then(function (rendered) {
        if (!rendered) throw new Error(messages.msgLoadError);
        if (resourceId) confirmIdentity(doc);
        ready = true;
        updateActions();
        trackUnsaved();
        if (unsaved) unsaved.reset();
        loadVersions();
      });
    }).catch(function (error) {
      if (!root.isConnected) return;
      /* Nothing loaded, so there is nothing to save or delete: `ready` stays
         false (the action bar is inert) and the version switcher stays hidden
         instead of showing live buttons over an empty editor. A 404 is told
         apart from every other failure, because "no such id" and "the server
         is down" call for different next steps (fork hm/p25-backlog). */
      var versionsCard = document.getElementById("editor-versions");
      if (versionsCard) versionsCard.hidden = true;
      // Nothing to save either: Save leaves the bar (G6-29).
      if (saveButton) saveButton.hidden = true;
      var code = error && /^\d{3}$/.test(error.message) ? error.message : "";
      say(
        code === "404" && messages.msgLoadNotFound
          ? messages.msgLoadNotFound.replace("{type}", resourceType).replace("{id}", resourceId)
          : messages.msgLoadError + (code ? " (HTTP " + code + ")" : ""),
        "error"
      );
    });
  }

  /* ---- version switcher (head bar) ------------------------------------- */

  /* The resource's versions are a compact switcher in the editor bar, not a
     column (DESIGN.md § 4b): a `.menu` <details> whose summary names the
     version shown ("v3 · current"). Each row opens that version in the
     editor; "diff" opens the history page comparing it with the one before.
     addbox.js closes the menu on Esc / outside click and returns focus. */
  var versionsMenu = document.getElementById("editor-versions");
  var versionsHost = document.getElementById("editor-versions-list");
  var versionsLabel = document.getElementById("editor-versions-label");

  function loadVersions() {
    if (!versionsHost || !resourceId) return;
    fetch(fhirUrl("/" + resourceType + "/" + resourceId + "/_history"), {
      headers: fhirHeaders(),
    })
      .then(function (r) { return r.ok ? r.json() : null; })
      .then(function (bundle) {
        if (root.isConnected) renderVersions((bundle && bundle.entry) || []);
      })
      .catch(function () {});
  }

  // The history page of the resource as it is now: a new resource has its
  // id only after the first save.
  function historyHref(version) {
    var base = versionsHost.dataset.history || "/ui/history";
    return base + "?type=" + encodeURIComponent(resourceType) + "&id=" + encodeURIComponent(resourceId) +
      (version ? "&vid=" + encodeURIComponent(version) : "");
  }

  function versionLabel(version, current) {
    return "v" + version + (current ? "\u00a0·\u00a0" + versionsHost.dataset.msgCurrent : "");
  }

  function renderVersions(entries) {
    versionsHost.textContent = "";
    if (versionsMenu) versionsMenu.hidden = false;
    var all = document.getElementById("editor-versions-all");
    if (all) all.href = historyHref("");
    if (!entries.length) {
      var none = document.createElement("p");
      none.className = "ds-editor-versions__none";
      none.textContent = versionsHost.dataset.msgNone;
      versionsHost.appendChild(none);
      return;
    }
    entries.forEach(function (entry, index) {
      var resource = entry.resource || {};
      var response = entry.response || {};
      var request = entry.request || {};
      var etag = /"([^"]+)"/.exec(response.etag || "");
      var version = (resource.meta && resource.meta.versionId) || (etag && etag[1]) || "";
      var when = (resource.meta && resource.meta.lastUpdated) || response.lastModified || "";
      var method = (request.method || "").toUpperCase();
      var kind =
        method === "POST" ? "create" : method === "PATCH" ? "patch" :
        method === "DELETE" ? "delete" : "update";
      var current = index === 0;

      var item = document.createElement("div");
      item.className = "ds-editor-version" + (current ? " ds-editor-version--current" : "");

      var row = document.createElement("button");
      row.type = "button";
      row.className = "menu__option ds-editor-version__open";
      if (current) row.setAttribute("aria-current", "true");
      var id = document.createElement("span");
      id.className = "ds-editor-version__id";
      id.textContent = "v" + version;
      var meta = document.createElement("span");
      meta.className = "ds-editor-version__meta";
      meta.textContent =
        (current ? versionsHost.dataset.msgCurrent : kind) +
        (when ? "\u00a0·\u00a0" + new Date(when).toLocaleString() : "");
      row.appendChild(id);
      row.appendChild(meta);
      // Load this version into the editor.
      row.addEventListener("click", function () {
        if (saving) return;
        showDocument(JSON.stringify(resource, null, 2));
        subject.textContent = resourceType + "/" + resourceId + "\u00a0·\u00a0v" + version;
        if (versionsLabel) versionsLabel.textContent = versionLabel(version, current);
        if (versionsMenu) versionsMenu.open = false;
      });
      item.appendChild(row);

      // Compare this version with the one before it on the history page.
      if (index < entries.length - 1) {
        var diff = document.createElement("a");
        diff.className = "ds-editor-version__diff";
        diff.href = historyHref(version);
        diff.textContent = versionsHost.dataset.msgDiff;
        item.appendChild(diff);
      }
      versionsHost.appendChild(item);
      if (current && versionsLabel) versionsLabel.textContent = versionLabel(version, true);
    });
  }

  root.addEventListener("click", function (event) {
    if (event.target.id === "editor-save") save();
    if (event.target.id === "editor-delete") remove_resource();
  });

  /* ---- saving ---------------------------------------------------------- */

  /* Every location an issue claims. `location` is the R4 spelling and is
   * deprecated, so it only stands in when `expression` is absent. */
  function expressionsOf(issue) {
    var claimed = issue.expression || issue.location || [];
    return Array.isArray(claimed) ? claimed : [claimed];
  }

  /* The row an OperationOutcome expression names, if we render one.
   *
   * The two sides spell the same path differently: the outcome carries
   * bracket-indexed FHIRPath rooted at the resource type
   * (`Patient.name[0].given`), while rows are keyed on the validator's dotted
   * form (`name.0.given`). Normalise before comparing — a plain === beats
   * building a selector out of server text. */
  function rowFor(expression) {
    var dotted = String(expression).replace(/\[(\d+)\]/g, ".$1");
    var cut = dotted.indexOf(".");
    if (cut <= 0) return null;
    var path = dotted.slice(cut + 1);
    var rows = body.querySelectorAll("[data-path]");
    for (var i = 0; i < rows.length; i++) {
      if (rows[i].dataset.path === path) return rows[i];
    }
    return null;
  }

  /* Adds a message to a row, where the live pass puts its own: under the head,
   * after any error already there. */
  function anchor(row, text) {
    if (!row) return;
    var message = document.createElement("p");
    message.className = "ds-editor-row__error";
    message.textContent = text;
    var existing = row.querySelectorAll(":scope > .ds-editor-row__error");
    var after = existing.length
      ? existing[existing.length - 1]
      : row.querySelector(":scope > .ds-editor-row__head");
    if (after) after.insertAdjacentElement("afterend", message);
    else row.appendChild(message);
    row.classList.add("ds-editor-row--error");
  }

  async function save() {
    if (saving || deleting || !ready) return;
    // Commit the focused primitive before capturing the document. Structural
    // edits already reserved by the click share the same mutation queue.
    var authored = rawReplacement && rawReplacement.version === window.HfsEditorAdd.documentVersion(body)
      ? rawReplacement : null;
    var active = document.activeElement;
    if (!canonicalPending && !authored && active && body.contains(active) && active.matches("[data-set]")) active.blur();
    saving = true;
    updateActions();
    var revision = editRevision;
    try {
      // A committed response remains recoverable if its projection failed.
      // Retry projection before any further write, keeping the old view inert.
      if (canonicalPending) {
        if (!await showDocument(JSON.stringify(canonicalPending, null, 2))) { say(messages.msgLoadError, "error"); return; }
        canonicalPending = null;
        if (unsaved) unsaved.reset();
        refreshReturnLinks();
        say("");
        announce(messages.msgSaved);
        return;
      }
      try {
        await window.HfsEditorAdd.whenMutationsSettled(body);
      } catch (error) {
        if (!authored || authored.version !== window.HfsEditorAdd.documentVersion(body) ||
            !window.HfsEditorAdd.supersedeCompletedMutations(body)) throw error;
      }
      if (authored && authored.version !== window.HfsEditorAdd.documentVersion(body)) authored = null;
      if (!root.isConnected || editRevision !== revision) return;
      var doc = authored ? authored.doc : currentDocument();
      var parsed;
      try { parsed = JSON.parse(doc); }
      catch (error) { say(messages.msgSaveInvalid || String(error), "error"); return; }
      // A typed field still showing an invalid value (out of range, not a
      // date) was never written into the document: say so instead of
      // saving the last valid value silently.
      var invalid = window.HfsFhirInputs ? window.HfsFhirInputs.invalidFields(body) : [];
      if (invalid.length) {
        var box = body.querySelector("[data-server-check]");
        say((box && box.dataset.msgInvalidFields) || messages.msgSaveBlocked, "error");
        invalid[0].focus();
        return;
      }
      window.HfsEditorAdd.invalidateRefresh(body);
      var rendered = await validateDocument(doc);
      if (!rendered || editRevision !== revision) { say(messages.msgLoadError, "error"); return; }
      var form = body.querySelector("#editor-form");
      var errors = form ? Number(form.dataset.errorCount) : NaN;
      if (!Number.isFinite(errors) || errors > 0) { say(messages.msgSaveBlocked, "error"); return; }
      var target = window.HfsSaveTarget.forCreate(resourceType, parsed);
      if (!confirmed && target.method === "PUT" && window.HfsSaveTarget.isValidId(target.id)) {
        // Creating over an id that already exists would silently add a version
        // (#1751). `saving` is already true, so a double click starts no second
        // probe or dialog. A failed probe never blocks the save.
        var exists = false;
        try {
          var probe = await fetch(fhirUrl(target.url) + "?_elements=id", { method: "GET", headers: fhirHeaders() });
          exists = window.HfsSaveTarget.existsFromStatus(probe.status);
        } catch (probeError) { exists = false; }
        if (exists && !await window.HfsConfirm.ask(
          String(messages.msgIdExists).replace("{target}", resourceType + "/" + target.id),
          { confirmLabel: messages.msgIdExistsConfirm },
        )) return;
        if (!root.isConnected || editRevision !== revision) return;
      }
      var saveHeaders = { "Content-Type": "application/fhir+json" };
      // An update of the resource this page loaded carries the version it was
      // loaded at: a concurrent save elsewhere answers 412, not a silent
      // overwrite.
      var precondition = target.method === "PUT" && confirmed && confirmed.id === target.id
        ? window.HfsSaveTarget.ifMatch(parsed) : "";
      if (precondition) saveHeaders["If-Match"] = precondition;
      var response = await fetch(fhirUrl(target.url), {
        method: target.method,
        headers: fhirHeaders(saveHeaders),
        body: doc,
      });
      var payload = await response.json();
      if (!root.isConnected) return;
      if (!response.ok) {
        var issues = (payload && payload.issue) || [];
        issues.forEach(function (issue) {
          var text = issue.diagnostics || (issue.details && issue.details.text) || "";
          expressionsOf(issue).forEach(function (expr) { anchor(rowFor(expr), text); });
        });
        var first = issues[0];
        // A cause the console can explain (another release's resource type,
        // a version conflict, validation) gets what / why / what to do.
        if (window.HfsExplain && window.HfsExplain.intoStatus(status, payload, response.status, { version: fhirVersion() })) return;
        say((first && (first.diagnostics || (first.details && first.details.text))) || String(response.status), "error");
        return;
      }
      // The response, rather than an authored id, confirms persistence. Install
      // that canonical document before resetting the dirty baseline.
      confirmIdentity(payload);
      canonicalPending = payload;
      if (editRevision !== revision || !await showDocument(JSON.stringify(payload, null, 2))) {
        say(messages.msgLoadError, "error");
        return;
      }
      canonicalPending = null;
      say("");
      announce(messages.msgSaved);
      if (unsaved) unsaved.reset();
      refreshReturnLinks();
      loadVersions();
    } catch (error) {
      if (root.isConnected) say(String(error), "error");
    } finally {
      saving = false;
      updateActions();
    }
  }

  function returnDestination(identity, deleted) {
    var target = new URL(messages.returnTo, window.location.origin);
    if (target.pathname === "/ui/search-parameters" && identity.type === "SearchParameter") {
      target.searchParams.set("refresh", "1");
      if (deleted && identity.url && target.searchParams.get("sel") === identity.url) target.searchParams.delete("sel");
    }
    if (target.pathname === "/ui/compartments" && identity.type === "CompartmentDefinition") {
      target.searchParams.set("refresh", "1");
      if (deleted && identity.code && target.searchParams.get("def") === identity.code) target.searchParams.delete("def");
    }
    return target.pathname + target.search + target.hash;
  }

  function refreshReturnLinks() {
    if (!confirmed) return;
    var href = returnDestination(confirmed, false);
    document.getElementById("editor-back").setAttribute("href", href);
    document.getElementById("editor-cancel").setAttribute("href", href);
  }

  function remove_resource() {
    if (!confirmed || saving || deleting) return;
    var identity = confirmed;
    /* The shared in-page confirmation (#1667), not the browser's own box. */
    window.HfsConfirm.ask(messages.msgConfirmDelete, { danger: true }).then(function (ok) {
      if (!ok || saving || deleting) return;
      deleting = true;
      updateActions();
      fetch(fhirUrl("/" + identity.type + "/" + identity.id), { method: "DELETE", headers: fhirHeaders() })
        .then(function (response) {
          if (!root.isConnected) return;
          if (!response.ok) {
            deleting = false;
            updateActions();
            say(String(response.status), "error");
            return;
          }
          // Navigating away: `deleting` stays up so the controls stay inert.
          if (window.HfsUnsaved) window.HfsUnsaved.suspend();
          window.location.href = returnDestination(identity, true);
        })
        .catch(function (error) {
          if (!root.isConnected) return;
          deleting = false;
          updateActions();
          say(String(error), "error");
        });
    });
  }

  load();

  return function () {
    offs.forEach(function (off) { off(); });
  };
  }

  if (window.HM && window.HM.page) {
    window.HM.page("editor", { selector: "#editor", init: boot });
  } else {
    boot();
  }
})();
