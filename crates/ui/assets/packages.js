/*
 * IG Packages (/ui/packages, the endpoint's data/packages, and
 * /ui/packages/{name}/{version}): a package manager on the server's package
 * admin API, `[base]/admin/packages` (crates/rest handlers/admin_packages.rs).
 *
 *   Views (?view=, links — in-place navigation pushes them):
 *     installed  GET /admin/packages (+ registry/versions/{name} for updates)
 *     market     GET /admin/packages/registry/marketplace (facets, paging)
 *     jobs       GET /admin/packages/jobs + the endpoint's search index
 *                rebuilds, GET [fhir]/$reindex-status?_history=true (one
 *                list, kind "Index rebuild"; polled while one runs); a
 *                rebuild opens its record (GET $reindex-status/{id}) in
 *                #pkg-reindex-job, cancelled with DELETE $reindex-status/{id}
 *   "Install package" dialog: registry search (registry/search), name +
 *     version (registry/versions/{name}), .tgz upload (POST application/gzip).
 *   Install wizard (one dialog, every path): POST {package, dryRun: true,
 *     options} -> plan job -> dependency table (Preview, not installed) ->
 *     options -> confirm ("Install N packages") -> POST without dryRun ->
 *     install job polled through GET /admin/packages/jobs/{id} -> result.
 *   Detail: GET/DELETE /admin/packages/{name}/{version}.
 *
 * Strings come from #pkg-messages (data-m-<key> = Fluent packages-<key>),
 * %name% placeholders filled here; icons from #pkg-icons. Every DOM write
 * uses textContent or element construction: package metadata is remote,
 * untrusted data.
 */
(function () {
  "use strict";

  var TENANT = (document.querySelector('meta[name="hfs-tenant"]') || {}).content || "";
  var FHIR_BASE = ((document.querySelector('meta[name="hfs-fhir-base"]') || {}).content || "").replace(/\/+$/, "");
  // The package admin API is server-level (the tenant goes in X-Tenant-ID):
  // under an endpoint scope FHIR_BASE carries the endpoint prefix
  // (/fhir/sandbox), where /admin/packages does not exist.
  var SERVER_META = document.querySelector('meta[name="hfs-server-base"]');
  var SERVER_BASE = (SERVER_META ? SERVER_META.content : FHIR_BASE).replace(/\/+$/, "");
  var API = SERVER_BASE + "/admin/packages";
  var ENDPOINT_FHIR = (document.querySelector('meta[name="hfs-fhir-version"]') || {}).content || "";
  var PAGE = 25;

  /* ---------------------------------------------------------- helpers */

  // The page's own message catalogue, read fresh: this file loads once per
  // document and serves the list and the detail page alike.
  function msgs() {
    return (document.getElementById("pkg-messages") || { dataset: {} }).dataset;
  }

  function M(key, values) {
    var camel = "m" + key.replace(/(^|-)([a-z0-9])/g, function (_, __, c) {
      return c.toUpperCase();
    });
    var text = msgs()[camel];
    if (text == null) text = key;
    if (values) {
      text = text.replace(/%([a-z_]+)%/g, function (all, name) {
        return Object.prototype.hasOwnProperty.call(values, name) ? String(values[name]) : all;
      });
    }
    return text;
  }

  function num(n) {
    return window.HfsNumber && window.HfsNumber.format ? window.HfsNumber.format(n) : String(n);
  }

  function h(tag, attrs, children) {
    var node = document.createElement(tag);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        var v = attrs[k];
        if (v == null || v === false) return;
        if (k === "text") node.textContent = v;
        else if (k === "class") node.className = v;
        else if (k.slice(0, 2) === "on") node.addEventListener(k.slice(2), v);
        else node.setAttribute(k, v === true ? "" : v);
      });
    }
    (children || []).forEach(function (c) {
      if (c == null || c === false) return;
      node.appendChild(typeof c === "string" ? document.createTextNode(c) : c);
    });
    return node;
  }

  function $(id) {
    return document.getElementById(id);
  }

  function clear(node) {
    while (node && node.firstChild) node.removeChild(node.firstChild);
    return node;
  }

  function show(node, visible) {
    if (node) node.hidden = !visible;
  }

  // An icon of the design system (#pkg-icons holds one of each ds::icon).
  function icon(name) {
    var tpl = $("pkg-icons");
    var src = tpl && tpl.content ? tpl.content.querySelector('[data-icon="' + name + '"]') : null;
    var svg = src && src.querySelector("svg");
    return svg ? svg.cloneNode(true) : null;
  }

  function api(path, options) {
    options = options || {};
    var headers = { Accept: "application/json" };
    if (TENANT) headers["X-Tenant-ID"] = TENANT;
    if (options.json !== undefined) headers["Content-Type"] = "application/json";
    if (options.contentType) headers["Content-Type"] = options.contentType;
    return fetch(API + path, {
      method: options.method || "GET",
      headers: headers,
      credentials: "same-origin",
      body: options.json !== undefined ? JSON.stringify(options.json) : options.body,
    }).then(function (response) {
      return response.text().then(function (text) {
        var body = null;
        try {
          body = text ? JSON.parse(text) : null;
        } catch (e) {
          body = null;
        }
        return { status: response.status, ok: response.ok, body: body, text: text };
      });
    }, function (e) {
      return { status: 0, ok: false, body: null, text: String(e && e.message ? e.message : e) };
    });
  }

  function failure(res) {
    if (res.status === 401 || res.status === 403) {
      var diag = res.body && res.body.issue && res.body.issue[0] && res.body.issue[0].diagnostics;
      return diag || M("sign-in");
    }
    if (res.body && res.body.issue && res.body.issue[0]) {
      return res.body.issue[0].diagnostics || ("HTTP " + res.status);
    }
    if (res.body && res.body.error) return res.body.error;
    if (!res.status) return res.text || "network";
    return "HTTP " + res.status;
  }

  function when(iso) {
    if (!iso) return "";
    var d = new Date(iso);
    if (isNaN(d.getTime())) return iso;
    try {
      return d.toLocaleString(document.documentElement.lang || undefined, {
        year: "numeric",
        month: "2-digit",
        day: "2-digit",
        hour: "2-digit",
        minute: "2-digit",
      });
    } catch (e) {
      return d.toISOString();
    }
  }

  function day(iso) {
    if (!iso) return "";
    var d = new Date(iso);
    if (isNaN(d.getTime())) return iso;
    try {
      return d.toLocaleDateString(document.documentElement.lang || undefined, { year: "numeric", month: "2-digit", day: "2-digit" });
    } catch (e) {
      return iso.slice(0, 10);
    }
  }

  function duration(from, to) {
    var a = new Date(from).getTime();
    var b = to ? new Date(to).getTime() : Date.now();
    if (isNaN(a) || isNaN(b) || b < a) return "";
    var s = Math.round((b - a) / 1000);
    if (s < 60) return M("duration-s", { s: num(s) });
    return M("duration-m", { m: num(Math.floor(s / 60)), s: num(s % 60) });
  }

  // THE badge (ds::badge): ok / warn / danger always carry their icon.
  function badge(tone, text, kind) {
    var glyph = tone === "ok" ? "check-circle" : tone === "warn" ? "alert" : tone === "danger" ? "x-circle" : null;
    var attrs = { class: "ds-badge ds-badge--" + tone };
    if (kind) attrs["data-kind"] = kind;
    return h("span", attrs, [glyph ? icon(glyph) : null, h("span", { class: "ds-badge__text", text: text })]);
  }

  function stateBadge(status) {
    var tones = { installed: "ok", installing: "info", failed: "danger", cancelled: "muted" };
    return badge(tones[status] || "muted", M("state-" + status), status);
  }

  var JOB_TONES = { queued: "muted", running: "info", succeeded: "ok", "completed-with-errors": "warn", failed: "danger", cancelled: "muted" };
  // A preview that is over: discarded, installed from (consumed) or
  // replaced by a newer preview (superseded). Never continued or offered.
  function closedPreview(job) {
    return !!(job && (job.discardedAt || job.consumedAt || job.supersededAt));
  }
  function jobBadge(status, job) {
    // A preview that is over reads how it ended (muted), whatever its
    // plan's outcome.
    if (job && job.discardedAt) return badge("muted", M("job-discarded"), "discarded");
    if (job && job.consumedAt) return badge("muted", M("job-consumed"), "consumed");
    if (job && job.supersededAt) return badge("muted", M("job-superseded"), "superseded");
    return badge(JOB_TONES[status] || "muted", M("job-" + status), status);
  }
  function kindBadge(kind) {
    return badge(kind === "plan" ? "warn" : kind === "uninstall" ? "muted" : kind === "reindex" ? "info" : "accent", M("job-" + kind), kind);
  }

  function alertBox(tone, title, text, extra) {
    var glyph = tone === "ok" ? "check-circle" : tone === "warn" ? "alert" : tone === "danger" ? "x-circle" : "info";
    return h("div", { class: "ds-alert ds-alert--" + tone, role: tone === "danger" ? "alert" : "status" }, [
      icon(glyph),
      h("div", { class: "ds-alert__body" }, [
        title ? h("p", { class: "ds-alert__title", text: title }) : null,
        text ? h("p", { class: "ds-alert__text", text: text }) : null,
      ].concat(extra || [])),
    ]);
  }

  function button(label, opts) {
    opts = opts || {};
    var cls = "ds-btn" + (opts.variant ? " ds-btn--" + opts.variant : "") + (opts.iconOnly ? " ds-btn--icon" : "");
    var b = h("button", { type: "button", class: cls, onclick: opts.onclick, "aria-label": opts.iconOnly ? label : null, title: opts.iconOnly ? label : null }, [
      opts.icon ? icon(opts.icon) : null,
      opts.iconOnly ? null : h("span", { text: label }),
    ]);
    return b;
  }

  function linkButton(label, href, opts) {
    opts = opts || {};
    var cls = "ds-btn" + (opts.variant ? " ds-btn--" + opts.variant : "") + (opts.iconOnly ? " ds-btn--icon" : "");
    return h("a", { class: cls, href: href, "aria-label": opts.iconOnly ? label : null, title: opts.iconOnly ? label : null }, [
      opts.icon ? icon(opts.icon) : null,
      opts.iconOnly ? null : h("span", { text: label }),
    ]);
  }

  /* Numeric-aware version order; a pre-release sorts below its release. */
  function compareVersions(a, b) {
    function split(v) {
      var i = v.indexOf("-");
      return i < 0 ? [v, null] : [v.slice(0, i), v.slice(i + 1)];
    }
    function dotted(x, y) {
      var xs = x.split("."), ys = y.split(".");
      for (var i = 0; i < Math.max(xs.length, ys.length); i++) {
        var p = xs[i] || "0", q = ys[i] || "0";
        var np = /^\d+$/.test(p), nq = /^\d+$/.test(q);
        var c = np && nq ? Number(p) - Number(q) : np ? -1 : nq ? 1 : p < q ? -1 : p > q ? 1 : 0;
        if (c) return c;
      }
      return 0;
    }
    var sa = split(String(a)), sb = split(String(b));
    var c = dotted(sa[0], sb[0]);
    if (c) return c;
    if (sa[1] === null) return sb[1] === null ? 0 : 1;
    if (sb[1] === null) return -1;
    return dotted(sa[1], sb[1]);
  }

  function packageHref(name, version) {
    return "/ui/packages/" + encodeURIComponent(name) + "/" + encodeURIComponent(version);
  }

  function splitSpec(spec) {
    var i = (spec || "").indexOf("#");
    return i < 0 ? [spec || "", null] : [spec.slice(0, i), spec.slice(i + 1)];
  }

  // A one-line excerpt for list rows (the detail panel has the whole text).
  function short(text) {
    if (!text) return null;
    var t = String(text).replace(/\s+/g, " ").trim();
    return t.length > 110 ? t.slice(0, 108).replace(/\s+\S*$/, "") + "…" : t;
  }

  function countryName(code) {
    if (!code) return "";
    if (code.toLowerCase() === "uv") return M("country-uv");
    try {
      var names = new Intl.DisplayNames([document.documentElement.lang || "en"], { type: "region" });
      var name = names.of(code.toUpperCase());
      if (name && name !== code.toUpperCase()) return name;
    } catch (e) {
      /* fall through */
    }
    return code.toUpperCase();
  }

  function params() {
    return new URLSearchParams(location.search);
  }

  // A link to this page with some query parameters changed (null drops one);
  // same-path links carry no origin and navigate in place (they push).
  function hrefWith(changes) {
    var p = params();
    Object.keys(changes).forEach(function (k) {
      var v = changes[k];
      if (v == null || v === "") p.delete(k);
      else p.set(k, v);
    });
    var s = p.toString();
    return location.pathname + (s ? "?" + s : "");
  }

  // A live filter REPLACES the history entry (DESIGN.md § 6b).
  function replaceParams(changes) {
    try {
      history.replaceState(history.state, "", hrefWith(changes) + location.hash);
    } catch (e) {
      /* ignore */
    }
  }

  function td(label, children, cls) {
    return h("td", { class: cls || null, "data-label": label || null }, children || []);
  }

  function labelsOf(tbody) {
    var table = tbody && tbody.closest("table");
    return table ? Array.prototype.map.call(table.querySelectorAll("thead th"), function (th) { return th.textContent.trim(); }) : [];
  }

  function messageRow(tbody, text, busy) {
    var cols = labelsOf(tbody).length || 1;
    clear(tbody).appendChild(h("tr", { class: "ds-table__empty" }, [
      h("td", { colspan: String(cols) }, [busy ? h("span", { class: "ds-spinner", "aria-hidden": "true" }) : null, busy ? " " : null, text]),
    ]));
  }

  function primaryCell(label, link, subs) {
    return td(label, [link].concat((subs || []).filter(Boolean).map(function (s) {
      return typeof s === "string" ? h("span", { class: "ds-cell-sub ds-trunc", title: s, text: s }) : s;
    })), "ds-primary-cell");
  }

  // The list card's foot: pagination (ds::pagination markup) or nothing.
  function footOf(root) {
    var card = root.closest(".ds-pg-list__card");
    return card ? card.querySelector(".ds-pg-foot") : null;
  }

  function pager(summary, prev, next) {
    function side(target, label, rel, glyphFirst) {
      var parts = glyphFirst ? [icon("chevron-left"), h("span", { text: label })] : [h("span", { text: label }), icon("arrow-right")];
      if (target == null) return h("span", { class: "ds-btn ds-btn--disabled", "aria-disabled": "true" }, parts);
      if (typeof target === "string") return h("a", { class: "ds-btn", href: target, rel: rel }, parts);
      return h("button", { type: "button", class: "ds-btn", onclick: target }, parts);
    }
    return h("nav", { class: "ds-pagination", "aria-label": M("pagination") }, [
      h("span", { class: "ds-pagination__summary", text: summary }),
      h("span", { class: "ds-pagination__links" }, [side(prev, M("page-prev"), "prev", true), side(next, M("page-next"), "next", false)]),
    ]);
  }

  // Polls of the page on screen; stopped when it leaves (in-place
  // navigation), so nothing keeps polling for a page that is gone.
  var activeStops = [];
  function stopAllPolls() {
    var stops = activeStops;
    activeStops = [];
    stops.forEach(function (stop) { stop(); });
  }

  function pollJob(id, onUpdate) {
    var stopped = false;
    var stop = function () { stopped = true; };
    activeStops.push(stop);
    function tick() {
      if (stopped) return;
      api("/jobs/" + encodeURIComponent(id)).then(function (res) {
        if (stopped) return;
        if (!res.ok || !res.body) {
          onUpdate(null, failure(res));
          return;
        }
        onUpdate(res.body, null);
        var s = res.body.status;
        if (s === "queued" || s === "running") setTimeout(tick, 1000);
      });
    }
    tick();
    return stop;
  }

  function finished(job) {
    return job && job.status !== "queued" && job.status !== "running";
  }

  function sum(obj) {
    return Object.keys(obj || {}).reduce(function (a, k) {
      return a + (obj[k] || 0);
    }, 0);
  }

  function installs(action) {
    return action && (action.kind === "install" || action.kind === "reinstall" || action.kind === "upgrade");
  }

  function fillFacts(dl, rows) {
    clear(dl);
    rows.forEach(function (r) {
      if (r[1] == null || r[1] === "") return;
      dl.appendChild(h("div", { class: "ds-detail__field" }, [h("dt", { text: r[0] }), h("dd", null, [r[1]])]));
    });
  }

  function setMeter(meter, done, total, text) {
    if (!meter) return;
    var bar = meter.querySelector("progress");
    var pct = total ? Math.min(100, Math.round((done / total) * 100)) : 0;
    if (bar) {
      bar.value = pct;
      bar.setAttribute("aria-valuenow", String(pct));
    }
    var value = meter.querySelector(".ds-meter__value");
    if (value) value.textContent = text;
  }

  /* ------------------------------------------------- search index rebuild */

  // The endpoint's search index after a SearchParameter change. The server
  // tracks which resource types it left stale ("pending": types with stored
  // resources whose SearchParameters changed since their last rebuild) and
  // reports them on GET $reindex-status with the current rebuild, if any.
  // The page head shows "Rebuild index (N types)" beside "Install package"
  // only while something is pending (an info button opens what and why); a
  // click starts a rebuild of exactly those types (POST $reindex,
  // pending=true) and the button turns into the rebuild's progress in
  // place. The state is the server's, asked on every page render, so a
  // running rebuild shows after a reload, in another browser or for another
  // user; a second start is refused (409 reindex_running) and followed.
  function fhirFetch(path, method, json) {
    var headers = { Accept: "application/fhir+json" };
    if (method === "POST") headers.Prefer = "respond-async";
    if (json) headers["Content-Type"] = "application/fhir+json";
    if (TENANT) headers["X-Tenant-ID"] = TENANT;
    return fetch(FHIR_BASE + path, { method: method || "GET", headers: headers, credentials: "same-origin", body: json ? JSON.stringify(json) : undefined }).then(function (r) {
      return r.text().then(function (text) {
        var body = null;
        try { body = text ? JSON.parse(text) : null; } catch (e) { body = null; }
        return { ok: r.ok, status: r.status, body: body };
      });
    }, function (e) {
      return { ok: false, status: 0, body: null, error: String(e) };
    });
  }

  function value(p) {
    if (!p) return null;
    var keys = ["valueString", "valueCode", "valueInteger", "valueDecimal", "valueDateTime", "valueInstant", "valueUri", "valueBoolean"];
    for (var i = 0; i < keys.length; i++) if (p[keys[i]] != null) return p[keys[i]];
    return null;
  }

  function parts(p, name) {
    return ((p && (p.parameter || p.part)) || []).filter(function (x) { return x && x.name === name; });
  }

  function param(body, name) {
    return value(parts(body, name)[0]);
  }

  function progressOf(body) {
    var errors = parts(body, "error").map(function (x) {
      return { retryable: param(x, "retryable") === true, message: param(x, "message") };
    });
    return {
      id: param(body, "jobId"), status: param(body, "status"), total: Number(param(body, "total") || 0),
      processed: Number(param(body, "processed") || 0), errorCount: Number(param(body, "errorCount") || 0),
      startedAt: param(body, "startedAt"), completedAt: param(body, "completedAt"), errorMessage: param(body, "errorMessage"),
      errors: errors,
    };
  }

  // The `pending` parameter: {resources, since, types: [{type, resources}],
  // reasons: [{package, kind, count, codes}]}, or null when nothing is.
  function pendingOf(body) {
    var p = parts(body, "pending")[0];
    if (!p) return null;
    var types = parts(p, "type").map(function (t) {
      return { type: param(t, "resourceType"), resources: Number(param(t, "resources") || 0) };
    });
    if (!types.length) return null;
    return {
      resources: Number(param(p, "resources") || 0),
      since: param(p, "since"),
      types: types,
      reasons: parts(p, "reason").map(function (r) {
        return { package: param(r, "package"), kind: param(r, "kind"), count: Number(param(r, "count") || 0), codes: parts(r, "code").map(value) };
      }),
    };
  }

  function running(p) {
    return !!(p && p.id && (p.status === "queued" || p.status === "inprogress"));
  }

  function toast(text) {
    if (window.HM && window.HM.toast) window.HM.toast(text, 4000);
  }

  // What is pending for one package (`name#version`): the SearchParameters
  // its reasons count, or 0.
  function pendingFor(pending, spec) {
    return ((pending && pending.reasons) || []).filter(function (r) { return r.package === spec; }).reduce(function (a, r) { return a + r.count; }, 0);
  }

  // Tells the topbar activity chip to refresh now (a job started, ended or
  // was cancelled) instead of at its next poll.
  function activityPing() {
    try {
      document.body.dispatchEvent(new CustomEvent("hm:activity", { bubbles: true }));
    } catch (e) {
      /* ignore */
    }
  }

  // A rebuild's scope in a few words: "Whole endpoint", "Patient,
  // Observation" or "Patient, Observation …(+5)".
  function reindexScope(types) {
    if (!types || !types.length) return M("reindex-scope-all");
    if (types.length <= 2) return types.join(", ");
    return M("reindex-scope-more", { types: types.slice(0, 2).join(", "), more: num(types.length - 2) });
  }

  // A rebuild job (a $reindex-status Parameters body, or one `job` of the
  // history) in the shape of a package job row, plus its own facts.
  function reindexJobOf(body) {
    var scope = parts(body, "scopeType").map(value);
    var errorCount = Number(param(body, "errorCount") || 0);
    var legacy = { queued: "queued", inprogress: "running", completed: errorCount ? "completed-with-errors" : "succeeded", failed: "failed", cancelled: "cancelled" };
    var cleared = parts(body, "cleared")[0];
    return {
      id: param(body, "jobId"),
      kind: "reindex",
      status: param(body, "jobStatus") || legacy[param(body, "status")] || "failed",
      mode: param(body, "mode") || (scope.length ? "types" : "whole"),
      scopeTypes: scope,
      package: reindexScope(scope),
      resourcesDone: Number(param(body, "processed") || 0),
      resourcesTotal: Number(param(body, "total") || 0),
      entries: Number(param(body, "entriesCreated") || 0),
      errors: errorCount,
      omitted: Number(param(body, "errorsOmitted") || 0),
      createdAt: param(body, "createdAt") || param(body, "startedAt"),
      startedAt: param(body, "startedAt"),
      finishedAt: param(body, "completedAt"),
      startedBy: param(body, "startedBy"),
      cancelledBy: param(body, "cancelledBy"),
      interrupted: param(body, "interrupted") === true,
      errorCode: param(body, "errorCode"),
      errorMessage: param(body, "errorMessage"),
      types: parts(body, "type").map(function (t) {
        return {
          type: param(t, "resourceType"), status: param(t, "status"), total: Number(param(t, "total") || 0),
          processed: Number(param(t, "processed") || 0), entries: Number(param(t, "entries") || 0),
          errors: Number(param(t, "errorCount") || 0), startedAt: param(t, "startedAt"), finishedAt: param(t, "completedAt"),
        };
      }),
      cleared: cleared ? { tenant: param(cleared, "tenant") === true, types: parts(cleared, "resourceType").map(value) } : null,
      problems: parts(body, "error").map(function (e) {
        var retry = param(e, "retryable") === true;
        var type = param(e, "resourceType");
        return {
          code: param(e, "code") || (retry ? "storage_error" : "reindex_resource_rejected"),
          details: { resourceType: type }, message: param(e, "message") || "", package: "",
          resource: type + "/" + param(e, "resourceId"), retryable: retry,
        };
      }),
    };
  }

  // The page head's control. `onChange(pending)` hears every new state
  // (null when nothing is pending); `hooks.openJob(id, trigger)` opens a
  // rebuild's record ("View job" beside the progress).
  function makeReindexHead(onChange, hooks) {
    hooks = hooks || {};
    var wrap = $("pkg-reindex");
    var start = $("pkg-reindex-start");
    var why = $("pkg-reindex-why");
    var pop = $("pkg-reindex-pop");
    var meter = $("pkg-reindex-progress");
    var notice = $("pkg-reindex-notice");
    var viewJob = $("pkg-reindex-view");
    var currentId = null;
    var timer = null;
    var stopped = false;
    var last = null;
    var waiters = [];
    activeStops.push(function () { stopped = true; clearTimeout(timer); });

    function alive() {
      return !stopped && wrap && wrap.isConnected;
    }

    function settled(pending) {
      last = pending;
      var w = waiters;
      waiters = [];
      w.forEach(function (fn) { fn(pending); });
      if (onChange) onChange(pending);
    }

    function hide() {
      show(wrap, false);
      if (pop && pop.hidePopover && pop.matches(":popover-open")) pop.hidePopover();
    }

    function reasonText(r) {
      var who = r.package || M("reindex-reason-direct");
      var codes = r.codes.slice(0, 6).join(", ") + (r.codes.length > 6 ? ", …" : "");
      return M("reindex-reason-" + (r.kind || "changed"), { who: who, count: num(r.count), codes: codes });
    }

    function fillPop(pending) {
      if (!pop) return;
      clear(pop);
      pop.appendChild(h("p", { class: "ds-alert__title", text: M("reindex-pop-title", { count: num(pending.resources) }) }));
      pop.appendChild(h("p", { class: "ds-muted", text: M("reindex-pop-text") }));
      pop.appendChild(h("dl", { class: "ds-summary-list ds-dl ds-dl--dense", "data-reindex-types": "" }, pending.types.map(function (t) {
        return h("div", { class: "ds-dl__row" }, [h("dt", { class: "ds-mono", text: t.type }), h("dd", { class: "ds-num", text: M("reindex-pop-count", { count: num(t.resources) }) })]);
      })));
      if (pending.reasons.length) {
        pop.appendChild(h("ul", { class: "ds-stack ds-gap-xs", "data-reindex-reasons": "" }, pending.reasons.map(function (r) {
          return h("li", { text: reasonText(r) });
        })));
      }
    }

    function idle(pending) {
      clearTimeout(timer);
      if (!pending) {
        hide();
        return;
      }
      var n = pending.types.length;
      start.lastChild.textContent = n === 1 ? M("reindex-head-one") : M("reindex-head", { count: num(n) });
      start.title = pending.types.map(function (t) { return t.type + " · " + num(t.resources); }).join("\n");
      fillPop(pending);
      show(meter, false);
      currentId = null;
      show(viewJob, false);
      show(start, true);
      show(why, true);
      show(wrap, true);
    }

    function progress(p) {
      if (pop && pop.hidePopover && pop.matches(":popover-open")) pop.hidePopover();
      show(start, false);
      show(why, false);
      var known = p && p.total > 0 && p.status !== "queued";
      var bar = meter.querySelector("progress");
      if (known) {
        bar.classList.remove("ds-meter__bar--busy");
        var pct = Math.min(100, Math.round((p.processed / p.total) * 100));
        bar.value = pct;
        bar.setAttribute("aria-valuenow", String(pct));
      } else {
        bar.classList.add("ds-meter__bar--busy");
        bar.removeAttribute("value");
      }
      meter.querySelector(".ds-meter__value").textContent = known ? M("reindex-progress", { done: num(p.processed), total: num(p.total) }) : "…";
      show(meter, true);
      currentId = p && p.id ? p.id : null;
      show(viewJob, !!currentId && !!hooks.openJob);
      show(wrap, true);
    }

    function failed(problem, retry) {
      if (!notice) return;
      clear(notice);
      var again = button(window.HfsExplain ? window.HfsExplain.message("reindex-again") : M("reindex-label"), {
        icon: "arrow-right",
        onclick: function () { clear(notice); show(notice, false); kickoff(); },
      });
      if (window.HfsExplain) {
        window.HfsExplain.render(notice, [problem], { context: "rest", actions: function () { return retry ? [again] : []; } });
      } else {
        notice.appendChild(alertBox("danger", problem.message || "", "", retry ? [again] : []));
      }
      show(notice, true);
    }

    function ended(p) {
      if (p.status === "completed") {
        toast(M("reindex-done", { count: num(p.processed), duration: duration(p.startedAt, p.completedAt) }) +
          (p.errorCount ? " " + M("reindex-done-errors", { errors: num(p.errorCount) }) : ""));
      } else if (p.status === "cancelled") {
        toast(M("reindex-cancelled", { done: num(p.processed), total: num(p.total) }));
      } else {
        // Failed: explained, with "Rebuild again" (what is still pending
        // is what a retry rebuilds).
        failed({ code: "reindex_failed", details: {}, message: p.errorMessage || "", package: "", resource: "" }, true);
      }
      currentId = null;
      show(viewJob, false);
      activityPing();
      if (hooks.onEnded) hooks.onEnded(p);
      refresh();
    }

    function follow(id) {
      clearTimeout(timer);
      if (!alive()) return;
      fhirFetch("/$reindex-status/" + encodeURIComponent(id)).then(function (res) {
        if (!alive()) return;
        if (!res.ok || !res.body) {
          failed({ code: "unknown", details: {}, message: M("request-failed", { detail: res.error || "HTTP " + res.status }), package: "", resource: "" }, true);
          refresh();
          return;
        }
        var p = progressOf(res.body);
        if (running(p)) {
          progress(p);
          timer = setTimeout(function () { follow(id); }, 1000);
        } else ended(p);
      });
    }

    function kickoff() {
      if (notice) show(notice, false);
      progress(null);
      fhirFetch("/$reindex", "POST", { resourceType: "Parameters", parameter: [{ name: "pending", valueBoolean: true }] }).then(function (res) {
        if (!alive()) return;
        var id = res.body && param(res.body, "jobId");
        if (res.ok && id) {
          activityPing();
          if (hooks.onStarted) hooks.onStarted(id);
          return follow(id);
        }
        if (res.ok) return refresh();
        var problems = res.body && res.body.resourceType === "OperationOutcome" && window.HfsExplain ? window.HfsExplain.fromOutcome(res.body, res.status) : [];
        var other = problems.filter(function (p) { return p.code === "reindex_running"; })[0];
        if (other && other.details && other.details.jobId) {
          toast(M("reindex-running-elsewhere"));
          return follow(other.details.jobId);
        }
        var problem = problems[0] || { code: "unknown", details: {}, message: M("request-failed", { detail: res.error || "HTTP " + res.status }) };
        failed(Object.assign({ package: "", resource: "" }, problem), res.status === 0 || res.status >= 500 || (window.HfsExplain && window.HfsExplain.retryable(problem.code)));
        refresh();
      });
    }

    // Asks the server: a running rebuild shows its progress, else the
    // pending types (or nothing).
    function refresh() {
      clearTimeout(timer);
      if (!alive()) return Promise.resolve(null);
      return fhirFetch("/$reindex-status").then(function (res) {
        if (!alive()) return null;
        var body = res.ok ? res.body : null;
        var p = body ? progressOf(body) : null;
        var pending = body ? pendingOf(body) : null;
        if (running(p)) follow(p.id);
        else idle(pending);
        settled(pending);
        return pending;
      });
    }

    // The info button anchors the popover under itself (top layer, kept
    // inside the viewport).
    if (pop && why) {
      pop.addEventListener("toggle", function (e) {
        if (e.newState !== "open") return;
        var r = why.getBoundingClientRect();
        var w = pop.offsetWidth;
        var left = Math.max(8, Math.min(r.right - w, window.innerWidth - w - 8));
        pop.style.inset = "auto";
        pop.style.left = left + "px";
        pop.style.top = (r.bottom + 6) + "px";
      });
    }
    if (start) start.addEventListener("click", kickoff);
    if (viewJob) {
      viewJob.addEventListener("click", function () {
        if (currentId && hooks.openJob) hooks.openJob(currentId, viewJob);
      });
    }

    if (wrap) refresh();
    return {
      refresh: refresh,
      // The latest pending state, once the server has answered.
      pending: function () {
        return new Promise(function (resolve) {
          if (last !== null || !wrap) resolve(last);
          else waiters.push(resolve);
        });
      },
      focus: function () {
        if (start && !start.hidden && wrap && !wrap.hidden) start.focus();
      },
    };
  }

  // The install result's note after SearchParameters were written: only
  // when the server reports pending types (existing data to rebuild).
  function reindexNotice(container, count, head, close) {
    var slot = h("div", { "data-reindex-notice": "" });
    slot.hidden = true;
    container.appendChild(slot);
    head.refresh().then(function (pending) {
      if (!slot.isConnected || !pending) return;
      var go = button(M("reindex-sp-notice-go"), {
        variant: "ghost",
        icon: "arrow-right",
        onclick: function () {
          // The dialog closes after its fade and returns focus to its
          // trigger; the head button takes it after that.
          var dialog = slot.closest("dialog");
          if (dialog) {
            dialog.addEventListener("close", function () {
              setTimeout(head.focus, 0);
              // A dialog opened from a link has no trigger: the shell hands
              // focus back to the body; take it from there.
              setTimeout(function () { if (document.activeElement === document.body) head.focus(); }, 200);
            }, { once: true });
          }
          close();
          if (!dialog) head.focus();
        },
      });
      go.setAttribute("data-reindex-go", "");
      slot.appendChild(alertBox("info", "", M("reindex-sp-notice", { count: num(count) }), [h("div", { class: "ds-cluster ds-gap-sm" }, [go])]));
      slot.hidden = false;
      container.hidden = false;
    });
  }

  /* ------------------------------------------------- one rebuild job */

  // The record of one $reindex job (#pkg-reindex-job): badges, facts,
  // progress while it runs (polled), the per-type table, what it marked up
  // to date, its errors grouped by cause and "Cancel" while it runs.
  function makeReindexJob(hooks) {
    var dialog = $("pkg-reindex-job");
    if (!dialog) return { open: function () {}, cancel: function () { return Promise.resolve(false); } };
    var badges = $("pkg-rj-badges");
    var meterBox = $("pkg-rj-meter");
    var problem = $("pkg-rj-problem");
    var facts = $("pkg-rj-facts");
    var types = $("pkg-rj-types");
    var cleared = $("pkg-rj-cleared");
    var errorsBox = $("pkg-rj-errors");
    var explain = $("pkg-rj-explain");
    var cancelBtn = $("pkg-rj-cancel");
    var shown = null;
    var timer = null;
    var token = 0;

    function modeLabel(mode) {
      var text = M("reindex-mode-" + mode);
      return text === "reindex-mode-" + mode ? mode : text;
    }

    function typeBadge(status) {
      var tones = { pending: "muted", running: "info", completed: "ok", failed: "danger", cancelled: "muted" };
      return badge(tones[status] || "muted", M("reindex-type-" + status), status);
    }

    function clearedText(job) {
      if (!finished(job)) return M("reindex-cleared-running");
      if (job.cleared && job.cleared.tenant) return M("reindex-cleared-all");
      if (job.cleared && job.cleared.types.length) return M("reindex-cleared-types", { types: job.cleared.types.join(", ") });
      if (["range", "since", "resources", "clear", "metadata"].indexOf(job.mode) >= 0) return M("reindex-cleared-partial");
      return M("reindex-cleared-none");
    }

    function render(job) {
      shown = job;
      var running = !finished(job);
      clear(badges).appendChild(kindBadge("reindex"));
      badges.appendChild(jobBadge(job.status, job));
      if (job.interrupted) badges.appendChild(badge("warn", M("job-interrupted"), "interrupted"));

      setMeter(meterBox, job.resourcesDone, job.resourcesTotal, job.resourcesTotal ? M("reindex-progress", { done: num(job.resourcesDone), total: num(job.resourcesTotal) }) : "…");
      show(meterBox, running);

      clear(problem);
      if (job.status === "failed") {
        var code = job.errorCode || (job.interrupted ? "reindex_interrupted" : "reindex_failed");
        var p = { code: code, details: {}, message: job.errorMessage || "", package: "", resource: "" };
        if (window.HfsExplain) window.HfsExplain.render(problem, [p], { context: "rest" });
        else problem.appendChild(alertBox("danger", job.errorMessage || "", ""));
      }
      show(problem, job.status === "failed");

      fillFacts(facts, [
        [M("reindex-fact-scope"), h("span", { text: job.scopeTypes.length ? job.scopeTypes.join(", ") : M("reindex-scope-all") })],
        [M("reindex-fact-mode"), h("span", { text: modeLabel(job.mode) })],
        [M("reindex-fact-started-by"), h("span", { text: job.startedBy || M("reindex-by-server") })],
        [M("reindex-fact-created"), h("span", { text: when(job.createdAt) })],
        [M("reindex-fact-finished"), job.finishedAt ? h("span", { text: when(job.finishedAt) }) : null],
        [M("reindex-fact-duration"), h("span", { text: duration(job.startedAt || job.createdAt, job.finishedAt) || "—" })],
        [M("reindex-fact-resources"), h("span", { class: "ds-num", text: num(job.resourcesDone) + " / " + num(job.resourcesTotal) })],
        [M("reindex-fact-entries"), h("span", { class: "ds-num", text: num(job.entries) })],
        [M("reindex-fact-errors"), h("span", { class: "ds-num", text: num(job.errors) })],
        [M("reindex-fact-cancelled-by"), job.cancelledBy ? h("span", { text: job.cancelledBy }) : null],
        [M("reindex-fact-id"), h("code", { class: "ds-mono", text: job.id })],
      ]);

      clear(types);
      var L = labelsOf(types);
      if (!job.types.length) messageRow(types, running ? M("detail-loading") : "—", running);
      job.types.forEach(function (t) {
        types.appendChild(h("tr", { "data-type": t.type }, [
          td(L[0], [h("code", { class: "ds-mono", text: t.type })], "ds-primary-cell"),
          td(L[1], [typeBadge(t.status)]),
          td(L[2], [h("span", { text: num(t.processed) + " / " + num(t.total) })], "num ds-num"),
          td(L[3], [h("span", { text: num(t.entries) })], "num ds-num"),
          td(L[4], [t.errors ? badge("danger", num(t.errors), "errors") : h("span", { class: "ds-muted", text: "0" })], "num ds-num"),
          td(L[5], [h("span", { text: t.startedAt ? duration(t.startedAt, t.finishedAt) : "—" })], "ds-nowrap"),
        ]));
      });

      clear(cleared).appendChild(h("p", { class: "ds-muted", "data-reindex-cleared": "", text: clearedText(job) }));

      clear(explain);
      if (job.problems.length) {
        if (window.HfsExplain) window.HfsExplain.render(explain, job.problems, { context: "rest" });
        else job.problems.forEach(function (p) { explain.appendChild(alertBox("danger", p.resource, p.message)); });
        if (job.omitted) explain.appendChild(h("p", { class: "ds-field__hint", text: M("reindex-errors-omitted", { count: num(job.omitted) }) }));
      }
      show(errorsBox, job.problems.length > 0);

      cancelBtn.disabled = false;
      show(cancelBtn, running);
    }

    function load(id, mine) {
      clearTimeout(timer);
      fhirFetch("/$reindex-status/" + encodeURIComponent(id)).then(function (res) {
        if (mine !== token || !dialog.open) return;
        if (!res.ok || !res.body) {
          clear(problem).appendChild(alertBox("danger", res.status === 404 ? M("reindex-not-found") : M("request-failed", { detail: res.error || "HTTP " + res.status }), ""));
          show(problem, true);
          return;
        }
        var job = reindexJobOf(res.body);
        var was = shown && !finished(shown);
        render(job);
        if (!finished(job)) timer = setTimeout(function () { load(id, mine); }, 1000);
        else if (was && hooks.onChanged) hooks.onChanged();
      });
    }

    function cancel(job) {
      return fhirFetch("/$reindex-status/" + encodeURIComponent(job.id), "DELETE").then(function (res) {
        if (res.ok) toast(M("reindex-cancel-requested"));
        else toast(M("reindex-cancel-failed", { detail: failure(res) }));
        activityPing();
        if (hooks.onChanged) hooks.onChanged();
        return res.ok;
      });
    }

    cancelBtn.addEventListener("click", function () {
      if (!shown) return;
      cancelBtn.disabled = true;
      cancel(shown).then(function () {
        if (shown) load(shown.id, token);
      });
    });
    dialog.addEventListener("close", function () {
      token++;
      clearTimeout(timer);
      shown = null;
      replaceParams({ reindex: null });
    });
    activeStops.push(function () { token++; clearTimeout(timer); });

    return {
      open: function (id, trigger) {
        token++;
        shown = null;
        clear(badges);
        clear(facts);
        clear(explain);
        clear(cleared);
        show(errorsBox, false);
        show(problem, false);
        show(meterBox, false);
        show(cancelBtn, false);
        messageRow(types, M("detail-loading"), true);
        replaceParams({ reindex: id });
        if (!dialog.open) {
          if (window.HfsDialog) window.HfsDialog.open(dialog, trigger || null);
          else if (dialog.showModal) dialog.showModal();
        }
        load(id, token);
      },
      cancel: cancel,
    };
  }

  /* --------------------------------------------------------- remove */

  // The shared remove dialog (partials/packages-remove-dialog.html): names
  // the dependents (removal is refused while any exist), a typed-name
  // confirmation, then the uninstall job's progress.
  function makeRemove(hooks) {
    var dialog = $("pkg-remove-dialog");
    if (!dialog) return { open: function () {} };
    var title = $("pkg-remove-dialog-title");
    var input = $("pkg-remove-input");
    var label = $("pkg-remove-label");
    var submit = $("pkg-remove-submit");
    var blocked = $("pkg-remove-blocked");
    var status = $("pkg-remove-status");
    var error = $("pkg-remove-error");
    var form = $("pkg-remove-form");
    var target = null;

    function busy(text, spinning) {
      status.querySelector("[data-busy-label]").textContent = text;
      status.querySelector(".ds-spinner").hidden = !spinning;
      show(status, true);
    }

    function open(pkg, trigger) {
      target = pkg;
      title.textContent = M("remove-title", { package: pkg.name + "#" + pkg.version });
      label.textContent = M("remove-confirm", { name: pkg.name });
      input.setAttribute("placeholder", pkg.name);
      input.value = "";
      submit.disabled = true;
      show(error, false);
      show(status, false);
      var deps = pkg.dependents || [];
      clear(blocked);
      if (deps.length) blocked.appendChild(alertBox("warn", M("remove-blocked", { packages: deps.join(", ") }), ""));
      show(blocked, deps.length > 0);
      input.disabled = deps.length > 0;
      if (window.HfsDialog) window.HfsDialog.open(dialog, trigger);
      else if (dialog.showModal) dialog.showModal();
      if (!deps.length) setTimeout(function () { input.focus(); }, 0);
    }

    input.addEventListener("input", function () {
      submit.disabled = !target || input.value.trim() !== target.name;
    });
    form.addEventListener("submit", function (e) {
      e.preventDefault();
      if (!target || input.value.trim() !== target.name) return;
      var pkg = target;
      submit.disabled = true;
      input.disabled = true;
      show(error, false);
      busy(M("removing"), true);
      api("/" + encodeURIComponent(pkg.name) + "/" + encodeURIComponent(pkg.version) + "?wait=20", { method: "DELETE" }).then(function (res) {
        if (!res.body || !res.body.id) {
          show(status, false);
          clear(error).appendChild(alertBox("danger", M("request-failed", { detail: failure(res) }), ""));
          show(error, true);
          input.disabled = false;
          return;
        }
        pollJob(res.body.id, function (job, err) {
          if (err) {
            show(status, false);
            clear(error).appendChild(alertBox("danger", M("request-failed", { detail: err }), ""));
            show(error, true);
            return;
          }
          if (!finished(job)) {
            // Package jobs run one at a time: say so while this one waits.
            busy(job.status === "queued" ? M("removing") + " " + M("job-queued") : M("removing") + " " + M("progress-resources", { done: num(job.resourcesDone), total: num(job.resourcesTotal) }), true);
            return;
          }
          var r = job.result || {};
          if (job.status === "failed") {
            show(status, false);
            clear(error).appendChild(alertBox("danger", M("result-failed", { detail: r.error || "" }), ""));
            show(error, true);
            return;
          }
          busy(M("removed", { deleted: num(sum(r.deleted)), kept: num((r.keptShared || 0) + (r.keptPreexisting || 0)) }), false);
          setTimeout(function () {
            if (window.HfsDialog) window.HfsDialog.close(dialog, { force: true });
            else dialog.close();
            if (hooks.onRemoved) hooks.onRemoved(pkg);
          }, 900);
        });
      });
    });
    return { open: open };
  }

  /* ---------------------------------------------------------- wizard */

  var STEPS = ["plan", "options", "confirm", "progress", "result"];

  function makeWizard(hooks) {
    var dialog = $("pkg-wizard");
    if (!dialog) return null;
    var title = $("pkg-wizard-title");
    var form = $("pkg-wizard-form");
    var stepsNav = dialog.querySelector("[data-wizard-steps]");
    var btn = {
      cancel: $("pkg-wz-cancel"),
      discard: $("pkg-wz-discard"),
      back: $("pkg-wz-back"),
      stop: $("pkg-wz-stop"),
      report: $("pkg-wz-report"),
      next: $("pkg-wz-next"),
    };
    var versionSelect = $("pkg-wz-version");
    var planCounter = 0;
    var state = fresh();
    var current = "plan";

    function fresh() {
      return { name: null, version: null, plan: null, planned: null, skip: {}, job: null, stop: null, report: null, mode: "install", busy: false, uninstall: false, planSeq: 0, resumed: false, discarded: false, planJob: null };
    }

    function spec() {
      return state.version ? state.name + "#" + state.version : state.name;
    }

    function options() {
      var data = new FormData(form);
      return {
        includeDependencies: !!data.get("includeDependencies"),
        includeExamples: !!data.get("includeExamples"),
        mode: data.get("mode") || "upgrade",
        dependencyPolicy: data.get("dependencyPolicy") || "newer",
        terminology: data.get("terminology") || "auto",
        skip: Object.keys(state.skip).filter(function (k) {
          return state.skip[k];
        }).sort(),
      };
    }

    function setOptions(o) {
      if (!o) return;
      function radio(name, value) {
        var el = form.querySelector('input[name="' + name + '"][value="' + value + '"]');
        if (el) el.checked = true;
      }
      var deps = form.querySelector('input[name="includeDependencies"]');
      var ex = form.querySelector('input[name="includeExamples"]');
      if (deps && o.includeDependencies != null) deps.checked = !!o.includeDependencies;
      if (ex && o.includeExamples != null) ex.checked = !!o.includeExamples;
      if (o.mode) radio("mode", o.mode);
      if (o.dependencyPolicy) radio("dependencyPolicy", o.dependencyPolicy);
      if (o.terminology) radio("terminology", o.terminology);
      state.skip = {};
      (o.skip || []).forEach(function (s) { state.skip[s] = true; });
    }

    function optionsKey() {
      var o = options();
      return JSON.stringify([spec(), o.includeDependencies, o.includeExamples, o.mode, o.dependencyPolicy, o.terminology, o.skip]);
    }

    function step(name) {
      current = name;
      if (name !== "progress" && name !== "result") planStep(null);
      var cur = STEPS.indexOf(name);
      STEPS.forEach(function (s, idx) {
        show($("pkg-wz-" + s), s === name);
      });
      if (stepsNav) {
        show(stepsNav, !state.uninstall);
        Array.prototype.forEach.call(stepsNav.querySelectorAll(".ds-steps__step"), function (li, idx) {
          var st = idx < cur ? "done" : idx === cur ? "current" : "todo";
          li.className = "ds-steps__step ds-steps__step--" + st;
          var b = li.querySelector("[data-wizard-go]");
          if (b) {
            if (idx === cur) b.setAttribute("aria-current", "step");
            else b.removeAttribute("aria-current");
            b.disabled = !(idx < cur && cur <= 2 && !state.busy);
          }
        });
      }
      buttons();
    }

    function buttons() {
      var running = state.job && !finished(state.job);
      show(btn.back, current === "options" || current === "confirm");
      show(btn.stop, current === "progress" && !!running && !state.uninstall);
      // A preview opened from the Jobs view / the notice can be discarded
      // from any step before the install starts.
      if (btn.discard) {
        show(btn.discard, state.resumed && !state.discarded && !!state.planJob && finished(state.planJob) && (current === "plan" || current === "options" || current === "confirm"));
        btn.discard.disabled = state.busy;
      }
      show(btn.report, current === "result" && !!state.report);
      btn.cancel.querySelector("span").textContent = current === "progress" || current === "result" ? M("close") : M("cancel");
      var label = "";
      var enabled = !state.busy;
      if (current === "plan") {
        label = M("next-options");
        enabled = enabled && !!(state.plan && state.plan.plan) && !state.plan.blocked && !state.discarded;
      } else if (current === "options") {
        label = M("next-confirm");
      } else if (current === "confirm") {
        var n = installCount();
        label = n === 1 ? M("confirm-install-one", { resources: num(resourceCount()) }) : M("confirm-install", { packages: num(n), resources: num(resourceCount()) });
        enabled = enabled && n > 0 && state.planned === optionsKey() && !(state.plan && state.plan.blocked);
      } else if (current === "result") {
        label = state.uninstall ? M("close") : M("view-installed");
      }
      show(btn.next, !!label);
      btn.next.querySelector("span").textContent = label;
      btn.next.disabled = !enabled;
    }

    function installOrder() {
      var plan = state.plan && state.plan.plan;
      if (!plan) return [];
      var byKey = {};
      (plan.nodes || []).forEach(function (n) {
        byKey[n.version ? n.name + "#" + n.version : n.name] = n;
      });
      return (plan.installOrder || []).map(function (k) { return byKey[k]; }).filter(function (n) {
        return n && installs(n.action);
      });
    }

    function installCount() {
      return installOrder().length;
    }

    function resourceCount() {
      var t = (state.plan && state.plan.totals) || {};
      return (t.hfs || 0) + (t.hts || 0);
    }

    function openShell(name, version) {
      if (state.stop) state.stop();
      state = fresh();
      state.name = name;
      state.version = version;
      form.reset();
      setTitle();
      clear($("pkg-wz-tree"));
      clear($("pkg-wz-counts"));
      clear($("pkg-wz-explain"));
      show($("pkg-wz-plan-error"), false);
      if (!dialog.open) {
        if (window.HfsDialog) window.HfsDialog.open(dialog, document.activeElement);
        else if (dialog.showModal) dialog.showModal();
      }
    }

    function setTitle() {
      var key = state.uninstall ? "wizard-removing" : current === "progress" || current === "result" ? "wizard-installing" : "wizard-heading";
      title.textContent = M(key, { package: spec() || "" });
    }

    // "Preview again": a new plan job (the discarded one stays discarded).
    function previewAgainButton() {
      return button(window.HfsExplain.message("preview-again"), { icon: "arrow-right", onclick: function () {
        state.discarded = false;
        state.resumed = false;
        runPlan();
      } });
    }

    function planError(text, job, problems) {
      state.busy = false;
      show($("pkg-wz-plan-busy"), false);
      show($("pkg-wz-confirm-busy"), false);
      var box = clear($("pkg-wz-plan-error"));
      var coded = problems || (job && (job.errors || []).filter(function (e) { return e.code; }));
      if (coded && coded.length && window.HfsExplain) {
        // Explained: what failed, why, what to do — and "Try again" when the
        // cause is an outage.
        window.HfsExplain.render(box, coded, {
          context: "package",
          version: job && job.fhirVersion,
          actions: function (g) {
            if (/^preview_(discarded|consumed|superseded)$/.test(g.code)) return [previewAgainButton()];
            return g.retryable ? [button(window.HfsExplain.message("retry-plan"), { icon: "arrow-right", onclick: function () { runPlan(); } })] : [];
          },
        });
      } else {
        box.appendChild(alertBox("danger", M("plan-failed", { detail: text }), ""));
      }
      show(box, true);
      if (current === "confirm") step("plan");
      buttons();
    }

    function loadVersions() {
      clear(versionSelect);
      var mine = state.version;
      versionSelect.appendChild(h("option", { value: mine || "", text: mine || M("install-version-latest") }));
      versionSelect.disabled = true;
      if (!state.name) return;
      api("/registry/versions/" + encodeURIComponent(state.name)).then(function (res) {
        var versions = (res.body && res.body.versions) || [];
        if (!versions.length) return;
        clear(versionSelect);
        var latest = res.body.latest || versions[0].version;
        var seen = {};
        versions.forEach(function (v) {
          if (seen[v.version]) return;
          seen[v.version] = true;
          var text = v.version + (v.version === latest ? " · " + M("latest-tag") : "") + (v.date ? " · " + day(v.date) : "");
          versionSelect.appendChild(h("option", { value: v.version, text: text }));
        });
        if (state.version && !seen[state.version]) versionSelect.insertBefore(h("option", { value: state.version, text: state.version }), versionSelect.firstChild);
        versionSelect.value = state.version || latest;
        versionSelect.disabled = false;
      });
    }

    function runPlan(then) {
      // A newer plan (another version, other options) replaces one still
      // running: stop following it and ignore its answer.
      if (state.stop) state.stop();
      state.stop = null;
      var token = state.planSeq = ++planCounter;
      state.busy = true;
      state.plan = null;
      state.planned = null;
      var key = optionsKey();
      if (current === "plan") {
        show($("pkg-wz-plan-busy"), true);
        clear($("pkg-wz-tree"));
        $("pkg-wz-totals").textContent = "";
      }
      show($("pkg-wz-plan-error"), false);
      buttons();
      // A re-plan names the preview it replaces: the server marks that one
      // superseded, so one wizard run leaves one open preview at most.
      var planBody = { package: spec(), dryRun: true, options: options() };
      if (state.planJob && state.planJob.id && finished(state.planJob) && !closedPreview(state.planJob)) planBody.planJob = state.planJob.id;
      api("?wait=50", { method: "POST", json: planBody }).then(function (res) {
        if (token !== state.planSeq) return;
        if (!res.body || !res.body.id) {
          planError(failure(res));
          return;
        }
        planInto(res.body, key, then, token);
      });
    }

    function planInto(job, key, then, token) {
      if (token == null) token = state.planSeq;
      if (token !== state.planSeq) return;
      state.busy = true;
      if (!finished(job)) {
        state.stop = pollJob(job.id, function (j, err) {
          if (token !== state.planSeq) return;
          if (err) {
            planError(err);
            return;
          }
          if (finished(j)) planInto(j, key, then, token);
        });
        return;
      }
      var result = job.result || {};
      if (job.status === "failed" || !result.plan) {
        planError(result.error || (job.errors && job.errors[0] && job.errors[0].message) || job.status, job);
        return;
      }
      state.busy = false;
      state.plan = result;
      state.planned = key || optionsKey();
      var rootKey = result.plan.root || "";
      state.planJob = job;
      state.discarded = closedPreview(job);
      if (!state.version && rootKey.indexOf("#") > 0) {
        state.version = splitSpec(rootKey)[1];
        state.planned = optionsKey();
        setTitle();
        if (versionSelect.disabled && versionSelect.options[0]) {
          versionSelect.options[0].value = state.version;
          versionSelect.options[0].textContent = state.version;
        }
      }
      show($("pkg-wz-plan-busy"), false);
      renderTree(result);
      if (state.discarded) {
        // Kept for reference, never continued: explained, with "Preview again".
        discardedNotice(job);
        return;
      }
      if (then) then();
      else buttons();
    }

    function discardedNotice(job) {
      var code = job.consumedAt ? "preview_consumed" : job.supersededAt ? "preview_superseded" : "preview_discarded";
      planError("", null, [{ code: code, details: { package: job.package }, package: job.package, resource: "", message: "" }]);
    }

    function actionBadge(action) {
      switch (action && action.kind) {
        case "install":
          return badge("accent", M("action-install"), "install");
        case "reinstall":
          return badge("info", M("action-reinstall"), "reinstall");
        case "upgrade":
          return badge("info", M("action-upgrade", { from: (action.from || []).join(", ") }), "upgrade");
        case "satisfied":
          return badge("ok", M("action-satisfied", { by: action.by }), "satisfied");
        case "embedded":
          return badge("muted", M("action-embedded"), "embedded");
        case "skipped":
          return badge("muted", M("action-skipped"), "skipped");
        default:
          return badge("danger", M("action-missing"), "missing");
      }
    }

    function reportLines(report) {
      var lines = [];
      if (!report) return lines;
      var c = report.counts || {};
      if (sum(c.hfs)) lines.push(M("counts-hfs", { count: num(sum(c.hfs)) }));
      if (sum(c.hts)) lines.push(M("counts-hts", { count: num(sum(c.hts)) }));
      if (sum(c.examplesSkipped)) lines.push(M("counts-examples", { count: num(sum(c.examplesSkipped)) }));
      var conflicts = (report.conflicts && report.conflicts.counts) || {};
      Object.keys(conflicts).forEach(function (k) {
        if (conflicts[k]) lines.push(M("conflict-" + k, { count: num(conflicts[k]) }));
      });
      if (report.error) lines.push(M("plan-package-error", { package: report.package, detail: report.error }));
      return lines;
    }

    function renderTree(result) {
      var plan = result.plan;
      var reports = {};
      (result.packages || []).forEach(function (p) {
        reports[p.package] = p;
      });
      var tbody = clear($("pkg-wz-tree"));
      var L = labelsOf(tbody);
      (plan.nodes || []).forEach(function (n) {
        var key = n.version ? n.name + "#" + n.version : n.name;
        var lines = reportLines(reports[key]);
        var isRoot = key === plan.root;
        var parents = (n.required || []).map(function (r) { return r.parent + (r.range ? " (" + r.range + ")" : ""); });
        var skipCell = td(L[4], [], "ds-actions-cell");
        if (!isRoot && (installs(n.action) || state.skip[n.name])) {
          var id = "pkg-skip-" + n.name.replace(/[^A-Za-z0-9_-]/g, "_");
          var box = h("input", { type: "checkbox", class: "ds-check__input", id: id });
          box.checked = !!state.skip[n.name];
          box.addEventListener("change", function () {
            state.skip[n.name] = box.checked;
            buttons();
          });
          skipCell.appendChild(h("div", { class: "ds-check" }, [box, h("label", { class: "ds-check__label", for: id, text: M("skip-dependency") })]));
        }
        tbody.appendChild(h("tr", null, [
          primaryCell(L[0], h("code", { class: "ds-mono", text: key }), [n.title || null]),
          td(L[1], [actionBadge(n.action)]),
          td(L[2], lines.length ? lines.map(function (l, i) { return h(i ? "span" : "span", { class: i ? "ds-cell-sub" : null, text: l }); }) : [h("span", { class: "ds-muted", text: "—" })]),
          td(L[3], [h("span", { text: isRoot ? M("explicit") : parents.join(", ") || "—" })]),
          skipCell,
        ]));
      });
      var totals = result.totals || {};
      $("pkg-wz-totals").textContent = M("plan-totals", {
        packages: num(installCount()),
        hfs: num(totals.hfs || 0),
        hts: num(totals.hts || 0),
      });
      var warn = clear($("pkg-wz-plan-error"));
      var job = state.planJob || {};
      var problems = (job.errors || []).filter(function (e) { return e.code; }).concat((job.warnings || []).filter(function (w) {
        return w.code;
      }).map(function (w) { return Object.assign({}, w, { warning: true }); }));
      // Other-release resources the install will skip, named before it runs.
      (result.packages || []).forEach(function (p) {
        (p.otherVersionItems || []).forEach(function (d) {
          if (d.example && !options().includeExamples) return;
          problems.push({ code: "resource_type_not_in_version", details: d, package: p.package, resource: d.path, message: d.path, warning: true });
        });
      });
      // Plan notes an explanation already covers (the same message, or the
      // resolver's "<dependency>: <error>" line of a missing dependency).
      var explained = problems.map(function (p) { return p.message; });
      problems.forEach(function (p) {
        var dep = p.details && p.details.dependency;
        if (typeof dep === "string") explained.push(dep + ":");
      });
      var warnings = (plan.warnings || []).filter(function (w) {
        return !explained.some(function (m) { return m && (m === w || w.indexOf(m) === 0 || m.indexOf(w) >= 0); });
      }).map(function (w) {
        return M("plan-warning", { detail: w });
      });
      if (problems.length && window.HfsExplain) {
        window.HfsExplain.render(warn, problems, { context: "package", version: result.fhirVersion || job.fhirVersion });
      }
      if (warnings.length) {
        warn.appendChild(alertBox("warn", "", warnings.join("\n")));
      }
      show(warn, !!warn.firstChild);
    }

    function radioText(name) {
      var el = form.querySelector('input[name="' + name + '"]:checked');
      var t = el && el.closest("label") && el.closest("label").querySelector(".ds-radio-card__title");
      return t ? t.textContent.trim() : "";
    }

    function renderConfirm() {
      var o = options();
      var totals = (state.plan && state.plan.totals) || {};
      var n = installCount();
      fillFacts($("pkg-wz-facts"), [
        [M("fact-package"), h("code", { class: "ds-mono", text: (state.plan && state.plan.plan && state.plan.plan.root) || spec() })],
        [M("fact-packages"), num(n)],
        [M("fact-hfs"), num(totals.hfs || 0)],
        [M("fact-hts"), num(totals.hts || 0)],
        [M("opt-examples"), o.includeExamples ? M("yes") : M("no")],
        [M("opt-dependencies"), o.includeDependencies ? M("yes") : M("no")],
        [M("opt-mode"), radioText("mode")],
        [M("opt-policy"), radioText("dependencyPolicy")],
        [M("opt-terminology"), radioText("terminology")],
      ]);
      var tbody = clear($("pkg-wz-confirm-rows"));
      var L = labelsOf(tbody);
      var reports = {};
      ((state.plan && state.plan.packages) || []).forEach(function (p) { reports[p.package] = p; });
      installOrder().forEach(function (node) {
        var key = node.version ? node.name + "#" + node.version : node.name;
        var c = (reports[key] && reports[key].counts) || {};
        tbody.appendChild(h("tr", null, [
          primaryCell(L[0], h("code", { class: "ds-mono", text: key }), [node.title || null]),
          td(L[1], [actionBadge(node.action)]),
          td(L[2], [h("span", { text: num(sum(c.hfs) + sum(c.hts)) })], "num ds-num"),
        ]));
      });
      if (!n) messageRow(tbody, M("nothing-to-install"));
      buttons();
    }

    function goConfirm() {
      step("confirm");
      if (state.planned === optionsKey() && state.plan) {
        show($("pkg-wz-confirm-busy"), false);
        renderConfirm();
        return;
      }
      // Options (or skips) changed since the plan: plan again so the
      // figures the confirmation shows are the ones that will be written.
      show($("pkg-wz-confirm-busy"), true);
      clear($("pkg-wz-confirm-rows"));
      clear($("pkg-wz-facts"));
      runPlan(function () {
        show($("pkg-wz-confirm-busy"), false);
        renderConfirm();
      });
    }

    // An install started from a preview shows that preview as its first
    // step (what was planned), above its progress / result.
    var planStepFor = null;
    function planStep(job) {
      var box = $("pkg-wz-planstep");
      if (!box) return;
      var id = job && job.kind === "install" ? job.planJob : null;
      if (!id) {
        planStepFor = null;
        show(box, false);
        return;
      }
      if (planStepFor === id) {
        show(box, true);
        return;
      }
      planStepFor = id;
      api("/jobs/" + encodeURIComponent(id)).then(function (res) {
        if (planStepFor !== id) return;
        var plan = res.ok && res.body ? res.body : null;
        var list = clear($("pkg-wz-planstep-list"));
        var result = (plan && plan.result) || {};
        var totals = result.totals || {};
        var nodes = (result.plan && result.plan.nodes) || [];
        $("pkg-wz-planstep-title").textContent = plan
          ? M("plan-step", { when: when(plan.createdAt), packages: num(nodes.filter(function (n) { return installs(n.action); }).length), hfs: num(totals.hfs || 0), hts: num(totals.hts || 0) })
          : M("plan-step-gone");
        nodes.forEach(function (n) {
          var key = n.version ? n.name + "#" + n.version : n.name;
          list.appendChild(h("li", { class: "ds-cluster ds-gap-sm" }, [h("code", { class: "ds-mono", text: key }), actionBadge(n.action)]));
        });
        show(box, true);
      });
    }

    function renderProgress(job) {
      planStep(job);
      $("pkg-wz-phase").textContent = (job.current ? job.current + " — " : "") + (job.phase || "");
      var pkgDone = Math.min(job.packagesDone + (finished(job) ? 0 : 1), job.packagesTotal || 0);
      setMeter($("pkg-wz-meter-packages"), job.packagesDone, job.packagesTotal, M("progress-packages", { done: num(pkgDone), total: num(job.packagesTotal || 0) }));
      setMeter($("pkg-wz-meter-resources"), job.resourcesDone, job.resourcesTotal, M("progress-resources", { done: num(job.resourcesDone || 0), total: num(job.resourcesTotal || 0) }));
      var tbody = clear($("pkg-wz-counts"));
      var L = labelsOf(tbody);
      Object.keys(job.counts || {}).forEach(function (pkg) {
        var types = job.counts[pkg];
        Object.keys(types).forEach(function (t) {
          var c = types[t];
          tbody.appendChild(h("tr", null, [
            td(L[0], [h("code", { class: "ds-mono", text: pkg })], "ds-primary-cell"),
            td(L[1], [h("span", { text: t })]),
            td(L[2], [h("span", { text: num(c.written) })], "num ds-num"),
            td(L[3], [h("span", { text: num(c.failed) })], "num ds-num"),
            td(L[4], [h("span", { text: num(c.skipped) })], "num ds-num"),
          ]));
        });
      });
      if (!tbody.firstChild) messageRow(tbody, M("wizard-waiting"), !finished(job));
      $("pkg-wz-log").textContent = (job.log || []).join("\n");
    }

    function renderResult(job) {
      if (state.report !== job && hooks.onFinished) hooks.onFinished(job);
      state.report = job;
      step("result");
      setTitle();
      var verdict = clear($("pkg-wz-verdict"));
      var result = job.result || {};
      var installed = result.installed || [];
      var warnings = job.warnings || [];
      var tone, text;
      if (state.uninstall) {
        tone = job.status === "failed" ? "danger" : "ok";
        text = job.status === "failed" ? M("result-failed", { detail: result.error || "" }) : M("removed", { deleted: num(sum(result.deleted)), kept: num((result.keptShared || 0) + (result.keptPreexisting || 0)) });
      } else if (job.status === "succeeded") {
        // Skipped items (another release's examples, a missing dependency)
        // are warnings, explained below — never counted as errors.
        text = warnings.length
          ? M("result-ok-skipped", { count: num(installed.length), skipped: num(warnings.length) })
          : M("result-ok", { count: num(installed.length) });
        tone = warnings.length ? "warn" : "ok";
      } else if (job.status === "cancelled") {
        var kept = result.cancelled && result.cancelled.written;
        text = kept === 0 ? M("result-cancelled-none") : M("result-cancelled");
        tone = "warn";
      } else if (job.status === "failed") {
        text = M("result-failed", { detail: result.error || (job.errors && job.errors[0] && job.errors[0].message) || "" });
        tone = "danger";
      } else {
        text = M("result-errors", { count: num(installed.length), errors: num((job.errors || []).length + (job.errorsDropped || 0)) });
        tone = "warn";
      }
      var extra = [];
      if (installed.length) {
        extra.push(h("p", { class: "ds-alert__text" }, installed.map(function (k, i) {
          var p = splitSpec(k);
          var a = p[1] ? h("a", { href: packageHref(p[0], p[1]), class: "ds-mono", text: k }) : h("code", { text: k });
          return i ? h("span", null, [", ", a]) : a;
        })));
      }
      verdict.appendChild(alertBox(tone, text, "", extra));

      var notes = clear($("pkg-wz-notes"));
      if (job.retryOf) {
        notes.appendChild(h("p", { class: "ds-muted", text: M("result-retry", { job: job.retryOf, count: num(job.packagesTotal || 0) }) }));
      }
      if (result.searchParameters && hooks.reindexNotice) {
        hooks.reindexNotice(notes, result.searchParameters, function () {
          if (window.HfsDialog) window.HfsDialog.close(dialog, { force: true });
          else dialog.close();
        });
      }
      show(notes, Array.prototype.some.call(notes.children, function (c) { return !c.hidden; }));

      renderProblems(job);
      buttons();
    }

    /* Errors and skipped items grouped by cause, each explained (HfsExplain),
       with "Retry failed items" on an outage and "Install without examples"
       when only examples failed. The raw messages stay in each group's
       disclosure and in the downloaded report. */
    function renderProblems(job) {
      var box = clear($("pkg-wz-explain"));
      var problems = (job.errors || []).map(function (e) { return Object.assign({}, e, { warning: false }); })
        .concat((job.warnings || []).map(function (w) { return Object.assign({}, w, { warning: true }); }));
      var retryShown = false;
      if (problems.length && window.HfsExplain) {
        window.HfsExplain.render(box, problems, {
          context: "package",
          version: job.fhirVersion,
          actions: function (g) {
            var out = [];
            if (g.retryable && !retryShown && !state.uninstall && job.kind === "install") {
              retryShown = true;
              out.push(retryButton(job));
            }
            var examplesOnly = !g.warning && g.items.every(function (p) { return p.details && p.details.example === true; });
            if (examplesOnly && !state.uninstall && job.kind === "install") {
              out.push(button(window.HfsExplain.message("without-examples"), {
                onclick: function () {
                  var box2 = $("pkg-opt-examples");
                  if (box2) box2.checked = false;
                  var opts = (job.request && job.request.options) || {};
                  opts.includeExamples = false;
                  setOptions(opts);
                  if (box2) box2.checked = false;
                  goConfirm();
                },
              }));
            }
            return out;
          },
        });
      } else {
        problems.slice(0, 300).forEach(function (e) {
          box.appendChild(h("p", { text: e.package + " · " + e.resource + ": " + e.message }));
        });
      }
      show($("pkg-wz-errors"), problems.length > 0);
    }

    function retryButton(job) {
      var b = button(window.HfsExplain.message("retry"), { icon: "arrow-right" });
      b.addEventListener("click", function () {
        b.disabled = true;
        b.querySelector("span").textContent = window.HfsExplain.message("retry-busy");
        api("/jobs/" + encodeURIComponent(job.id) + "/retry", { method: "POST" }).then(function (res) {
          if (!res.body || !res.body.id) {
            b.disabled = false;
            b.querySelector("span").textContent = window.HfsExplain.message("retry");
            var note = h("p", { class: "ds-alert__text", text: window.HfsExplain.message("retry-failed", { detail: failure(res) }) });
            b.parentNode.appendChild(note);
            return;
          }
          state.report = null;
          if (hooks.onStarted) hooks.onStarted();
          watch(res.body.id);
        });
      });
      return b;
    }

    function watch(id) {
      step("progress");
      setTitle();
      if (state.stop) state.stop();
      state.stop = pollJob(id, function (job, err) {
        if (err) {
          $("pkg-wz-phase").textContent = M("request-failed", { detail: err });
          return;
        }
        state.job = job;
        renderProgress(job);
        if (finished(job)) renderResult(job);
        else buttons();
      });
    }

    function startInstall() {
      btn.next.disabled = true;
      state.busy = true;
      var body = { package: spec(), options: options() };
      if (state.planJob && state.planJob.id) body.planJob = state.planJob.id;
      api("", { method: "POST", json: body }).then(function (res) {
        state.busy = false;
        if (!res.body || !res.body.id) {
          var problems = res.body && res.body.resourceType === "OperationOutcome" && window.HfsExplain
            ? window.HfsExplain.fromOutcome(res.body, res.status).filter(function (p) { return p.code !== "unknown"; })
            : [];
          if (problems.some(function (p) { return /^preview_(discarded|consumed|superseded)$/.test(p.code); })) state.discarded = true;
          planError(failure(res), null, problems.length ? problems : null);
          return;
        }
        if (hooks.onStarted) hooks.onStarted();
        watch(res.body.id);
      });
    }

    btn.next.addEventListener("click", function () {
      if (current === "plan") step("options");
      else if (current === "options") goConfirm();
      else if (current === "confirm") startInstall();
      else if (current === "result") {
        if (window.HfsDialog) window.HfsDialog.close(dialog, { force: true });
        else dialog.close();
        if (!state.uninstall && hooks.onViewInstalled) hooks.onViewInstalled();
      }
    });
    btn.back.addEventListener("click", function () {
      if (current === "options") step("plan");
      else if (current === "confirm") step("options");
    });
    btn.stop.addEventListener("click", function () {
      if (!state.job) return;
      btn.stop.disabled = true;
      var job = state.job;
      (hooks.cancel ? hooks.cancel(job) : Promise.resolve()).then(function () {
        btn.stop.disabled = false;
      });
    });
    if (btn.discard) {
      btn.discard.addEventListener("click", function () {
        if (!state.planJob || !hooks.discard) return;
        btn.discard.disabled = true;
        hooks.discard(state.planJob).then(function (ok) {
          btn.discard.disabled = false;
          if (!ok) return;
          if (window.HfsDialog) window.HfsDialog.close(dialog, { force: true });
          else dialog.close();
        });
      });
    }
    btn.report.addEventListener("click", function () {
      if (!state.report) return;
      var blob = new Blob([JSON.stringify(state.report, null, 2)], { type: "application/json" });
      var a = h("a", { href: URL.createObjectURL(blob), download: "package-job-" + (state.report.package || "report").replace(/[^A-Za-z0-9._-]+/g, "_") + ".json" });
      document.body.appendChild(a);
      a.click();
      setTimeout(function () {
        URL.revokeObjectURL(a.href);
        a.remove();
      }, 0);
    });
    if (stepsNav) {
      stepsNav.addEventListener("click", function (e) {
        var b = e.target.closest && e.target.closest("[data-wizard-go]");
        if (!b || b.disabled) return;
        var idx = Number(b.getAttribute("data-wizard-go"));
        if (idx === 0) step("plan");
        else if (idx === 1) step("options");
        else if (idx === 2) goConfirm();
      });
    }
    versionSelect.addEventListener("change", function () {
      if (!versionSelect.value || versionSelect.value === state.version) return;
      state.version = versionSelect.value;
      setTitle();
      runPlan();
    });
    form.addEventListener("submit", function (e) {
      e.preventDefault();
    });
    form.addEventListener("change", function (e) {
      if (e.target === versionSelect) return;
      buttons();
    });
    dialog.addEventListener("close", function () {
      if (state.stop) state.stop();
      state.stop = null;
      if (hooks.onClose) hooks.onClose();
    });

    return {
      open: function (name, version) {
        openShell(name, version);
        step("plan");
        loadVersions();
        runPlan();
      },
      fromPlanJob: function (job, name, version) {
        openShell(name, version);
        step("plan");
        loadVersions();
        show($("pkg-wz-plan-busy"), true);
        planInto(job);
      },
      fromJob: function (id) {
        api("/jobs/" + encodeURIComponent(id)).then(function (res) {
          if (!res.ok || !res.body) return;
          var job = res.body;
          var p = splitSpec(job.package);
          openShell(p[0], p[1]);
          if (job.kind === "plan") {
            var opts = (job.result && job.result.options) || (job.request && job.request.options);
            setOptions(opts);
            state.resumed = true;
            step("plan");
            loadVersions();
            show($("pkg-wz-plan-busy"), !finished(job));
            planInto(job, null, finished(job) && job.status !== "failed" && !closedPreview(job) ? function () { goConfirm(); } : null);
            return;
          }
          state.uninstall = job.kind === "uninstall";
          state.job = job;
          renderProgress(job);
          if (finished(job)) renderResult(job);
          else watch(job.id);
        });
      },
    };
  }

  /* ------------------------------------------------- install dialog */

  // "Install package": three ways in, all leading into the wizard.
  function makeInstallDialog(wizard) {
    var dialog = $("pkg-install-dialog");
    if (!dialog || !wizard) return;
    var form = $("pkg-install-form");
    var tabs = Array.prototype.slice.call(dialog.querySelectorAll("[data-pkg-way]"));
    var submit = $("pkg-install-submit");
    var way = "search";

    function select(name, focus) {
      way = name;
      tabs.forEach(function (t) {
        var on = t.getAttribute("data-pkg-way") === name;
        t.setAttribute("aria-selected", on ? "true" : "false");
        t.tabIndex = on ? 0 : -1;
        show($(t.getAttribute("aria-controls")), on);
        if (on && focus) t.focus();
      });
      show(submit, name === "name");
      var field = name === "search" ? $("pkg-search-q") : name === "name" ? $("pkg-byname-name") : $("pkg-drop");
      if (field && !focus) setTimeout(function () { field.focus(); }, 0);
    }
    tabs.forEach(function (t, i) {
      t.addEventListener("click", function () {
        select(t.getAttribute("data-pkg-way"));
      });
      t.addEventListener("keydown", function (e) {
        var next = null;
        if (e.key === "ArrowRight") next = tabs[(i + 1) % tabs.length];
        else if (e.key === "ArrowLeft") next = tabs[(i - 1 + tabs.length) % tabs.length];
        else if (e.key === "Home") next = tabs[0];
        else if (e.key === "End") next = tabs[tabs.length - 1];
        if (next) {
          e.preventDefault();
          select(next.getAttribute("data-pkg-way"), true);
        }
      });
    });

    function toWizard(fn) {
      if (window.HfsDialog) window.HfsDialog.close(dialog, { force: true, keep: true });
      else dialog.close();
      setTimeout(fn, 160);
    }

    // ---- search the registry
    var q = $("pkg-search-q");
    var rows = $("pkg-search-rows");
    var timer = null;
    var seq = 0;
    function search() {
      var text = q.value.trim();
      var mine = ++seq;
      if (text.length < 2) {
        messageRow(rows, M("search-start"));
        return;
      }
      messageRow(rows, M("detail-loading"), true);
      api("/registry/search?" + new URLSearchParams({ q: text }).toString()).then(function (res) {
        if (mine !== seq) return;
        var results = (res.body && res.body.results) || [];
        clear(rows);
        if (!res.ok) {
          messageRow(rows, M("request-failed", { detail: failure(res) }));
          return;
        }
        if (!results.length) {
          messageRow(rows, M("search-empty"));
          return;
        }
        var L = labelsOf(rows);
        results.slice(0, 50).forEach(function (r) {
          var choose = button(M("choose"), { onclick: function () {
            toWizard(function () { wizard.open(r.name, null); });
          } });
          rows.appendChild(h("tr", null, [
            primaryCell(L[0], h("code", { class: "ds-mono", text: r.name }), [r.title || r.description || null]),
            td(L[1], [h("span", { class: "ds-meta", text: [r.version, r.fhirVersion].filter(Boolean).join(" · ") || "—" })], "ds-meta-cell"),
            td(L[2], [r.installed && r.installed.length ? badge("ok", M("installed-versions", { versions: r.installed.join(", ") }), "installed") : null]),
            td(L[3], [h("div", { class: "ds-row-actions" }, [choose])], "ds-actions-cell"),
          ]));
        });
      });
    }
    q.addEventListener("input", function () {
      clearTimeout(timer);
      timer = setTimeout(search, 300);
    });
    q.addEventListener("keydown", function (e) {
      if (e.key === "Enter") {
        e.preventDefault();
        clearTimeout(timer);
        search();
      }
    });

    // ---- by name + version (versions from the registry)
    var byName = $("pkg-byname-name");
    var byVersion = $("pkg-byname-version");
    var versionList = $("pkg-byname-versions");
    var vTimer = null;
    function versions() {
      clear(versionList);
      var name = byName.value.trim();
      if (!/^[A-Za-z0-9][A-Za-z0-9._-]*$/.test(name)) return;
      api("/registry/versions/" + encodeURIComponent(name)).then(function (res) {
        if (byName.value.trim() !== name) return;
        ((res.body && res.body.versions) || []).forEach(function (v) {
          versionList.appendChild(h("option", { value: v.version, label: v.version + (v.date ? " · " + day(v.date) : "") }));
        });
      });
    }
    byName.addEventListener("input", function () {
      clearTimeout(vTimer);
      vTimer = setTimeout(versions, 400);
    });
    byName.addEventListener("change", versions);

    form.addEventListener("submit", function (e) {
      e.preventDefault();
      if (way !== "name") return;
      var name = byName.value.trim();
      if (!byName.checkValidity() || !name) {
        byName.reportValidity();
        return;
      }
      var version = byVersion.value.trim() || null;
      toWizard(function () { wizard.open(name, version); });
    });

    // ---- upload a .tgz
    var drop = $("pkg-drop");
    var file = $("pkg-file");
    var status = $("pkg-upload-status");
    var error = $("pkg-upload-error");
    function upload(f) {
      if (!f) return;
      show(error, false);
      status.querySelector("[data-busy-label]").textContent = M("upload-reading", { name: f.name });
      show(status, true);
      f.arrayBuffer().then(function (buffer) {
        return api("?wait=55", { method: "POST", contentType: "application/gzip", body: buffer });
      }).then(function (res) {
        show(status, false);
        file.value = "";
        if (!res.ok || !res.body || !res.body.id) {
          clear(error).appendChild(alertBox("danger", M("upload-failed", { detail: failure(res) }), ""));
          show(error, true);
          return;
        }
        var p = splitSpec(res.body.package || "");
        toWizard(function () { wizard.fromPlanJob(res.body, p[0], p[1]); });
      }, function (e) {
        show(status, false);
        clear(error).appendChild(alertBox("danger", M("upload-failed", { detail: String(e && e.message ? e.message : e) }), ""));
        show(error, true);
      });
    }
    drop.addEventListener("click", function () {
      file.click();
    });
    file.addEventListener("change", function () {
      upload(file.files && file.files[0]);
    });
    ["dragenter", "dragover"].forEach(function (type) {
      drop.addEventListener(type, function (e) {
        e.preventDefault();
        drop.classList.add("ds-batch-drop--over");
      });
    });
    ["dragleave", "drop"].forEach(function (type) {
      drop.addEventListener(type, function (e) {
        e.preventDefault();
        drop.classList.remove("ds-batch-drop--over");
      });
    });
    drop.addEventListener("drop", function (e) {
      upload(e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0]);
    });

    // Every opening starts on the registry search, empty.
    dialog.addEventListener("close", function () {
      clearTimeout(timer);
      show(status, false);
      show(error, false);
    });
    var observer = new MutationObserver(function () {
      if (dialog.open) {
        select(way || "search");
        if (!rows.firstChild) messageRow(rows, M("search-start"));
      }
    });
    observer.observe(dialog, { attributes: true, attributeFilter: ["open"] });
    activeStops.push(function () { observer.disconnect(); });
    select("search", true);
    messageRow(rows, M("search-start"));
    return { select: select };
  }

  /* ------------------------------------------------------------- app */

  function initApp(root) {
    var view = root.getAttribute("data-view") || "installed";
    var config = null;
    var installed = null;
    var jobs = null;

    // ---- facts row
    var configReady = api("/config").then(function (res) {
      if (!res.ok || !res.body) return null;
      config = res.body;
      var reg = $("pkg-status-registry");
      if (reg) {
        reg.textContent =
          config.registry === "off"
            ? M("registry-off")
            : config.registry === "mirror"
              ? M("registry-mirror", { urls: (config.registrySources || []).join(", ") })
              : M("registry-public");
      }
      var tx = $("pkg-status-terminology");
      if (tx) tx.textContent = config.terminologyServer || M("terminology-none");
      var cache = document.querySelector("#pkg-status-cache code");
      if (cache) cache.textContent = config.cacheDir || "";
      return config;
    });

    var installedView = null;
    var jobsView = null;
    var marketView = null;

    function refresh() {
      loadInstalled();
      loadJobs();
      head.refresh();
    }

    // One rebuild's record (from the Jobs list and the head's "View job").
    var reindexJob = makeReindexJob({ onChanged: function () { loadJobs(); } });

    // "Rebuild index" in the page head, while something is pending.
    var head = makeReindexHead(null, {
      openJob: function (id, trigger) { reindexJob.open(id, trigger); },
      onStarted: function () { loadJobs(); },
      onEnded: function () { loadJobs(); },
    });

    // Discard a preview (server state: gone from the notice and the Jobs
    // list for every browser). Nothing was installed, so no confirmation;
    // the words say it cannot be undone. Resolves true when discarded.
    function discardPreview(job) {
      return api("/jobs/" + encodeURIComponent(job.id) + "/discard", { method: "POST" }).then(function (res) {
        if (!res.ok) {
          toast(M("discard-failed", { detail: failure(res) }));
          return false;
        }
        toast(M("discarded-toast", { package: job.package }));
        refresh();
        return true;
      });
    }

    // Cancel a queued or running install. What it already wrote stays,
    // recorded against the package; the result says so (explained).
    function cancelJob(job) {
      return api("/jobs/" + encodeURIComponent(job.id), { method: "DELETE" }).then(function (res) {
        if (res.ok) toast(M("cancel-requested", { package: job.package }));
        else if (res.status !== 409) toast(M("cancel-failed", { detail: failure(res) }));
        activityPing();
        loadJobs();
        return res.ok;
      });
    }

    var wizard = makeWizard({
      onClose: refresh,
      onStarted: refresh,
      onFinished: refresh,
      discard: discardPreview,
      cancel: cancelJob,
      reindexNotice: function (container, count, close) {
        reindexNotice(container, count, head, close);
      },
      onViewInstalled: function () {
        if (view !== "installed") {
          lastSearch.installed = "";
          switchView("installed");
        }
        refresh();
      },
    });
    var remover = makeRemove({ onRemoved: refresh });
    makeInstallDialog(wizard);

    // ---- data shared by the views and the preview notice
    function loadInstalled() {
      return api("").then(function (res) {
        if (!res.ok || !res.body) {
          if (installedView) installedView.fail(failure(res));
          return;
        }
        installed = res.body.packages || [];
        if (installedView) installedView.render(installed);
        notice();
      });
    }

    // Package jobs (the admin API) and the endpoint's search index
    // rebuilds (its $reindex history; absent where the endpoint has no
    // search index or the user may not read it) in one list, newest first.
    var jobsTimer = null;
    var lastRunning = null;
    function stamp(at) {
      var t = new Date(at || 0).getTime();
      return isNaN(t) ? 0 : t;
    }
    function loadJobs() {
      clearTimeout(jobsTimer);
      if (!root.isConnected) return Promise.resolve();
      return Promise.all([api("/jobs"), fhirFetch("/$reindex-status?_history=true&_count=100")]).then(function (both) {
        if (!root.isConnected) return;
        var res = both[0];
        var list = (res.body && res.body.jobs) || [];
        if (TENANT) list = list.filter(function (j) { return !j.tenant || j.tenant === TENANT; });
        var rebuilds = both[1].ok && both[1].body ? parts(both[1].body, "job").map(reindexJobOf) : [];
        list = list.concat(rebuilds);
        list.sort(function (a, b) { return stamp(b.createdAt) - stamp(a.createdAt); });
        jobs = list;
        var runningNow = list.filter(function (j) { return !finished(j) && j.kind !== "plan"; }).length;
        if (lastRunning !== null && runningNow !== lastRunning) activityPing();
        lastRunning = runningNow;
        if (list.some(function (j) { return !finished(j); })) jobsTimer = setTimeout(loadJobs, 2000);
        if (jobsView) jobsView.render(list, res.ok ? null : failure(res));
        notice();
      });
    }
    activeStops.push(function () { clearTimeout(jobsTimer); });

    function isInstalled(spec) {
      var p = splitSpec(spec);
      return (installed || []).some(function (i) {
        return i.name === p[0] && (!p[1] || i.version === p[1]) && i.status === "installed";
      });
    }

    // A plan (preview) that was never followed by an install: the owner
    // previewed and thought it was installed. Offer to continue.
    function continuable(job) {
      if (!job || job.kind !== "plan" || job.status !== "succeeded" || closedPreview(job) || !installed || !jobs) return false;
      if (isInstalled(job.package)) return false;
      var name = splitSpec(job.package)[0];
      return !jobs.some(function (j) {
        return j.kind === "install" && splitSpec(j.package)[0] === name && String(j.createdAt) > String(job.createdAt);
      });
    }

    function notice() {
      var box = $("pkg-preview-notice");
      if (!box || !installed || !jobs) return;
      var job = jobs.filter(continuable)[0];
      if (!job) {
        show(box, false);
        return;
      }
      $("pkg-preview-notice-text").textContent = M("preview-notice", { package: job.package });
      $("pkg-preview-continue").onclick = function () {
        wizard.fromJob(job.id);
      };
      var discard = $("pkg-preview-discard");
      discard.disabled = false;
      discard.onclick = function () {
        discard.disabled = true;
        discardPreview(job).then(function (ok) {
          if (ok) show(box, false);
          discard.disabled = false;
        });
      };
      show(box, true);
    }

    var count = $("pkg-count");
    var toolbar = $("pkg-toolbar");
    if (toolbar) {
      toolbar.addEventListener("submit", function (e) {
        e.preventDefault();
      });
    }

    // The current view's page number (?page=, 1-based) and whether `v` is
    // the view on screen: only it writes the shared count and card foot.
    function pageParam() {
      return Math.max(0, (parseInt(params().get("page") || "1", 10) || 1) - 1);
    }
    function current(v) {
      return view === v;
    }
    function footFor(v) {
      return current(v) ? footOf(root) : null;
    }

    /* ---- Installed */
    {
      var rows = $("pkg-installed-rows");
      var q = $("pkg-q");
      var statusSel = $("pkg-installed-status");
      var empty = $("pkg-installed-empty");
      var table = rows.closest(".ds-table-wrap");
      var page = 0;
      var latest = {};
      var asked = {};
      var renderTimer = null;
      messageRow(rows, M("detail-loading"), true);

      var newest = function (p) {
        var l = latest[p.name];
        if (!l) return null;
        var top = (installed || []).filter(function (i) { return i.name === p.name; }).map(function (i) { return i.version; }).sort(compareVersions).pop();
        return compareVersions(l, top) > 0 && p.version === top ? l : null;
      };
      var kindOf = function (p) {
        if (p.status !== "installed") return "problem";
        if (newest(p)) return "update";
        return p.explicit === false ? "dependency" : "requested";
      };

      var lookUpdates = function (list) {
        var names = list.map(function (p) { return p.name; }).filter(function (n, i, a) { return a.indexOf(n) === i && !asked[n]; });
        var queue = names.slice();
        var worker = function () {
          var name = queue.shift();
          if (!name || !root.isConnected) return Promise.resolve();
          asked[name] = true;
          return api("/registry/versions/" + encodeURIComponent(name)).then(function (res) {
            var v = res.body && (res.body.latest || (res.body.versions && res.body.versions[0] && res.body.versions[0].version));
            if (v) {
              latest[name] = v;
              clearTimeout(renderTimer);
              renderTimer = setTimeout(function () { installedView.render(installed); }, 150);
            }
            return worker();
          });
        };
        for (var i = 0; i < 4; i++) worker();
      };

      installedView = {
        fail: function (text) {
          show(table, true);
          show(empty, false);
          messageRow(rows, M("request-failed", { detail: text }));
        },
        render: function (list) {
          var text = current("installed") ? (q.value || "").trim().toLowerCase() : "";
          var want = statusSel.value;
          var shown = list.filter(function (p) {
            if (text && (p.name + " " + (p.title || "") + " " + (p.canonical || "")).toLowerCase().indexOf(text) < 0) return false;
            return !want || kindOf(p) === want;
          });
          if (count && current("installed")) count.textContent = M("installed-count", { count: num(list.length) });
          var foot = footFor("installed");
          clear(foot);
          // Nothing installed at all: the empty state with the one action.
          show(empty, list.length === 0);
          show(table, list.length > 0);
          if (!list.length) return;
          if (!shown.length) {
            messageRow(rows, M("installed-none-match"));
            return;
          }
          var pages = Math.ceil(shown.length / PAGE);
          if (current("installed")) page = pageParam();
          page = Math.max(0, Math.min(page, pages - 1));
          var start = page * PAGE;
          var end = Math.min(start + PAGE, shown.length);
          if (pages > 1 && foot) {
            foot.appendChild(pager(M("page-summary", { from: num(start + 1), to: num(end), total: num(shown.length) }),
              page > 0 ? function () { replaceParams({ page: page > 1 ? String(page) : null }); installedView.render(installed); } : null,
              page < pages - 1 ? function () { replaceParams({ page: String(page + 2) }); installedView.render(installed); } : null));
          }
          clear(rows);
          var L = labelsOf(rows);
          shown.slice(start, end).forEach(function (p) {
            var deps = Object.keys(p.resolved || p.dependencies || {}).filter(function (d) {
              var v = (p.resolved || {})[d];
              return v !== "embedded" && v !== "skipped";
            });
            var up = newest(p);
            var badges = [stateBadge(p.status)];
            if (p.status === "installed" && p.explicit === false) badges.push(badge("muted", M("dependency-of"), "dependency"));
            if (up) badges.push(badge("accent", M("state-update", { version: up }), "update"));
            var actions = [];
            if (up) actions.push(button(M("upgrade-to", { version: up }), { variant: "ghost", onclick: function () { wizard.open(p.name, up); } }));
            actions.push(linkButton(M("detail"), packageHref(p.name, p.version), { variant: "ghost", icon: "arrow-right", iconOnly: true }));
            actions.push(button(M("remove"), { variant: "ghost", icon: "trash", iconOnly: true, onclick: function (e) { remover.open(p, e.currentTarget); } }));
            rows.appendChild(h("tr", null, [
              primaryCell(L[0], h("a", { class: "ds-row-link", href: packageHref(p.name, p.version) }, [h("span", { class: "ds-trunc", title: p.name, text: p.name })]), [p.title || null]),
              td(L[1], [h("code", { class: "ds-mono", text: p.version })]),
              td(L[2], [h("span", { text: (p.fhirVersions || []).join(", ") || "—" })]),
              td(L[3], [h("span", { text: when(p.installedAt) })], "ds-nowrap"),
              td(L[4], [h("a", { href: packageHref(p.name, p.version) + "#pkg-resources", text: num(p.resourceCount || 0) })], "num ds-num"),
              td(L[5], [
                h("span", { text: num(deps.length) }),
                p.dependents && p.dependents.length ? h("span", { class: "ds-cell-sub", text: M("required-by", { count: num(p.dependents.length) }) }) : null,
              ], "ds-nowrap"),
              td(L[6], [h("span", { class: "ds-cluster ds-gap-xs" }, badges)]),
              td(L[7], [h("div", { class: "ds-row-actions" }, actions)], "ds-actions-cell"),
            ]));
          });
          lookUpdates(list);
        },
      };
      q.addEventListener("input", function () {
        if (!current("installed")) return;
        replaceParams({ q: q.value.trim() || null, page: null });
        if (installed) installedView.render(installed);
      });
      statusSel.addEventListener("change", function () {
        replaceParams({ status: statusSel.value || null, page: null });
        if (installed) installedView.render(installed);
      });
    }

    /* ---- Marketplace (started the first time it is shown) */
    var marketCtx = { configReady: configReady, wizard: wizard, count: count, current: function () { return current("market"); } };

    /* ---- Jobs */
    {
      var jrows = $("pkg-jobs-rows");
      var kindSel = $("pkg-jobs-kind");
      var jq = $("pkg-q");
      var discardAll = $("pkg-jobs-discard-all");
      var jpage = 0;
      // A finished preview not discarded yet (whether or not it was followed
      // by an install): what "Clear finished previews" discards.
      var openPreview = function (j) { return j.kind === "plan" && finished(j) && !closedPreview(j); };
      if (discardAll) {
        discardAll.addEventListener("click", function () {
          discardAll.disabled = true;
          api("/jobs/discard-previews" + (TENANT ? "?tenant=" + encodeURIComponent(TENANT) : ""), { method: "POST" }).then(function (res) {
            discardAll.disabled = false;
            if (!res.ok) toast(M("discard-failed", { detail: failure(res) }));
            else toast(M("discard-all-toast", { count: num((res.body && res.body.discarded) || 0) }));
            refresh();
          });
        });
      }
      messageRow(jrows, M("detail-loading"), true);
      jobsView = {
        render: function (list, err) {
          var want = kindSel.value;
          var text = current("jobs") ? (jq.value || "").trim().toLowerCase() : "";
          // Previews that are over (discarded, installed from, replaced)
          // leave the default list; the "Ended previews" filter shows them
          // (muted, how each ended).
          var shown = list.filter(function (j) {
            if (text && String(j.package || "").toLowerCase().indexOf(text) < 0) return false;
            if (want === "discarded") return closedPreview(j);
            if (closedPreview(j)) return false;
            return !want || j.kind === want;
          });
          var visible = list.filter(function (j) { return !closedPreview(j); });
          if (count && current("jobs")) count.textContent = M("jobs-count", { count: num(want === "discarded" ? shown.length : visible.length) });
          if (discardAll) {
            var openCount = list.filter(openPreview).length;
            discardAll.querySelector("span").textContent = M("discard-all", { count: num(openCount) });
            show(discardAll, current("jobs") && openCount > 1 && want !== "discarded");
          }
          var foot = footFor("jobs");
          clear(foot);
          if (err && !list.length) {
            messageRow(jrows, M("request-failed", { detail: err }));
            return;
          }
          if (!shown.length) {
            messageRow(jrows, visible.length || want === "discarded" ? M("jobs-none-match") : M("jobs-empty"));
            return;
          }
          var pages = Math.ceil(shown.length / PAGE);
          if (current("jobs")) jpage = pageParam();
          jpage = Math.max(0, Math.min(jpage, pages - 1));
          var start = jpage * PAGE;
          var end = Math.min(start + PAGE, shown.length);
          if (pages > 1 && foot) {
            foot.appendChild(pager(M("page-summary", { from: num(start + 1), to: num(end), total: num(shown.length) }),
              jpage > 0 ? function () { replaceParams({ page: jpage > 1 ? String(jpage) : null }); jobsView.render(jobs); } : null,
              jpage < pages - 1 ? function () { replaceParams({ page: String(jpage + 2) }); jobsView.render(jobs); } : null));
          }
          clear(jrows);
          var L = labelsOf(jrows);
          shown.slice(start, end).forEach(function (j) {
            if (j.kind === "reindex") {
              jrows.appendChild(reindexRow(j, L));
              return;
            }
            var running = !finished(j);
            var pct = j.resourcesTotal ? Math.round((j.resourcesDone / j.resourcesTotal) * 100) : finished(j) && j.status === "succeeded" ? 100 : 0;
            var progressCell = j.kind === "plan"
              ? [h("span", { class: "ds-muted", text: "—" })]
              : [
                  h("progress", { class: "ds-progress" + (j.status === "failed" ? " ds-progress--danger" : j.status === "succeeded" ? " ds-progress--ok" : ""), max: "100", value: String(pct), "aria-label": M("jobs-col-progress") }),
                  h("span", { class: "ds-cell-sub", text: running ? M("progress-packages", { done: num(Math.min(j.packagesDone + 1, j.packagesTotal || 0)), total: num(j.packagesTotal || 0) }) : num(pct) + "%" }),
                ];
            var open = h("a", { class: "ds-row-link", href: hrefWith({ job: j.id }), "data-no-origin": "" }, [h("span", { class: "ds-trunc ds-mono", title: j.package, text: j.package })]);
            open.addEventListener("click", function (e) {
              e.preventDefault();
              wizard.fromJob(j.id);
            });
            var actions = [];
            if (continuable(j)) actions.push(button(M("continue-install"), { variant: "primary", onclick: function () { wizard.fromJob(j.id); } }));
            else actions.push(button(running ? M("step-progress") : M("job-view"), { variant: "ghost", onclick: function () { wizard.fromJob(j.id); } }));
            if (openPreview(j)) {
              actions.push(button(M("discard-preview"), { variant: "ghost", onclick: function (e) {
                e.currentTarget.disabled = true;
                discardPreview(j);
              } }));
            }
            if (running && j.kind === "install") {
              actions.push(button(M("stop"), { variant: "ghost", onclick: function (e) {
                e.currentTarget.disabled = true;
                cancelJob(j);
              } }));
            }
            jrows.appendChild(h("tr", null, [
              primaryCell(L[0], open, []),
              td(L[1], [kindBadge(j.kind)]),
              td(L[2], [jobBadge(j.status, j)]),
              td(L[3], progressCell, "ds-nowrap"),
              td(L[4], [h("span", { text: j.kind === "plan" ? "—" : num(j.resourcesDone || 0) + " / " + num(j.resourcesTotal || 0) })], "num ds-num"),
              td(L[5], [h("span", { text: when(j.createdAt) })], "ds-nowrap"),
              td(L[6], [h("span", { text: duration(j.createdAt, j.finishedAt) })], "ds-nowrap"),
              td(L[7], [j.errors ? badge("danger", num(j.errors), "errors") : h("span", { class: "ds-muted", text: "0" })]),
              td(L[8], [h("div", { class: "ds-row-actions" }, actions)], "ds-actions-cell"),
            ]));
          });
        },
      };
      // A search index rebuild in the list: its scope where a package goes
      // (who started it below), progress, "View" (its record) and "Cancel"
      // while it runs.
      var reindexRow = function (j, L) {
        var running = !finished(j);
        var pct = j.resourcesTotal ? Math.min(100, Math.round((j.resourcesDone / j.resourcesTotal) * 100)) : j.status === "succeeded" ? 100 : 0;
        var open = h("a", { class: "ds-row-link", href: hrefWith({ reindex: j.id }), "data-no-origin": "", "data-reindex-job": j.id }, [
          h("span", { class: "ds-trunc", title: j.scopeTypes.length ? j.scopeTypes.join(", ") : j.package, text: j.package }),
        ]);
        open.addEventListener("click", function (e) {
          e.preventDefault();
          reindexJob.open(j.id, open);
        });
        var actions = [button(M("job-view"), { variant: "ghost", onclick: function (e) { reindexJob.open(j.id, e.currentTarget); } })];
        if (running) {
          actions.push(button(M("reindex-cancel"), { variant: "ghost", onclick: function (e) {
            e.currentTarget.disabled = true;
            reindexJob.cancel(j);
          } }));
        }
        var status = [jobBadge(j.status, j)];
        if (j.interrupted) status.push(badge("warn", M("job-interrupted"), "interrupted"));
        return h("tr", { "data-kind": "reindex" }, [
          primaryCell(L[0], open, [j.startedBy ? M("reindex-started-by", { who: j.startedBy }) : M("reindex-by-server")]),
          td(L[1], [kindBadge("reindex")]),
          td(L[2], [h("span", { class: "ds-cluster ds-gap-xs" }, status)]),
          td(L[3], [
            h("progress", { class: "ds-progress" + (j.status === "failed" ? " ds-progress--danger" : j.status === "succeeded" ? " ds-progress--ok" : ""), max: "100", value: String(pct), "aria-label": M("jobs-col-progress") }),
            h("span", { class: "ds-cell-sub", text: num(pct) + "%" }),
          ], "ds-nowrap"),
          td(L[4], [h("span", { text: num(j.resourcesDone) + " / " + num(j.resourcesTotal) })], "num ds-num"),
          td(L[5], [h("span", { text: when(j.createdAt) })], "ds-nowrap"),
          td(L[6], [h("span", { text: duration(j.startedAt || j.createdAt, j.finishedAt) })], "ds-nowrap"),
          td(L[7], [j.errors ? badge("danger", num(j.errors), "errors") : h("span", { class: "ds-muted", text: "0" })]),
          td(L[8], [h("div", { class: "ds-row-actions" }, actions)], "ds-actions-cell"),
        ]);
      };
      kindSel.addEventListener("change", function () {
        replaceParams({ kind: kindSel.value || null, page: null });
        if (jobs) jobsView.render(jobs);
      });
      jq.addEventListener("input", function () {
        if (!current("jobs")) return;
        replaceParams({ q: jq.value.trim() || null, page: null });
        if (jobs) jobsView.render(jobs);
      });
    }

    /* ---- Switching views in place (no navigation)
       The three views live in the one card; a switch shows the view's
       toolbar controls and table (data-pkg-pane), pushes ?view=… with that
       view's own last filters, and re-renders it. Back / Forward between
       entries of this page restore the view and its filters the same way;
       any other history entry goes to the console's own handler. */
    var segmented = root.closest(".ds-pg-list__card").querySelector(".ds-pg-toolbar .ds-segmented");
    var viewInput = $("pkg-view");
    var lastSearch = {};
    lastSearch[view] = location.search;

    function searchFor(v) {
      if (lastSearch[v] != null) return lastSearch[v];
      return v === "installed" ? "" : "?view=" + v;
    }

    // The URL's filters into the view's controls (the address is the truth).
    function syncControls(v) {
      var p = params();
      var set = function (el, value) { if (el && el.value !== value) el.value = value; };
      var search = $("pkg-q");
      set(search, p.get("q") || "");
      var label = M(v + "-search");
      search.setAttribute("placeholder", label);
      var hidden = search.closest(".ds-search").querySelector(".ds-visually-hidden");
      if (hidden) hidden.textContent = label;
      if (v === "installed") set($("pkg-installed-status"), p.get("status") || "");
      else if (v === "jobs") set($("pkg-jobs-kind"), p.get("kind") || "");
    }

    function applyView(v) {
      view = v;
      root.setAttribute("data-view", v);
      if (viewInput) viewInput.value = v;
      document.querySelectorAll("#page-card [data-pkg-pane]").forEach(function (el) {
        show(el, el.getAttribute("data-pkg-pane") === v);
      });
      if (segmented) {
        Array.prototype.forEach.call(segmented.querySelectorAll("a.ds-segmented__item"), function (a) {
          var mine = (new URL(a.href, location.href).searchParams.get("view") || "installed") === v;
          if (mine) a.setAttribute("aria-current", "true");
          else a.removeAttribute("aria-current");
        });
      }
      if (count) count.textContent = "";
      clear(footOf(root));
      show($("pkg-jobs-discard-all"), false);
      syncControls(v);
      if (v === "installed") {
        if (installed) installedView.render(installed);
        else messageRow($("pkg-installed-rows"), M("detail-loading"), true);
      } else if (v === "jobs") {
        if (jobs) jobsView.render(jobs);
      } else {
        if (!marketView) marketView = initMarket(root, marketCtx);
        else marketView.reload();
      }
    }

    function switchView(v) {
      if (v === view) return;
      lastSearch[view] = location.search;
      ensurePop();
      try {
        history.pushState({ htmx: true, pkgView: v }, "", location.pathname + searchFor(v));
      } catch (e) {
        /* ignore */
      }
      var y = window.scrollY;
      applyView(v);
      window.scrollTo(window.scrollX, y);
    }

    if (segmented) {
      // Capture: ahead of the console's in-place navigation (htmx boost on
      // the link itself), which would swap the whole page in.
      segmented.addEventListener("click", function (e) {
        var a = e.target.closest && e.target.closest("a.ds-segmented__item");
        if (!a || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        e.stopPropagation();
        switchView(new URL(a.href, location.href).searchParams.get("view") || "installed");
        a.focus();
      }, true);
    }

    // Back / Forward. htmx restores history in window.onpopstate; while this
    // page is on screen, entries of this same page are handled here (the
    // view and its filters, in place) and every other one is handed on.
    var pagePath = location.pathname;
    var previousPop = null;
    var onPop = function (event) {
      if (root.isConnected && location.pathname === pagePath) {
        var v = params().get("view");
        v = v === "market" || v === "jobs" ? v : "installed";
        lastSearch[v] = location.search;
        if (v !== view) applyView(v);
        else {
          syncControls(v);
          if (v === "installed" && installed) installedView.render(installed);
          else if (v === "jobs" && jobs) jobsView.render(jobs);
          else if (v === "market" && marketView) marketView.reload();
        }
        return;
      }
      if (typeof previousPop === "function") return previousPop.call(this, event);
    };
    // Installed on top of whatever handles history at the moment this page
    // first pushes an entry (htmx sets its handler when the document is
    // ready, possibly after this script ran) — so ours runs first.
    // Once: a wrapper put around ours later (the console's unsaved-changes
    // guard) still calls it, and wrapping that again would loop.
    var popInstalled = false;
    function ensurePop() {
      if (popInstalled) return;
      popInstalled = true;
      previousPop = window.onpopstate;
      window.onpopstate = onPop;
    }
    marketCtx.ensurePop = ensurePop;
    activeStops.push(function () {
      if (window.onpopstate === onPop) window.onpopstate = previousPop;
    });

    // The one search box keeps its width whatever filters follow it: it
    // takes the free space first (up to its max-width), the spacer the rest.
    var searchBox = $("pkg-q") && $("pkg-q").closest(".ds-search");
    if (searchBox) searchBox.style.flexGrow = "1000";

    // ---- boot
    if (view === "market") marketView = initMarket(root, marketCtx);
    loadInstalled();
    loadJobs();
    var p = params();
    if (p.get("install")) {
      wizard.open(p.get("install"), p.get("version") || null);
      replaceParams({ install: null, version: null });
    } else if (p.get("job")) {
      wizard.fromJob(p.get("job"));
      replaceParams({ job: null });
    } else if (p.get("reindex")) {
      reindexJob.open(p.get("reindex"));
    }
  }

  /* ------------------------------------------------------ marketplace */

  function initMarket(root, ctx) {
    var rows = $("pkg-market-rows");
    var q = $("pkg-q");
    var errorBox = $("pkg-market-error");
    // The facet rail (inside the card) and, on phones, the same facets in
    // a sheet opened by the toolbar's "Filters (n)" button.
    var lists = [$("pkg-facet-list"), $("pkg-facet-sheet-list")].filter(Boolean);
    var sheet = $("pkg-facet-sheet");
    var sheetBtn = $("pkg-market-filters");
    var cache = {};
    var seq = 0;
    var timer = null;
    var lastFacets = null;
    var lastConfig = null;
    var expanded = {};
    var folded = {};
    messageRow(rows, M("detail-loading"), true);
    renderFacets();

    function state() {
      var p = params();
      return {
        q: p.get("q") || "",
        fhir: p.get("fhir"),
        country: p.get("country") || "",
        category: p.get("category") || "",
        publisher: p.get("publisher") || "",
        page: Math.max(1, parseInt(p.get("page") || "1", 10) || 1),
        pkg: p.get("pkg"),
      };
    }

    // The FHIR filter defaults to the endpoint's release (meta
    // hfs-fhir-version), else the server default.
    function fhirOf(s, config) {
      if (s.fhir === "all") return "";
      if (s.fhir) return s.fhir;
      var v = ENDPOINT_FHIR || (config && config.fhirVersion);
      return v ? String(v).toUpperCase() : "R4";
    }

    function sorted(obj) {
      return Object.keys(obj || {}).filter(Boolean).map(function (k) { return [k, obj[k]]; }).sort(function (a, b) {
        return (b[1] - a[1]) || a[0].localeCompare(b[0]);
      });
    }

    // One facet: a row per value (count right-aligned; the chosen one marked
    // and always listed), "Show all (n)" past six; a click toggles the value.
    function facetItem(key, value, labelText, count, on) {
      var c = {};
      c[key] = on ? null : value;
      var a = h("a", { class: "ds-filter-rail__item", href: hrefWith(c), "aria-current": on ? "true" : null, title: labelText, "data-facet": key, "data-value": value, "hx-boost": "false" }, [
        h("span", { class: "ds-filter-rail__label", text: labelText }),
        count != null ? h("span", { class: "count", text: num(count) }) : null,
      ]);
      a.addEventListener("click", function (ev) {
        ev.preventDefault();
        if (sheet && sheet.open && window.HfsDialog) window.HfsDialog.close(sheet, { force: true });
        change(c);
      });
      return a;
    }
    function facetGroup(title, key, items) {
      var open = !folded[key];
      var body = h("div", { class: "ds-facets__items" }, items);
      body.hidden = !open;
      var head = h("button", { type: "button", class: "ds-facets__head", "aria-expanded": open ? "true" : "false" }, [
        h("span", { text: title }), icon("chevron-down"),
      ]);
      head.addEventListener("click", function () {
        folded[key] = !folded[key];
        renderFacets();
      });
      return h("section", { class: "ds-facets__group", "data-facet-group": key }, [head, body]);
    }
    function valueGroup(title, key, entries, current, fmt) {
      var limit = expanded[key] ? entries.length : 6;
      var shown = entries.slice(0, limit);
      if (current && !shown.some(function (e) { return e[0] === current; })) {
        shown.push(entries.filter(function (e) { return e[0] === current; })[0] || [current, null]);
      }
      var items = shown.map(function (e) { return facetItem(key, e[0], fmt(e[0]), e[1], e[0] === current); });
      if (entries.length > 6) {
        items.push(button(expanded[key] ? M("facet-less") : M("facet-more", { count: num(entries.length) }), { variant: "ghost", onclick: function () {
          expanded[key] = !expanded[key];
          renderFacets();
        } }));
      }
      return facetGroup(title, key, items);
    }

    function applied(s) {
      return [s.fhir, s.country, s.category, s.publisher].filter(Boolean).length;
    }

    function renderFacets(facets, config) {
      if (facets) lastFacets = facets;
      if (config) lastConfig = config;
      var f = lastFacets || {};
      var s = state();
      var fhir = fhirOf(s, lastConfig || ctx.config);
      var n = applied(s);
      lists.forEach(function (list) {
        var nodes = [];
        if (n) {
          var clearAll = h("a", { class: "ds-btn ds-btn--ghost ds-facets__clear", id: list.id === "pkg-facet-list" ? "pkg-market-clear" : null, href: hrefWith({ fhir: null, country: null, category: null, publisher: null, page: null, pkg: null }), "hx-boost": "false" }, [icon("x"), h("span", { text: M("filter-clear") })]);
          clearAll.addEventListener("click", function (ev) {
            ev.preventDefault();
            if (sheet && sheet.open && window.HfsDialog) window.HfsDialog.close(sheet, { force: true });
            change({ fhir: null, country: null, category: null, publisher: null });
          });
          nodes.push(clearAll);
        }
        nodes.push(facetGroup(M("filter-fhir"), "fhir", [["R4", "FHIR R4"], ["R4B", "FHIR R4B"], ["R5", "FHIR R5"], ["all", M("market-all-fhir")]].map(function (e) {
          var on = e[0] === "all" ? !fhir : fhir === e[0];
          var c = { fhir: e[0] };
          var a = facetItem("fhir", e[0], e[1], null, on);
          // A FHIR version is chosen, never toggled off (one always applies).
          a.setAttribute("href", hrefWith(c));
          a.onclick = function (ev) { ev.preventDefault(); ev.stopImmediatePropagation(); if (sheet && sheet.open && window.HfsDialog) window.HfsDialog.close(sheet, { force: true }); change(c); };
          return a;
        })));
        nodes.push(valueGroup(M("filter-country"), "country", sorted(f.countries), s.country, countryName));
        nodes.push(valueGroup(M("filter-category"), "category", sorted(f.categories), s.category, function (v) { return v; }));
        nodes.push(valueGroup(M("filter-authority"), "publisher", sorted(f.authorities), s.publisher, function (v) { return v; }));
        clear(list);
        nodes.forEach(function (node) { list.appendChild(node); });
      });
      // The phone button counts the facets applied.
      if (sheetBtn) {
        var label = sheetBtn.querySelector("span");
        if (label) label.textContent = n ? M("facets") + " (" + num(n) + ")" : M("facets");
        sheetBtn.setAttribute("data-count", String(n));
      }
    }

    // A filter change replaces the entry (DESIGN.md § 6b); paging pushes.
    function change(changes, push) {
      changes.page = changes.page || null;
      changes.pkg = null;
      if (push) {
        if (ctx.ensurePop) ctx.ensurePop();
        try {
          history.pushState({ htmx: true, pkgView: "market" }, "", hrefWith(changes));
        } catch (e) {
          /* ignore */
        }
      } else replaceParams(changes);
      renderFacets();
      load();
    }

    function load() {
      var s = state();
      var mine = ++seq;
      if (q.value !== s.q) q.value = s.q;
      return ctx.configReady.then(function (config) {
        ctx.config = config;
        var query = new URLSearchParams();
        if (s.q) query.set("q", s.q);
        var fhir = fhirOf(s, config);
        if (fhir) query.set("fhirversion", fhir);
        if (s.country) query.set("country", s.country);
        if (s.category) query.set("category", s.category);
        if (s.publisher) query.set("authority", s.publisher);
        query.set("offset", String((s.page - 1) * PAGE));
        query.set("limit", String(PAGE));
        return api("/registry/marketplace?" + query.toString()).then(function (res) {
          if (mine !== seq || !root.isConnected || !ctx.current()) return;
          var body = res.body || {};
          clear(errorBox);
          if (!res.ok || body.available === false) {
            errorBox.appendChild(alertBox("warn", M("market-unavailable", { detail: body.error || failure(res) }), ""));
            show(errorBox, true);
          } else show(errorBox, false);
          renderFacets(body.facets || {}, config);
          var results = body.results || [];
          var total = body.total || 0;
          if (ctx.count) ctx.count.textContent = body.available === false ? "" : M("market-count", { count: num(total) });
          var foot = footOf(root);
          clear(foot);
          if (!results.length) {
            messageRow(rows, body.available === false ? M("market-unavailable", { detail: body.error || failure(res) }) : M("market-empty"));
            return;
          }
          var pages = Math.ceil(total / PAGE);
          if (pages > 1 && foot) {
            var from = (s.page - 1) * PAGE + 1;
            foot.appendChild(pager(M("page-summary", { from: num(from), to: num(from + results.length - 1), total: num(total) }),
              s.page > 1 ? function () { change({ page: s.page - 1 === 1 ? null : String(s.page - 1) }, true); } : null,
              s.page < pages ? function () { change({ page: String(s.page + 1) }, true); } : null));
          }
          clear(rows);
          var L = labelsOf(rows);
          results.forEach(function (e) {
            cache[e.name] = e;
            var latest = e.latest || "";
            var lastEdition = (e.editions || []).filter(function (ed) { return ed.version === latest; })[0] || (e.editions || [])[(e.editions || []).length - 1] || {};
            var open = h("a", { class: "ds-row-link", href: hrefWith({ pkg: e.name }), "data-no-origin": "", "hx-boost": "false" }, [h("span", { class: "ds-trunc", title: e.title || e.name, text: e.title || e.name })]);
            open.addEventListener("click", function (ev) {
              ev.preventDefault();
              detail(e.name, ev.currentTarget);
            });
            var installedBadge = e.installed && e.installed.length ? badge("ok", M("installed-versions", { versions: e.installed.join(", ") }), "installed") : h("span", { class: "ds-muted", text: "—" });
            rows.appendChild(h("tr", null, [
              primaryCell(L[0], open, [h("span", { class: "ds-cell-sub ds-trunc ds-mono", title: e.name, text: e.name }), short(e.description)]),
              td(L[1], [h("span", { text: e.authority || "—" }), h("span", { class: "ds-cell-sub", text: [countryName(e.country), e.category].filter(Boolean).join(" · ") })]),
              td(L[2], [h("code", { class: "ds-mono", text: latest || "—" }), (lastEdition.fhirVersions || []).length ? h("span", { class: "ds-cell-sub", text: "FHIR " + lastEdition.fhirVersions.join(", ") }) : null]),
              td(L[3], [installedBadge]),
              td(L[4], [h("div", { class: "ds-row-actions" }, [button(M("install"), { onclick: function () { ctx.wizard.open(e.name, latest || null); } })])], "ds-actions-cell"),
            ]));
          });
          if (s.pkg && cache[s.pkg]) detail(s.pkg, null, true);
        });
      });
    }

    // ---- the guide's detail panel (versions with dates, links, install)
    var dlg = $("pkg-market-detail");
    var installLatest = $("pkg-md-install");
    var shownEntry = null;
    function detail(name, trigger, quiet) {
      var e = cache[name];
      if (!e || !dlg) return;
      shownEntry = e;
      $("pkg-market-detail-title").textContent = e.title || e.name;
      $("pkg-md-id").textContent = e.name;
      $("pkg-md-desc").textContent = e.description || "";
      fillFacts($("pkg-md-facts"), [
        [M("filter-authority"), e.authority || ""],
        [M("filter-country"), countryName(e.country)],
        [M("filter-category"), e.category || ""],
        [M("col-latest"), e.latest ? h("code", { class: "ds-mono", text: e.latest }) : ""],
        [M("meta-status"), e.installed && e.installed.length ? badge("ok", M("installed-versions", { versions: e.installed.join(", ") }), "installed") : M("not-installed")],
        [M("meta-canonical"), e.canonical ? h("a", { href: e.canonical, target: "_blank", rel: "noopener noreferrer", class: "ds-mono" }, [e.canonical, " ", icon("external")]) : ""],
      ]);
      installLatest.querySelector("span").textContent = e.latest ? M("install-latest", { version: e.latest }) : M("install");
      var tbody = $("pkg-md-versions");
      messageRow(tbody, M("detail-loading"), true);
      var editions = {};
      (e.editions || []).forEach(function (ed) { editions[ed.version] = ed; });
      api("/registry/versions/" + encodeURIComponent(e.name)).then(function (res) {
        if (shownEntry !== e) return;
        var list = (res.body && res.body.versions) || [];
        if (!list.length) {
          list = Object.keys(editions).sort(compareVersions).reverse().map(function (v) { return { version: v, fhirVersion: (editions[v].fhirVersions || [])[0] }; });
        }
        clear(tbody);
        if (!list.length) {
          messageRow(tbody, res.ok ? M("market-empty") : M("request-failed", { detail: failure(res) }));
          return;
        }
        var L = labelsOf(tbody);
        list.slice(0, 40).forEach(function (v) {
          var have = (e.installed || []).indexOf(v.version) >= 0;
          var ed = editions[v.version];
          tbody.appendChild(h("tr", null, [
            td(L[0], [h("code", { class: "ds-mono", text: v.version }), ed && ed.name ? h("span", { class: "ds-cell-sub", text: ed.name }) : null], "ds-primary-cell"),
            td(L[1], [h("span", { text: v.fhirVersion || (ed && (ed.fhirVersions || []).join(", ")) || "—" })]),
            td(L[2], [h("span", { text: v.date ? day(v.date) : "—" })], "ds-nowrap"),
            td(L[3], [h("div", { class: "ds-row-actions" }, [have ? badge("ok", M("state-installed"), "installed") : button(M("install"), { variant: "ghost", onclick: function () { closeDetail(); ctx.wizard.open(e.name, v.version); } })])], "ds-actions-cell"),
          ]));
        });
      });
      replaceParams({ pkg: e.name });
      if (!dlg.open) {
        if (window.HfsDialog) window.HfsDialog.open(dlg, trigger || null);
        else if (dlg.showModal) dlg.showModal();
      }
    }
    function closeDetail() {
      if (!dlg) return;
      if (window.HfsDialog) window.HfsDialog.close(dlg, { force: true });
      else dlg.close();
    }
    if (dlg) {
      dlg.addEventListener("close", function () {
        shownEntry = null;
        replaceParams({ pkg: null });
      });
      installLatest.addEventListener("click", function () {
        var e = shownEntry;
        if (!e) return;
        closeDetail();
        setTimeout(function () { ctx.wizard.open(e.name, e.latest || null); }, 160);
      });
    }

    q.addEventListener("input", function () {
      if (!ctx.current()) return;
      clearTimeout(timer);
      timer = setTimeout(function () {
        change({ q: q.value.trim() || null });
      }, 300);
    });
    activeStops.push(function () { clearTimeout(timer); });
    load();
    return { reload: load };
  }

  /* ---------------------------------------------------------- detail */

  function initDetail(root) {
    var name = root.getAttribute("data-name");
    var version = root.getAttribute("data-version");
    var busy = $("pkg-detail-busy");
    var error = $("pkg-detail-error");
    var body = $("pkg-detail-body");
    var detail = null;
    var all = [];
    var upgrade = $("pkg-upgrade");
    var remover = makeRemove({
      onRemoved: function () {
        var a = h("a", { href: "/ui/packages", hidden: true });
        root.appendChild(a);
        a.click();
        a.remove();
      },
    });

    // One type's resources: the id links into the Resources browser, the
    // canonical / note columns only when some row has one, 25 rows and then
    // "Show all".
    function resourcesTable(type, rows, everything) {
      var hasUrl = rows.some(function (r) { return !!r.url; });
      var notes = rows.map(function (r) {
        var note = [];
        if (r.preexisting) note.push(M("res-preexisting"));
        if (r.sharedWith && r.sharedWith.length) note.push(M("res-shared", { packages: r.sharedWith.join(", ") }));
        return note.join(" · ");
      });
      var hasNote = notes.some(function (n) { return !!n; });
      var shown = everything ? rows : rows.slice(0, 25);
      var tbody = h("tbody");
      shown.forEach(function (r, i) {
        var idCell = h("td", { class: "ds-trunc-cell", "data-label": M("col-id") });
        if (r.target === "hfs" && r.id) {
          idCell.appendChild(h("a", { class: "ds-trunc", title: r.id, href: "/ui/resources?url=" + encodeURIComponent(type + "?_id=" + r.id), text: r.id }));
        } else {
          idCell.appendChild(h("span", { class: "ds-muted", text: "—" }));
        }
        var cells = [idCell];
        if (hasUrl) {
          var url = r.url ? r.url + (r.version ? "|" + r.version : "") : "";
          cells.push(h("td", { class: "ds-trunc-cell", "data-label": M("col-url") }, [url ? h("span", { class: "ds-trunc ds-mono", title: url, text: url }) : ""]));
        }
        cells.push(h("td", { class: "ds-nowrap", "data-label": M("col-where"), text: r.target === "hts" ? M("target-hts") : M("target-hfs") }));
        if (hasNote) cells.push(h("td", { "data-label": M("col-note"), text: notes[i] }));
        tbody.appendChild(h("tr", null, cells));
      });
      var head = [h("th", { scope: "col", text: M("col-id") })];
      if (hasUrl) head.push(h("th", { scope: "col", text: M("col-url") }));
      head.push(h("th", { scope: "col", text: M("col-where") }));
      if (hasNote) head.push(h("th", { scope: "col", text: M("col-note") }));
      var wrap = h("div", { class: "ds-stack ds-gap-sm" }, [
        h("div", { class: "ds-table-wrap", tabindex: "0" }, [
          h("table", { class: "ds-table ds-table--dense ds-table--fixed ds-table--stack" }, [h("thead", null, [h("tr", null, head)]), tbody]),
        ]),
      ]);
      if (!everything && rows.length > shown.length) {
        var more = button(M("show-all", { count: num(rows.length) }), { variant: "ghost" });
        more.addEventListener("click", function () {
          wrap.replaceWith(resourcesTable(type, rows, true));
        });
        wrap.appendChild(h("div", null, [more]));
      }
      return wrap;
    }

    // Resources of one type in the Resources browser, filtered to the ones
    // this package wrote (an _id list; a very long one opens the type).
    function browseHref(type, rows) {
      var ids = rows.filter(function (r) { return r.target === "hfs" && r.id; }).map(function (r) { return r.id; });
      if (!ids.length) return null;
      if (ids.length > 100) return "/ui/resources?type=" + encodeURIComponent(type);
      return "/ui/resources?url=" + encodeURIComponent(type + "?_id=" + ids.join(","));
    }

    function render(d) {
      detail = d;
      $("pkg-detail-lede").textContent = d.title || d.description || "";
      var meta = $("pkg-meta");
      fillFacts(meta, [
        [M("meta-status"), h("span", { class: "ds-cluster ds-gap-xs" }, [stateBadge(d.status), d.explicit === false ? badge("muted", M("dependency-of"), "dependency") : null])],
        [M("col-version"), h("code", { class: "ds-mono", text: d.version })],
        [M("meta-fhir"), (d.fhirVersions || []).join(", ")],
        [M("meta-installed-at"), when(d.installedAt)],
        [M("col-resources"), num(d.resourceCount || 0)],
        [M("meta-canonical"), d.canonical ? h("code", { class: "ds-mono", text: d.canonical }) : ""],
        [M("meta-source"), d.source ? h("code", { class: "ds-mono", text: d.source }) : ""],
        [M("meta-sha1"), d.sha1 ? h("span", null, [h("code", { class: "ds-mono", text: d.sha1 }), d.shasumVerified ? " · " + M("meta-verified") : ""]) : ""],
        [M("meta-requested-by"), d.requestedBy || ""],
      ]);

      var deps = clear($("pkg-deps"));
      var resolved = d.resolved || {};
      var depNames = Object.keys(d.dependencies || {});
      var DL = labelsOf(deps);
      if (!depNames.length) messageRow(deps, M("detail-no-dependencies"));
      depNames.forEach(function (dep) {
        var target = resolved[dep] || "";
        var label;
        if (target === "embedded") label = badge("muted", M("dep-embedded"), "embedded");
        else if (target === "skipped") label = badge("muted", M("dep-skipped"), "skipped");
        else if (target.indexOf("#") > 0) {
          var p = splitSpec(target);
          label = h("a", { href: packageHref(p[0], p[1]), class: "ds-mono", text: target });
        } else label = badge("danger", M("dep-missing"), "missing");
        deps.appendChild(h("tr", null, [
          td(DL[0], [h("span", { class: "ds-trunc ds-mono", title: dep + "#" + d.dependencies[dep], text: dep + "#" + d.dependencies[dep] })], "ds-trunc-cell"),
          td(DL[1], [label]),
        ]));
      });
      var dependents = clear($("pkg-dependents"));
      var PL = labelsOf(dependents);
      if (!(d.dependents || []).length) messageRow(dependents, M("detail-no-dependents"));
      (d.dependents || []).forEach(function (k) {
        var p = splitSpec(k);
        dependents.appendChild(h("tr", null, [td(PL[0], [h("a", { class: "ds-row-link ds-mono", href: packageHref(p[0], p[1]), text: k })], "ds-primary-cell")]));
      });

      $("pkg-resources-count").textContent = M("detail-resources-count", { count: num(d.resourceCount || 0) });
      var resources = d.resources || {};
      var cqlLink = clear($("pkg-cql"));
      if (cqlLink && ["Library", "Measure", "PlanDefinition"].some(function (t) {
        return (resources[t] || []).some(function (r) { return r.target === "hfs"; });
      })) {
        cqlLink.appendChild(linkButton(M("cql-link"), "/ui/cql?package=" + encodeURIComponent(name + "#" + version), { variant: "ghost" }));
      }
      show(cqlLink, !!(cqlLink && cqlLink.firstChild));
      var typeRows = clear($("pkg-types"));
      var TL = labelsOf(typeRows);
      var types = Object.keys(resources);
      if (!types.length) messageRow(typeRows, M("detail-no-resources"));
      types.forEach(function (type) {
        var rows = resources[type];
        var hts = rows.filter(function (r) { return r.target === "hts"; }).length;
        var expand = button(M("show-resources"), { variant: "ghost" });
        expand.setAttribute("aria-expanded", "false");
        var href = browseHref(type, rows);
        var row = h("tr", null, [
          td(TL[0], [h("strong", { text: type })], "ds-nowrap"),
          td(TL[1], [h("span", { text: num(rows.length) })], "num ds-num"),
          td(TL[2], [h("span", { text: hts === rows.length ? M("target-hts") : hts ? M("target-hfs") + " · " + M("target-hts") + " " + num(hts) : M("target-hfs") })]),
          td(TL[3], [h("div", { class: "ds-row-actions" }, [href ? linkButton(M("res-browse-package"), href, { variant: "ghost" }) : null, expand])], "ds-actions-cell"),
        ]);
        var detailRow = null;
        expand.addEventListener("click", function () {
          var open = expand.getAttribute("aria-expanded") === "true";
          expand.setAttribute("aria-expanded", open ? "false" : "true");
          if (open) {
            if (detailRow) detailRow.hidden = true;
            return;
          }
          if (!detailRow) {
            detailRow = h("tr", null, [h("td", { colspan: "4" }, [resourcesTable(type, rows, false)])]);
            row.after(detailRow);
          }
          detailRow.hidden = false;
        });
        typeRows.appendChild(row);
      });
      show(body, true);
      versions();
    }

    // Installed versions of this package next to what the registry offers.
    function versions() {
      var tbody = $("pkg-versions");
      if (!tbody) return;
      messageRow(tbody, M("detail-loading"), true);
      Promise.all([api(""), api("/registry/versions/" + encodeURIComponent(name))]).then(function (r) {
        all = ((r[0].body && r[0].body.packages) || []).filter(function (p) { return p.name === name; });
        var mine = {};
        all.forEach(function (p) { mine[p.version] = p; });
        var reg = (r[1].body && r[1].body.versions) || [];
        var latest = r[1].body && (r[1].body.latest || (reg[0] && reg[0].version));
        var list = reg.slice();
        all.forEach(function (p) {
          if (!list.some(function (v) { return v.version === p.version; })) list.push({ version: p.version });
        });
        list.sort(function (a, b) { return compareVersions(b.version, a.version); });
        clear(tbody);
        var L = labelsOf(tbody);
        if (!r[1].ok && !all.length) {
          messageRow(tbody, M("detail-versions-unavailable", { detail: failure(r[1]) }));
        }
        var top = all.map(function (p) { return p.version; }).sort(compareVersions).pop() || version;
        list.slice(0, 30).forEach(function (v) {
          var have = mine[v.version];
          var status = v.version === version ? badge("accent", M("version-this"), "this")
            : have ? badge("ok", M("state-installed"), "installed")
              : h("span", { class: "ds-muted", text: M("version-available") });
          var newer = compareVersions(v.version, top) > 0 && v.version.indexOf("-") < 0;
          var action = have
            ? (v.version !== version ? linkButton(M("detail"), packageHref(name, v.version), { variant: "ghost" }) : null)
            : linkButton(newer ? M("upgrade-to", { version: v.version }) : M("install"), "/ui/packages?install=" + encodeURIComponent(name) + "&version=" + encodeURIComponent(v.version), { variant: "ghost" });
          tbody.appendChild(h("tr", null, [
            td(L[0], [h("code", { class: "ds-mono", text: v.version }), v.version === latest ? h("span", { class: "ds-cell-sub", text: M("latest-tag") }) : null], "ds-primary-cell"),
            td(L[1], [status]),
            td(L[2], [h("span", { text: v.date ? day(v.date) : "—" })], "ds-nowrap"),
            td(L[3], [h("span", { text: v.fhirVersion || "—" })]),
            td(L[4], [h("div", { class: "ds-row-actions" }, [action])], "ds-actions-cell"),
          ]));
        });
        if (!tbody.firstChild) messageRow(tbody, M("detail-versions-unavailable", { detail: failure(r[1]) }));
        // The head's upgrade action names the version it upgrades to.
        if (upgrade) {
          var up = latest && compareVersions(latest, top) > 0 && version === top ? latest : null;
          show(upgrade, !!up);
          if (up) {
            upgrade.setAttribute("href", "/ui/packages?install=" + encodeURIComponent(name) + "&version=" + encodeURIComponent(up));
            upgrade.querySelector("span").textContent = M("upgrade-to", { version: up });
          }
        }
      });
    }

    function load() {
      return api("/" + encodeURIComponent(name) + "/" + encodeURIComponent(version)).then(function (res) {
        show(busy, false);
        if (res.status === 404) {
          clear(error).appendChild(alertBox("warn", M("detail-not-installed", { package: name + "#" + version }), ""));
          show(error, true);
          return;
        }
        if (!res.ok || !res.body) {
          clear(error).appendChild(alertBox("danger", M("request-failed", { detail: failure(res) }), ""));
          show(error, true);
          return;
        }
        render(res.body);
      });
    }

    var removeBtn = $("pkg-remove");
    if (removeBtn) {
      removeBtn.addEventListener("click", function (e) {
        remover.open({ name: name, version: version, dependents: (detail && detail.dependents) || [] }, e.currentTarget);
      });
    }
    load();

    // This package's SearchParameters the endpoint's index still misses.
    var reindexBox = $("pkg-detail-reindex");
    if (reindexBox) {
      fhirFetch("/$reindex-status").then(function (res) {
        if (!reindexBox.isConnected) return;
        var n = pendingFor(res.ok && res.body ? pendingOf(res.body) : null, name + "#" + version);
        if (!n) return;
        clear(reindexBox).appendChild(alertBox("info", "", M("reindex-detail-notice", { count: num(n) }), [
          h("div", { class: "ds-cluster ds-gap-sm" }, [linkButton(M("reindex-detail-go"), "/ui/packages", { variant: "ghost", icon: "arrow-right" })]),
        ]));
        show(reindexBox, true);
      });
    }
  }

  /* Lifecycle (shell.js): this file loads once per document; the per-page
     work runs for every matching element on load and after each in-place
     swap (HM.page), or once on load without the persistent shell. */
  function onPage(name, selector, init) {
    if (window.HM && window.HM.page) {
      window.HM.page(name, { selector: selector, init: init });
      return;
    }
    var go = function () {
      document.querySelectorAll(selector).forEach(function (el) { init(el); });
    };
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", go);
    else go();
  }

  onPage("packages-app", "#pkg-app", function (el) {
    initApp(el);
    return stopAllPolls;
  });
  onPage("packages-detail", "#pkg-detail", function (el) {
    initDetail(el);
    return stopAllPolls;
  });
})();
