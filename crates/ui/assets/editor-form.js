/*
 * Shared guided-form loop (#843), extracted from the standalone editor's
 * original (`editor.js`, now a client of this file: the Resource Editor
 * page and the Resources modal run on it through `resource-json-editor.js`
 * and `editor-pair.js`, #1756; View Definitions and the Library Details
 * editor already did): every
 * interaction the guided form offers — `[data-add]`/`[data-remove]`/
 * `[data-extension]` clicks, `[data-choose]` changes, a settled `[data-set]`
 * blur, live `$expand` on a bound field — turned into one round trip to
 * `/ui/editor/render` (`pane=form`, #843) and a DOM swap, focus/caret/
 * picker/scroll preserved across it (#547) — without knowing which page it
 * runs on or what the other half of the document is. The add-picker's own
 * state across that swap, filter typeahead, and extension-URL read are
 * `window.HfsEditorAdd`'s job (#1239), shared with `editor.js` and
 * `resources.js` — this file calls it rather than keeping its own copy.
 *
 * `window.HfsEditorForm.attach(root, host)` wires all of that inside `root`
 * — an element that already contains the hidden `#editor-form` state, the
 * guided-form `section.ds-editor-form` card, and this document's `<datalist>`s,
 * normally server-rendered on first paint (`editor::build_form_pane`) — and
 * drives `host` as the document's other half:
 *
 *   host.getDoc()      -> string, the document `host` holds right now.
 *   host.setDoc(text)  -> `text` lands back in `host` (a CodeMirror doc, a
 *                         plain textarea, ...) however `host` sees fit.
 *   host.renderUrl     -> optional override of "/ui/editor/render".
 *   host.fields        -> optional `{name: value}` pairs added to every
 *                         request this loop sends (mutations and `refresh`
 *                         alike) - e.g. `hidden`/`legend` for a document
 *                         that hides some of its own paths from the panel
 *                         (#840). Absent, behavior is unchanged.
 *
 * Returns `{ refresh(text) }`: re-renders `root` for `text` with no
 * mutation (`op=""`), for a caller driving JSON -> form sync from its own
 * side (`vd-editor.js`) — unlike every mutation `attach` wires up itself, a
 * `refresh` never calls `host.setDoc`, since the text it renders came from
 * `host` in the first place.
 */
(function () {
  "use strict";

  var DEFAULT_RENDER_URL = "/ui/editor/render";

  function attach(root, host) {
    if (!root || !host || !window.fetch) return { refresh: function () {} };
    var renderUrl = host.renderUrl || DEFAULT_RENDER_URL;
    // #1239: the add-picker module, called wherever this file used to keep
    // its own copy of that logic. Guarded the same way `host.fields` is —
    // if the script did not load, the rest of this loop still works, just
    // without the picker's own state surviving a re-render.
    var picker = window.HfsEditorAdd;
    if (picker) picker.attach(root);
    if (window.HfsCombobox) window.HfsCombobox.install(root);

    /* hm/editor-smart-inputs: "Show all elements" (optional ghost rows),
     * remembered per viewer; which collapsible rows the user opened or
     * closed, kept across swaps. */
    var SHOW_ALL_KEY = "hfs-editor-show-all";
    var showAll = false;
    try { showAll = window.localStorage.getItem(SHOW_ALL_KEY) === "1"; } catch (ignored) {}
    var folds = Object.create(null); // path -> true (open) | false (closed)
    var inputs = window.HfsFhirInputs;

    /* ---- the round trip -------------------------------------------------- */

    /* Posts `host`'s document (or, for a plain refresh, `overrideDoc`) plus
     * one mutation, and swaps in the re-rendered panel. `updateHost` is false
     * only for `refresh`: the text it posts came from `host` already, so
     * feeding it back would be a pointless (and, for a host with its own
     * undo history, disruptive) echo. `isStale`, given, is checked right
     * before the swap — a response that fails it is dropped silently, state
     * capture and all, as though this request had never been sent. */
    function request(op, fields, overrideDoc, updateHost, isStale, operation) {
      var version = picker ? picker.documentVersion(root) : 0;
      function stale() {
        return (isStale && isStale()) || (!op && picker && version !== picker.documentVersion(root));
      }
      function work() {
        if (stale()) return Promise.resolve();
        var form = new URLSearchParams();
        form.set("doc", overrideDoc == null ? host.getDoc() : overrideDoc);
        form.set("op", op || "");
        form.set("pane", "form");
        Object.keys(fields || {}).forEach(function (key) { form.set(key, fields[key]); });
        Object.keys(host.fields || {}).forEach(function (key) { form.set(key, host.fields[key]); });
        if (showAll) form.set("show_all", "1");
        return fetch(renderUrl, { method: "POST", body: form })
          .then(function (response) {
            if (!response.ok) throw new Error(String(response.status));
            return response.text();
          })
          .then(function (html) {
            if (stale()) return;
            var state = captureUiState();
            if (!swap(html)) throw new Error("Invalid guided form response");
            if (picker) picker.projectionSwapped(root, op);
            // Row focus/highlight resolves against the updated JSON document.
            if (updateHost) {
              var pretty = root.querySelector("#editor-pretty");
              if (pretty) host.setDoc(pretty.value);
            }
            restoreUiState(state, operation);
          });
      }
      var pending;
      if (op && picker) pending = picker.queueMutation(root, work, function () { picker.failedMutation(root, op, fields); }, op);
      else {
        var finish = picker ? picker.beginRequest(root) : function () {};
        pending = work().finally(finish);
      }
      return pending.catch(function (error) { console.debug("Guided form render failed", error); });
    }

    function send(op, fields, operation) {
      if (op && picker && picker.projectionBusy(root)) return Promise.resolve();
      if (op) {
        refreshSeq++;
        if (host.beforeMutation) host.beforeMutation();
      }
      return request(op, fields, null, true, null, operation);
    }

    // Background JSON refreshes can run while a Guided mutation is pending,
    // but cannot apply a document captured before that mutation was queued.
    var refreshSeq = 0;

    /* Replaces the hidden state, the guided-form card, and this render's
     * `<datalist>`s with `html`'s versions — the same three pieces
     * `partials/editor-form-fragment.html` renders together, whether the
     * response is a fresh set of rows or the invalid-JSON notice. Anything
     * `html` does not carry (there is always exactly one of each) is left as
     * it was. */
    function swap(html) {
      var fresh = new DOMParser().parseFromString(html, "text/html");

      var freshState = fresh.querySelector("#editor-form");
      var freshCard = fresh.querySelector("section.ds-editor-form");
      if (!freshState || !freshCard) return false;
      var oldState = root.querySelector("#editor-form");
      if (freshState && oldState) oldState.replaceWith(freshState);
      else if (freshState) root.appendChild(freshState);

      var oldCard = root.querySelector("section.ds-editor-form");
      if (oldCard && window.HfsCombobox) window.HfsCombobox.destroy(oldCard);
      if (freshCard && oldCard) oldCard.replaceWith(freshCard);
      else if (freshCard) root.appendChild(freshCard);

      root.querySelectorAll(":scope > datalist").forEach(function (list) {
        list.remove();
      });
      fresh.querySelectorAll("body > datalist").forEach(function (list) {
        root.appendChild(list);
      });
      // This fetch-driven replacement does not emit htmx:afterSwap.
      if (window.HfsCombobox) window.HfsCombobox.install(root);
      afterRender();
      return true;
    }

    /* Everything a freshly rendered card needs from the client: typed
     * inputs enhanced, folds applied, the server check scheduled. */
    function afterRender() {
      if (inputs) inputs.install(root);
      applyFolds();
      var toggle = root.querySelector("[data-show-all]");
      if (toggle) toggle.setAttribute("aria-pressed", showAll ? "true" : "false");
      scheduleServerCheck();
    }

    /* ---- collapsible rows ------------------------------------------------ */

    function applyFolds() {
      var rows = root.querySelectorAll(".ds-editor-tree > .ds-editor-row");
      var closed = [];
      rows.forEach(function (row) {
        var path = row.dataset.path || "";
        var hidden = closed.some(function (prefix) { return path.indexOf(prefix) === 0; });
        row.hidden = hidden;
        if (!row.hasAttribute("data-collapsible")) return;
        var open = path in folds ? folds[path] : row.dataset.collapsed !== "true";
        var button = row.querySelector(":scope > .ds-editor-row__head > [data-fold]");
        if (button) {
          button.setAttribute("aria-expanded", open ? "true" : "false");
          var msgs = serverBox() ? serverBox().dataset : {};
          var text = open ? msgs.msgHideFields : msgs.msgShowFields;
          if (text) {
            button.title = text;
            button.setAttribute("aria-label", text + " — " + path);
          }
        }
        row.classList.toggle("ds-editor-row--folded", !open);
        if (!open && !hidden) closed.push(path + ".");
      });
    }

    function serverBox() { return root.querySelector("[data-server-check]"); }

    /* ---- server-side $validate (debounced) -------------------------------- */

    var serverTimer = 0;
    var serverSeq = 0;

    /* The status chip and the server's row errors change the card's height
     * (the chip can wrap the head onto a second line in a narrow host).
     * While a pointer is pressed inside the form, those updates wait until
     * just after the release: a reflow between pointerdown and pointerup
     * moves the very button being pressed (an Add a fast typist reaches for
     * right after an edit) and the click is lost (#1721). */
    var pointerHeld = false;
    var settledQueue = [];
    function whenSettled(paint) {
      if (pointerHeld) settledQueue.push(paint);
      else paint();
    }
    function releasePointer() {
      if (!pointerHeld) return;
      pointerHeld = false;
      // After the click this release belongs to has been dispatched.
      setTimeout(function () {
        var queued = settledQueue;
        settledQueue = [];
        queued.forEach(function (paint) { paint(); });
      }, 0);
    }
    root.addEventListener("pointerdown", function () { pointerHeld = true; }, true);
    document.addEventListener("pointerup", releasePointer, true);
    document.addEventListener("pointercancel", releasePointer, true);
    function fhirBase() {
      var el = document.querySelector('meta[name="hfs-fhir-base"]');
      return ((el && el.content) || "").replace(/\/+$/, "");
    }
    function scheduleServerCheck() {
      var box = serverBox();
      if (!box || host.serverValidate === false) return;
      clearTimeout(serverTimer);
      serverTimer = setTimeout(serverCheck, 1500);
    }
    function serverCheck() {
      var box = serverBox();
      if (!box) return;
      var text = host.getDoc();
      var type;
      try { type = JSON.parse(text).resourceType; } catch (invalid) { return; }
      if (!/^[A-Z][A-Za-z]+$/.test(type || "")) return;
      var seq = ++serverSeq;
      whenSettled(function () {
        if (seq !== serverSeq) return;
        box.textContent = box.dataset.msgChecking || "";
        box.className = "ds-editor-form__server";
      });
      var headers = { Accept: "application/fhir+json", "Content-Type": "application/fhir+json" };
      var tenant = document.querySelector('meta[name="hfs-tenant"]');
      if (tenant && tenant.content) headers["X-Tenant-ID"] = tenant.content;
      fetch(fhirBase() + "/" + type + "/$validate", { method: "POST", headers: headers, body: text, credentials: "same-origin" })
        .then(function (r) {
          return r.json().catch(function () { return null; }).then(function (body) { return { status: r.status, body: body }; });
        })
        .then(function (res) {
          whenSettled(function () {
            if (seq !== serverSeq || !root.isConnected) return;
            var body = res.body;
            if (!body || body.resourceType !== "OperationOutcome" || res.status === 401 || res.status === 403 || res.status === 404 || res.status === 405 || res.status >= 500) {
              box.textContent = box.dataset.msgUnavailable || "";
              box.className = "ds-editor-form__server ds-editor-form__server--muted";
              return;
            }
            showServerIssues((body.issue || []).filter(function (issue) {
              return issue.severity === "error" || issue.severity === "fatal";
            }));
          });
        })
        .catch(function () {
          whenSettled(function () {
            if (seq !== serverSeq) return;
            box.textContent = box.dataset.msgUnavailable || "";
            box.className = "ds-editor-form__server ds-editor-form__server--muted";
          });
        });
    }
    function rowFor(expression) {
      var dotted = String(expression).replace(/\[(\d+)\]/g, ".$1");
      var cut = dotted.indexOf(".");
      var path = cut < 0 ? "" : dotted.slice(cut + 1);
      var rows = root.querySelectorAll(".ds-editor-tree > [data-path]");
      // The longest row path the expression starts with owns the issue.
      var best = null;
      rows.forEach(function (row) {
        var p = row.dataset.path;
        if (p === path || (p && path.indexOf(p + ".") === 0)) {
          if (!best || p.length > best.dataset.path.length) best = row;
        }
      });
      return best;
    }
    function showServerIssues(issues) {
      var box = serverBox();
      root.querySelectorAll(".ds-editor-row__error--server, .ds-editor__server-orphans").forEach(function (el) { el.remove(); });
      if (!issues.length) {
        box.textContent = box.dataset.msgOk || "";
        box.className = "ds-editor-form__server ds-editor-form__server--ok";
        return;
      }
      box.textContent = String(box.dataset.msgIssues || "{count}").replace("{count}", String(issues.length));
      box.className = "ds-editor-form__server ds-editor-form__server--error";
      var orphans = [];
      issues.forEach(function (issue) {
        var text = issue.diagnostics || (issue.details && issue.details.text) || issue.code || "";
        var claimed = issue.expression || issue.location || [];
        if (!Array.isArray(claimed)) claimed = [claimed];
        var row = claimed.length ? rowFor(claimed[0]) : null;
        if (!row || !row.dataset.path) { orphans.push(text); return; }
        var existing = Array.prototype.some.call(row.querySelectorAll(":scope > .ds-editor-row__error"), function (p) {
          return p.textContent.trim() === text.trim();
        });
        if (existing) return;
        var p = document.createElement("p");
        p.className = "ds-editor-row__error ds-editor-row__error--server";
        p.textContent = text;
        var head = row.querySelector(":scope > .ds-editor-row__head");
        var errs = row.querySelectorAll(":scope > .ds-editor-row__error");
        var after = errs.length ? errs[errs.length - 1] : (row.querySelector(":scope > .ds-editor-row__desc") || head);
        after.insertAdjacentElement("afterend", p);
        row.classList.add("ds-editor-row--error");
        row.hidden = false;
      });
      if (orphans.length) {
        var wrap = document.createElement("div");
        wrap.className = "ds-editor__orphans ds-editor__server-orphans";
        wrap.setAttribute("role", "status");
        var title = document.createElement("div");
        title.className = "ds-editor__orphans-title";
        title.textContent = box.dataset.msgTitle || "";
        wrap.appendChild(title);
        orphans.forEach(function (text) {
          var p = document.createElement("p");
          p.className = "ds-editor__orphan";
          p.textContent = text;
          wrap.appendChild(p);
        });
        var card = root.querySelector("section.ds-editor-form");
        if (card) card.appendChild(wrap);
      }
    }

    /* ---- keeping the user's place across the swap (#547) ------------------ */

    /* The whole card re-renders on every mutation; without this, each round
     * trip would destroy the focused field, the caret, any open add-picker
     * with its filter text, and the tree's scroll position. Captured at
     * response time — where the user is *now*, not where they were at
     * request time. The host's JSON pane is never re-rendered by this
     * loop (a `pane=form` response carries only the form), so there is no
     * editor state to carry across the swap. */
    function captureUiState() {
      var state = { focus: null, pickers: [], scroll: 0 };
      var tree = root.querySelector(".ds-editor-tree");
      if (tree) state.scroll = tree.scrollTop;
      var active = document.activeElement;
      if (active && root.contains(active) && active.dataset && (active.dataset.set || active.dataset.focusKey)) {
        state.focus = {
          path: active.dataset.set || active.dataset.focusKey,
          start: active.selectionStart,
          end: active.selectionEnd,
        };
      }
      if (picker) state.pickers = picker.capturePickers(root);
      return state;
    }

    function inputByPath(path) {
      var fields = root.querySelectorAll("[data-set], [data-focus-key]");
      for (var i = 0; i < fields.length; i++) {
        if (fields[i].dataset.set === path || fields[i].dataset.focusKey === path) return fields[i];
      }
      return null;
    }

    function restoreUiState(state, operation) {
      var formEl = root.querySelector("#editor-form");
      var createdPath = formEl && formEl.dataset ? formEl.dataset.focus : null;
      if (picker) {
        picker.restorePickers(root, state.pickers, createdPath, operation);
        if (picker.revealCreated(root, createdPath, operation)) return;
      }

      var target = state.focus ? inputByPath(state.focus.path) : null;
      if (target) {
        target.focus({ preventScroll: true });
        if (target.setSelectionRange && state.focus.start !== null) {
          try { target.setSelectionRange(state.focus.start, state.focus.end); } catch (ignored) {}
        }
      }

      var tree = root.querySelector(".ds-editor-tree");
      if (tree) tree.scrollTop = state.scroll;
      if (picker) picker.restoreUndoFocus(root, operation);
    }

    /* ---- structural mutations: each is one round trip ------------------ */

    root.addEventListener("click", function (event) {
      var helpClose = event.target.closest("[data-help-close]");
      if (helpClose) {
        var help = helpClose.closest("details");
        if (help) {
          help.open = false;
          var summary = help.querySelector("summary");
          if (summary) summary.focus();
        }
        return;
      }

      var fold = event.target.closest("[data-fold]");
      if (fold) {
        var foldPath = fold.dataset.fold;
        folds[foldPath] = fold.getAttribute("aria-expanded") !== "true";
        applyFolds();
        return;
      }

      var toggleAll = event.target.closest("[data-show-all]");
      if (toggleAll) {
        showAll = !showAll;
        try { window.localStorage.setItem(SHOW_ALL_KEY, showAll ? "1" : "0"); } catch (ignored) {}
        toggleAll.setAttribute("aria-pressed", showAll ? "true" : "false");
        request("", {}, null, false, null, null);
        return;
      }

      var move = event.target.closest("[data-move]");
      if (move && !move.disabled) {
        send("move", { path: move.dataset.move, to: move.dataset.to });
        return;
      }

      var add = event.target.closest("[data-add]");
      if (add) {
        send("add", { path: add.dataset.add, name: add.dataset.name, slice: add.dataset.slice || "" }, picker ? picker.operationFrom(add) : null);
        return;
      }

      var remove = event.target.closest("[data-remove]");
      if (remove) {
        var removal = picker && remove.hasAttribute("data-add-undo")
          ? picker.undoOperation(root, remove, host.getDoc()) : null;
        if (remove.hasAttribute("data-add-undo") && !removal) return;
        send("remove", { path: remove.dataset.remove }, removal);
        return;
      }

      var extension = event.target.closest("[data-extension]");
      if (extension) {
        var url = picker ? picker.extensionUrl(extension) : "";
        send("extension", { path: extension.dataset.extension, url: url }, picker ? picker.operationFrom(extension) : null);
      }
    });

    // A value[x]: the user picks the type, the server creates the branch.
    root.addEventListener("change", function (event) {
      var choose = event.target.closest("[data-choose]");
      if (choose && choose.value) {
        var go = function () {
          send("choose", {
            path: choose.dataset.choose,
            name: choose.dataset.declarer,
            arm: choose.value,
          }, picker ? picker.operationFrom(choose) : null);
        };
        // Switching a present value[x] to another type drops its value.
        if (choose.hasAttribute("data-confirm-switch") && window.HfsConfirm) {
          var box = serverBox();
          window.HfsConfirm.ask((box && box.dataset.msgConfirmSwitch) || "", { danger: true }).then(function (ok) {
            if (ok) go();
            else if (choose.isConnected) {
              Array.prototype.forEach.call(choose.options, function (o) { o.selected = o.defaultSelected; });
            }
          });
        } else {
          go();
        }
        return;
      }

      var flag = event.target.closest("[data-set-bool]");
      if (flag) {
        send("set", { path: flag.dataset.setBool, value: flag.checked ? "true" : "false" });
        return;
      }

      var pick = event.target.closest("[data-set-select]");
      if (pick) send("set", { path: pick.dataset.setSelect, value: pick.value });
    });

    /* ---- typed controls (fhir-inputs.js events) ------------------------- */

    function field(event, attr) {
      var el = event.target.closest("[" + attr + "]");
      return el && root.contains(el) ? el : null;
    }

    root.addEventListener("fhir-input:select", function (event) {
      var d = event.detail || {};
      var coded = field(event, "data-code-path");
      if (coded) {
        if (coded.dataset.codeKind === "code-combo") send("set", { path: coded.dataset.codePath, value: d.code });
        else send("code", { path: coded.dataset.codePath, system: d.system || "", code: d.code || "", display: d.display || "" });
        return;
      }
      var unit = event.target.closest("[data-q-unit]");
      if (unit) { sendQuantity(unit, { unit: d.display || d.code, system: d.system || "", code: d.code || "" }); return; }
      var ref = field(event, "data-ref-path");
      if (ref) { send("reference", { path: ref.dataset.refPath, value: d.reference || "", display: d.display || "" }); return; }
      var canon = field(event, "data-canonical-path");
      if (canon) send("set", { path: canon.dataset.canonicalPath, value: d.url || "" });
    });

    root.addEventListener("fhir-input:free", function (event) {
      var text = (event.detail || {}).text || "";
      var coded = field(event, "data-code-path");
      if (coded) {
        var kind = coded.dataset.codeKind;
        if (kind === "concept") send("set", { path: coded.dataset.codePath + ".text", value: text });
        else if (kind === "coding") send("code", { path: coded.dataset.codePath, system: "", code: text, display: "" });
        else send("set", { path: coded.dataset.codePath, value: text });
        return;
      }
      var unit = event.target.closest("[data-q-unit]");
      if (unit) { sendQuantity(unit, { unit: text, system: "", code: "" }); return; }
      var ref = field(event, "data-ref-path");
      if (ref) { send("reference", { path: ref.dataset.refPath, value: text, display: ref.dataset.refDisplay || "" }); return; }
      var canon = field(event, "data-canonical-path");
      if (canon) send("set", { path: canon.dataset.canonicalPath, value: text });
    });

    root.addEventListener("fhir-input:clear", function (event) {
      var coded = field(event, "data-code-path");
      if (coded) {
        if (coded.dataset.codeKind === "code-combo") send("set", { path: coded.dataset.codePath, value: "" });
        else send("code", { path: coded.dataset.codePath, system: "", code: "", display: "" });
        return;
      }
      var unit = event.target.closest("[data-q-unit]");
      if (unit) { sendQuantity(unit, { unit: "", system: "", code: "" }); return; }
      var ref = field(event, "data-ref-path");
      if (ref) { send("reference", { path: ref.dataset.refPath, value: "", display: "" }); return; }
      var canon = field(event, "data-canonical-path");
      if (canon) send("set", { path: canon.dataset.canonicalPath, value: "" });
    });

    root.addEventListener("fhir-input:multi", function (event) {
      var box = field(event, "data-codes-path");
      if (box) send("codes", { path: box.dataset.codesPath, items: JSON.stringify((event.detail || {}).items || []) });
    });

    // A picker (the date panel) wrote a value: commit it now, not on blur.
    root.addEventListener("fhir-input:commit", function (event) {
      var input = event.target.closest("[data-set]");
      if (input && root.contains(input)) send("set", { path: input.dataset.set, value: input.value });
    });

    /* Quantity: value and unit travel together so system/code stay in step
     * with the unit text. `unitPart` overrides what the unit box holds. */
    function sendQuantity(el, unitPart) {
      var wrap = el.closest("[data-quantity-path]");
      if (!wrap) return;
      var value = wrap.querySelector("[data-q-value]");
      var unit = wrap.querySelector("[data-q-unit]");
      if (value && inputs && !inputs.check(value)) return;
      var part = unitPart || {
        unit: unit ? unit.value.trim() : "",
        system: unit ? unit.dataset.system || "" : "",
        code: unit ? unit.dataset.code || "" : "",
      };
      send("quantity", {
        path: wrap.dataset.quantityPath,
        value: value ? value.value.trim() : "",
        unit: part.unit,
        system: part.system,
        code: part.code,
      });
    }

    root.addEventListener("change", function (event) {
      var value = event.target.closest("[data-q-value]");
      if (value && value.value !== value.defaultValue) sendQuantity(value, null);
    });

    // Primitive edits do not round-trip per keystroke — only on blur, when
    // the value is settled. The server re-validates, so the error appears
    // where the mistake is. An unchanged value needs no round trip —
    // tabbing through fields must not re-render the panel (#547).
    root.addEventListener(
      "blur",
      function (event) {
        var input = event.target.closest("[data-set]");
        if (!input) return;
        if (input.value === input.defaultValue) return;
        // An invalid value stays in the box with its message; it is not
        // written into the document (hm/editor-smart-inputs).
        if (inputs && input.hasAttribute("data-fhir-check") && !inputs.check(input)) return;
        // A date picker's text box commits through its own event when the
        // panel writes it; typing still commits here.
        send("set", { path: input.dataset.set, value: input.value });
      },
      true,
    );

    /* Bound fields search their value set through `fhir-inputs.js`
     * (`data-fhir-input="code"`, hm/editor-smart-inputs), which replaced the
     * per-row datalist of #365. */
    // A remembered "Show all elements" the first (host-rendered) card did
    // not render with: re-render once with it.
    var firstToggle = root.querySelector("[data-show-all]");
    var needsAll = showAll && firstToggle && firstToggle.getAttribute("aria-pressed") !== "true";
    afterRender();
    if (needsAll) request("", {}, null, false, null, null);

    return {
      refresh: function (text) {
        var seq = ++refreshSeq;
        return request("", {}, text, false, function () {
          return seq !== refreshSeq;
        });
      },
    };
  }

  window.HfsEditorForm = { attach: attach };
})();
