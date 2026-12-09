/*
 * HfsExplain — explained failures (DESIGN.md § 5, ds::explain).
 *
 * Turns coded problems into grouped, localized explanations: what happened,
 * why, what to do, with the raw messages in a disclosure. A problem is
 *   { code, details, message, package, resource, warning }
 * as a package job reports it (`errors[]` / `warnings[]`, crates/rest
 * packages/jobs.rs JobError) or as HfsExplain.fromOutcome reads it from an
 * OperationOutcome (issue.details.coding in the error-code CodeSystem +
 * the error-detail extension, crates/rest/src/explain.rs).
 *
 *   HfsExplain.group(problems)                 -> groups, errors first
 *   HfsExplain.render(container, problems, opts) -> appends one ds::explain
 *       alert per group; opts.context "package" | "rest", opts.version (the
 *       endpoint's release when a problem does not name it), opts.actions(g)
 *       -> extra nodes (buttons) for a group
 *   HfsExplain.fromOutcome(outcome)            -> problems
 *   HfsExplain.retryable(code)                 -> an outage, worth retrying
 *
 * Strings come from #explain-messages (partials/explain-messages.html,
 * locales/<l>/explain.ftl); icons from its #explain-icons template. Every
 * DOM write uses textContent: messages and package data are untrusted.
 */
(function () {
  "use strict";

  var CODE_SYSTEM = "https://medweave.healthymind.tech/fhir/CodeSystem/error-code";
  var DETAIL_EXTENSION = "https://medweave.healthymind.tech/fhir/StructureDefinition/error-detail";
  var RETRYABLE = { registry_unreachable: true, terminology_unreachable: true, storage_error: true };
  var KNOWN = {
    resource_type_not_in_version: true, unknown_resource_type: true, invalid_json: true,
    unreadable_entry: true, invalid_resource: true, profile_validation_failed: true,
    package_not_found: true, dependency_not_found: true, package_fhir_version_mismatch: true,
    package_fhir_version_incompatible: true, registry_unreachable: true, registry_off: true,
    terminology_unreachable: true, terminology_rejected: true, version_conflict: true,
    storage_error: true, permission_denied: true, preview_discarded: true, preview_consumed: true, preview_superseded: true,
    install_cancelled: true, reindex_running: true, reindex_failed: true, reindex_interrupted: true,
    reindex_resource_rejected: true, unknown: true,
  };
  var MAX_LINES = 200;

  function messages() {
    return document.getElementById("explain-messages");
  }

  function raw(key) {
    var el = messages();
    return el ? el.getAttribute("data-m-" + key) : null;
  }

  function M(key, values) {
    var text = raw(key);
    if (text == null) text = key;
    if (values) {
      text = text.replace(/%([a-z_]+)%/g, function (all, name) {
        return Object.prototype.hasOwnProperty.call(values, name) && values[name] != null ? String(values[name]) : all;
      });
    }
    return text;
  }

  function h(tag, attrs, children) {
    var node = document.createElement(tag);
    Object.keys(attrs || {}).forEach(function (k) {
      var v = attrs[k];
      if (v == null || v === false) return;
      if (k === "text") node.textContent = v;
      else if (k === "class") node.className = v;
      else node.setAttribute(k, v === true ? "" : v);
    });
    (children || []).forEach(function (c) {
      if (c == null || c === false) return;
      node.appendChild(typeof c === "string" ? document.createTextNode(c) : c);
    });
    return node;
  }

  function icon(name) {
    var tpl = document.getElementById("explain-icons");
    var src = tpl && tpl.content ? tpl.content.querySelector('[data-icon="' + name + '"]') : null;
    var svg = src && src.querySelector("svg");
    return svg ? svg.cloneNode(true) : null;
  }

  function retryable(code) {
    return !!RETRYABLE[code];
  }

  function codeOf(p) {
    return p && p.code && KNOWN[p.code] ? p.code : "unknown";
  }

  function details(p) {
    return (p && p.details && typeof p.details === "object") ? p.details : {};
  }

  /* Problems with the same cause (and severity, and example-ness) form one
     group; failures come before skipped items, then first-seen order. */
  function group(problems) {
    var groups = [];
    var byKey = {};
    (problems || []).forEach(function (p) {
      if (!p) return;
      var code = codeOf(p);
      var d = details(p);
      var example = code === "resource_type_not_in_version" && d.example === true;
      // A dependency left out for its release is its own group, apart from
      // the requested package's refusal.
      var dependency = code === "package_fhir_version_incompatible" && d.dependency === true;
      var key = code + "|" + (p.warning ? "w" : "e") + "|" + (example ? "x" : "") + (dependency ? "d" : "");
      var g = byKey[key];
      if (!g) {
        g = byKey[key] = { key: key, code: code, warning: !!p.warning, example: example, dependency: dependency, items: [], retryable: false };
        groups.push(g);
      }
      g.items.push(p);
      if (!p.warning && (p.retryable || retryable(code))) g.retryable = true;
    });
    // The plan's warning that repeats a refusal already shown as an error
    // (same cause, the requested package) adds nothing.
    groups = groups.filter(function (g) {
      return !(g.warning && !g.dependency && g.code === "package_fhir_version_incompatible" &&
        byKey[g.code + "|e|"]);
    });
    return groups.filter(function (g) { return !g.warning; }).concat(groups.filter(function (g) { return g.warning; }));
  }

  function unique(values) {
    var seen = {};
    return values.filter(function (v) {
      if (v == null || v === "" || seen[v]) return false;
      seen[v] = true;
      return true;
    });
  }

  function packageName(key) {
    return String(key || "").split("#")[0];
  }

  /* The release to use instead: the neighbour of the endpoint's release
     when it has the type (R4 -> R4B), else the first that has it. */
  function nearRelease(available, version) {
    var neighbour = { R4: "R4B", R4B: "R4" }[version];
    if (neighbour && available.indexOf(neighbour) >= 0) return neighbour;
    return available[0] || "";
  }

  /* The package edition for `near`: hl7.fhir.uv.subscriptions-backport.r4 ->
     …r4b. Packages without a release suffix get a generic phrase. */
  function altPackage(pkg, near) {
    var name = packageName(pkg);
    if (name && near && /\.(r4|r4b|r5|r6)$/.test(name)) {
      return name.replace(/\.(r4|r4b|r5|r6)$/, "." + near.toLowerCase());
    }
    return M("other-edition", { near: near });
  }

  function values(g, opts) {
    var sep = raw("list-separator") || " / ";
    var first = g.items[0] || {};
    var d = details(first);
    var version = d.fhirVersion || (opts && opts.version) || "";
    var available = Array.isArray(d.availableIn) ? d.availableIn : (d.availableIn ? [d.availableIn] : []);
    var near = nearRelease(available, version);
    var pkgVersions = Array.isArray(d.packageFhirVersions) ? d.packageFhirVersions.join(sep) : (d.packageFhirVersions || "");
    return {
      count: g.items.length,
      type: unique(g.items.map(function (p) { return details(p).resourceType; })).join(sep),
      version: version,
      available: available.join(sep),
      near: near,
      alt: altPackage(d.package || first.package, near),
      package: d.package || first.package || "",
      dependency: unique(g.items.map(function (p) {
        var dep = details(p).dependency;
        return typeof dep === "string" ? dep : p.resource;
      })).join(sep),
      packageversions: pkgVersions,
      written: g.items.reduce(function (n, p) { return n + (Number(details(p).written) || 0); }, 0),
    };
  }

  function texts(g, opts) {
    var v = values(g, opts);
    var base = g.code;
    var variant = "";
    if (g.code === "resource_type_not_in_version") {
      if (opts && opts.context === "rest") variant = "-rest";
      else if (g.example) variant = "-example";
    }
    // R5 is not interchangeable with R4/R4B (unlike R4 <-> R4B): say why,
    // in the direction of the mismatch.
    if (g.code === "package_fhir_version_incompatible") {
      var r5 = /(^|[^\d.])5\.\d|R5/i;
      if (g.dependency) variant = "-dependency";
      else if (/^R5$/i.test(v.version)) variant = "-to-r5";
      else if (r5.test(v.packageversions)) variant = "-from-r5";
    }
    var pick = function (part) {
      var k = base + "-" + part + variant;
      if (raw(k) != null) return M(k, v);
      k = base + "-" + part;
      return raw(k) != null ? M(k, v) : "";
    };
    return { title: pick("title"), cause: pick("cause"), action: pick("action") };
  }

  function line(p) {
    var d = details(p);
    var where = [p.package, d.path || p.resource].filter(Boolean).join(" · ");
    return (where ? where + " — " : "") + (p.message || "");
  }

  function renderGroup(g, opts) {
    var tone = g.warning ? "warn" : "danger";
    var t = texts(g, opts);
    var glyph = tone === "warn" ? "alert" : "x-circle";
    var body = h("div", { class: "ds-alert__body" }, [
      h("p", { class: "ds-alert__title", text: t.title }),
      t.cause ? h("p", { class: "ds-alert__text", text: t.cause }) : null,
      t.action ? h("p", { class: "ds-alert__text", "data-explain-action": true }, [h("strong", { text: M("what-to-do") }), " " + t.action]) : null,
    ]);
    var extra = opts && opts.actions ? opts.actions(g) : null;
    if (extra && extra.length) {
      body.appendChild(h("div", { class: "ds-cluster ds-gap-sm" }, extra));
    }
    var lines = g.items.slice(0, MAX_LINES).map(line);
    if (g.items.length > MAX_LINES) lines.push(M("more", { count: g.items.length - MAX_LINES }));
    if (lines.join("").trim()) {
      body.appendChild(h("details", { class: "ds-details-log", "data-explain-raw": true }, [
        h("summary", { text: M("items", { count: g.items.length }) }),
        h("pre", { text: lines.join("\n") }),
      ]));
    }
    return h("div", {
      class: "ds-alert ds-alert--" + tone,
      role: tone === "danger" ? "alert" : "status",
      "data-explain": g.code,
      "data-explain-severity": g.warning ? "warning" : "error",
    }, [icon(glyph), body]);
  }

  function render(container, problems, opts) {
    var groups = group(problems);
    groups.forEach(function (g) {
      container.appendChild(renderGroup(g, opts || {}));
    });
    return groups;
  }

  /* The coded problems of an OperationOutcome (errors and fatals; warnings
     as warnings). Issues without our code get "unknown" — or, for an HTTP
     status that says it all, the code the status implies. */
  function fromOutcome(outcome, status) {
    var issues = (outcome && outcome.issue) || [];
    return issues.filter(function (i) {
      return i && i.severity !== "information";
    }).map(function (issue) {
      var coding = ((issue.details && issue.details.coding) || []).filter(function (c) {
        return c && c.system === CODE_SYSTEM;
      })[0];
      var d = {};
      (issue.extension || []).forEach(function (ext) {
        if (!ext || ext.url !== DETAIL_EXTENSION) return;
        (ext.extension || []).forEach(function (f) {
          var value = f.valueString != null ? f.valueString : f.valueBoolean != null ? f.valueBoolean : f.valueInteger;
          if (f.url === "availableIn" || f.url === "packageFhirVersions") {
            (d[f.url] = d[f.url] || []).push(value);
          } else {
            d[f.url] = value;
          }
        });
      });
      var code = coding ? coding.code : null;
      if (!code && status === 422) code = "profile_validation_failed";
      if (!code && status === 412) code = "version_conflict";
      if (!code && (status === 401 || status === 403)) code = "permission_denied";
      return {
        code: code || "unknown",
        details: d,
        message: issue.diagnostics || (issue.details && issue.details.text) || "",
        warning: issue.severity === "warning",
      };
    });
  }

  /* An editor's status line: the explained failure of a save when the
     OperationOutcome carries (or its HTTP status implies) a cause the
     catalogue explains; `false` (nothing rendered) otherwise, so the caller
     keeps its plain message. */
  function intoStatus(status, outcome, httpStatus, opts) {
    if (!status || !messages()) return false;
    var problems = fromOutcome(outcome, httpStatus).filter(function (p) { return p.code !== "unknown"; });
    if (!problems.length) return false;
    status.textContent = "";
    // The status line's own error look (a danger alert) gives way to the
    // explanation's alerts.
    status.classList.remove("ds-alert", "ds-alert--danger");
    render(status, problems, Object.assign({ context: "rest" }, opts || {}));
    return true;
  }

  window.HfsExplain = {
    group: group,
    render: render,
    fromOutcome: fromOutcome,
    intoStatus: intoStatus,
    retryable: retryable,
    message: M,
  };
})();
