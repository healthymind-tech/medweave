/*
 * CQL logic console (/ui/cql…): draws the server-computed graphs as SVG and
 * the per-define logic trees as nested lists.
 *
 * Layout is done server-side (crates/ui/src/cql/layout.rs): every node
 * carries `layer` (0 = data / external, higher = uses more) and `order`
 * within its layer; this script only maps them to pixels, roots on the left.
 *
 * Everything written to the DOM goes through textContent or element
 * construction: CQL, ELM and resource text is untrusted data. Links are
 * only ever set to same-origin console paths the server built.
 *
 * Strings come from #cql-messages (data-m-<key> = Fluent cql-js-<key>),
 * %name% placeholders filled here.
 */
(function () {
  "use strict";

  var SVG = "http://www.w3.org/2000/svg";
  var MSG = (document.getElementById("cql-messages") || { dataset: {} }).dataset;

  function M(key, values) {
    var camel = "m" + key.replace(/(^|-)([a-z0-9])/g, function (_, __, c) {
      return c.toUpperCase();
    });
    var text = MSG[camel];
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

  function s(tag, attrs) {
    var node = document.createElementNS(SVG, tag);
    Object.keys(attrs || {}).forEach(function (k) {
      node.setAttribute(k, attrs[k]);
    });
    return node;
  }

  function clear(node) {
    while (node && node.firstChild) node.removeChild(node.firstChild);
    return node;
  }

  /** Only console paths the server produced are ever used as links. */
  function safeHref(href) {
    return typeof href === "string" && /^\/ui\//.test(href) ? href : null;
  }

  function ellipsis(text, max) {
    return text.length > max ? text.slice(0, max - 1) + "…" : text;
  }

  /* ---------------------------------------------------------- graph */

  var NODE_W = 230;
  // 40 px tall on touch screens: each node is a tap target (DESIGN.md § 4a).
  var NODE_H = window.matchMedia && window.matchMedia("(pointer: coarse)").matches ? 40 : 34;
  var GAP_X = 64;
  var GAP_Y = 12;
  var PAD = 12;

  function kindClass(kind) {
    switch (kind) {
      case "Library": return "library";
      case "Measure": return "measure";
      case "PlanDefinition": return "plan";
      case "ActivityDefinition": return "activity";
      default: return String(kind || "define").toLowerCase();
    }
  }

  /**
   * Draws `graph` into `container`. Returns an API to select a node.
   * options.onSelect(node) is called on click / Enter; options.navigate
   * makes a click follow the node's href instead.
   */
  function drawGraph(container, graph, options) {
    clear(container);
    var layers = Math.max(1, graph.layers || 1);
    var rows = 0;
    graph.nodes.forEach(function (n) {
      rows = Math.max(rows, n.order + 1);
    });
    var width = PAD * 2 + layers * NODE_W + (layers - 1) * GAP_X;
    var height = PAD * 2 + rows * NODE_H + Math.max(0, rows - 1) * GAP_Y;
    var pos = {};
    var nodeW = NODE_W;
    // A phone shows a few hundred pixels of a graph laid out left to right
    // (RWD-14): there the layers run top to bottom instead, each layer's
    // nodes filling the width row by row, and the box grows with the page
    // rather than scrolling inside it.
    var room = container.clientWidth;
    var vertical = room > 0 && room < 640 && room < width;
    container.classList.toggle("ds-scroll-x--fit", vertical);
    if (vertical) {
      var perRow = Math.max(1, Math.floor((room - PAD * 2 + GAP_Y) / (NODE_W + GAP_Y)));
      // One node per row: it takes the whole width (more of its label shows).
      nodeW = perRow === 1 ? room - PAD * 2 : NODE_W;
      var byLayer = {};
      graph.nodes.forEach(function (n) {
        (byLayer[n.layer] = byLayer[n.layer] || []).push(n);
      });
      var y = PAD;
      for (var layer = layers - 1; layer >= 0; layer--) {
        var list = (byLayer[layer] || []).slice().sort(function (p, q) { return p.order - q.order; });
        if (!list.length) continue;
        list.forEach(function (n, i) {
          pos[n.id] = {
            x: PAD + (i % perRow) * (nodeW + GAP_Y),
            y: y + Math.floor(i / perRow) * (NODE_H + GAP_Y),
          };
        });
        y += Math.ceil(list.length / perRow) * (NODE_H + GAP_Y) - GAP_Y + GAP_X / 2;
      }
      width = room;
      height = y - GAP_X / 2 + PAD;
    } else {
      graph.nodes.forEach(function (n) {
        pos[n.id] = {
          x: PAD + (layers - 1 - n.layer) * (NODE_W + GAP_X),
          y: PAD + n.order * (NODE_H + GAP_Y),
        };
      });
    }
    var svg = s("svg", {
      class: "ds-cql-svg",
      width: String(width),
      height: String(height),
      viewBox: "0 0 " + width + " " + height,
      role: "group",
    });
    var edgeLayer = s("g", { class: "cql-edges" });
    var nodeLayer = s("g", { class: "cql-nodes" });
    svg.appendChild(edgeLayer);
    svg.appendChild(nodeLayer);

    var deps = {};
    var users = {};
    var edgeEls = [];
    graph.edges.forEach(function (e) {
      var a = pos[e.from];
      var b = pos[e.to];
      if (!a || !b) return;
      (deps[e.from] = deps[e.from] || []).push(e.to);
      (users[e.to] = users[e.to] || []).push(e.from);
      var d;
      if (vertical) {
        var vx1 = a.x + nodeW / 2;
        var vy1 = a.y + NODE_H;
        var vx2 = b.x + nodeW / 2;
        var vy2 = b.y;
        if (vy2 <= vy1) {
          // Same or reversed layer (a cycle): leave and enter from the side.
          vx1 = a.x + nodeW;
          vy1 = a.y + NODE_H / 2;
          vx2 = b.x + nodeW;
          vy2 = b.y + NODE_H / 2;
        }
        var vmid = (vy1 + vy2) / 2;
        d = "M" + vx1 + "," + vy1 + " C" + vx1 + "," + vmid + " " + vx2 + "," + vmid + " " + vx2 + "," + vy2;
      } else {
        var x1 = a.x + NODE_W;
        var y1 = a.y + NODE_H / 2;
        var x2 = b.x;
        var y2 = b.y + NODE_H / 2;
        if (x2 <= x1) {
          // Same or reversed layer (a cycle): route around the right side.
          x2 = b.x + NODE_W;
        }
        var mid = (x1 + x2) / 2;
        d = "M" + x1 + "," + y1 + " C" + mid + "," + y1 + " " + mid + "," + y2 + " " + x2 + "," + y2;
      }
      var path = s("path", { class: "ds-cql-edge", d: d });
      path.dataset.from = e.from;
      path.dataset.to = e.to;
      edgeLayer.appendChild(path);
      edgeEls.push(path);
    });

    var nodeEls = {};
    graph.nodes.forEach(function (n) {
      var p = pos[n.id];
      var g = s("g", {
        class: "ds-cql-node ds-cql-node--" + kindClass(n.kind),
        transform: "translate(" + p.x + "," + p.y + ")",
        tabindex: "0",
        role: "button",
      });
      g.setAttribute("aria-label", n.label);
      var title = s("title");
      title.textContent = n.label;
      g.appendChild(title);
      g.appendChild(s("rect", { width: String(nodeW), height: String(NODE_H), rx: "6", ry: "6" }));
      var text = s("text", { x: "10", y: String(NODE_H / 2 + 4) });
      text.textContent = ellipsis(n.label, Math.max(12, Math.floor((34 * nodeW) / NODE_W)));
      g.appendChild(text);
      function activate() {
        var href = safeHref(n.href);
        if (options.navigate && href) {
          window.location.href = href;
          return;
        }
        if (options.onSelect) options.onSelect(n);
      }
      g.addEventListener("click", activate);
      g.addEventListener("keydown", function (ev) {
        if (ev.key === "Enter" || ev.key === " ") {
          ev.preventDefault();
          activate();
        }
      });
      nodeLayer.appendChild(g);
      nodeEls[n.id] = g;
    });
    container.appendChild(svg);

    function walk(start, map) {
      var seen = {};
      var stack = [start];
      while (stack.length) {
        var id = stack.pop();
        (map[id] || []).forEach(function (next) {
          if (!seen[next]) {
            seen[next] = true;
            stack.push(next);
          }
        });
      }
      return seen;
    }

    function select(id, scroll) {
      var related = {};
      if (id) {
        var down = walk(id, deps);
        var up = walk(id, users);
        Object.keys(down).forEach(function (k) { related[k] = true; });
        Object.keys(up).forEach(function (k) { related[k] = true; });
        related[id] = true;
      }
      Object.keys(nodeEls).forEach(function (k) {
        var el = nodeEls[k];
        el.classList.toggle("is-selected", k === id);
        el.classList.toggle("ds-is-related", !!id && related[k] === true && k !== id);
        el.classList.toggle("ds-is-dim", !!id && !related[k]);
      });
      edgeEls.forEach(function (el) {
        var on = !!id && related[el.dataset.from] && related[el.dataset.to];
        el.classList.toggle("ds-is-related", !!on);
        el.classList.toggle("ds-is-dim", !!id && !on);
      });
      if (id && scroll && nodeEls[id]) {
        var p = pos[id];
        var left = Math.max(0, p.x - container.clientWidth / 2 + nodeW / 2);
        var top = Math.max(0, p.y - container.clientHeight / 2 + NODE_H / 2);
        container.scrollTo({ left: left, top: top, behavior: "smooth" });
      }
    }

    return { select: select };
  }

  /* ---------------------------------------------------------- content map */

  function initMap() {
    var el = document.getElementById("cql-map-graph");
    if (!el) return;
    var graph;
    try {
      graph = JSON.parse(el.getAttribute("data-graph") || "null");
    } catch (e) {
      graph = null;
    }
    if (!graph || !graph.nodes) return;
    drawGraph(el, graph, { navigate: true });
  }

  /* ---------------------------------------------------------- library page */

  function initLibrary() {
    var root = document.getElementById("cql-lib");
    if (!root || root.getAttribute("data-elm-mode") === "none") return;
    var url = safeHref(root.getAttribute("data-analysis-url"));
    var wanted = root.getAttribute("data-define") || "";
    var busy = document.getElementById("cql-busy");
    var error = document.getElementById("cql-error");
    var graphEl = document.getElementById("cql-define-graph");
    var meta = document.getElementById("cql-graph-meta");
    var select = document.getElementById("cql-define-select");
    var treeEl = document.getElementById("cql-tree");
    var title = document.getElementById("cql-logic-title");
    var details = document.getElementById("cql-node-details");
    var back = document.getElementById("cql-tree-back");
    var source = document.getElementById("cql-source");
    var defines = {};
    var nodes = {};
    var graphApi = null;
    var history = [];
    var current = null;

    function fail(text) {
      busy.hidden = true;
      error.textContent = text;
      error.hidden = false;
    }

    function highlight(lines, scroll) {
      if (!source) return;
      source.querySelectorAll(".ds-cql-line.ds-is-hl").forEach(function (l) {
        l.classList.remove("ds-is-hl");
      });
      if (!lines) return;
      var first = null;
      for (var n = lines[0]; n <= lines[1] && n - lines[0] < 2000; n++) {
        var line = document.getElementById("L" + n);
        if (line) {
          line.classList.add("ds-is-hl");
          if (!first) first = line;
        }
      }
      if (first && scroll) {
        source.scrollTo({ top: Math.max(0, first.offsetTop - source.clientHeight / 4), behavior: "smooth" });
      }
    }

    function linesButton(lines) {
      return h("button", {
        type: "button",
        class: "ds-cql-lines",
        text: M("lines", { start: lines[0], end: lines[1] }),
        onclick: function (ev) {
          ev.stopPropagation();
          highlight(lines, true);
        },
      });
    }

    function showDetails(node) {
      clear(details);
      var items = node.meta || [];
      if (!items.length && node.kind !== "external" && node.kind !== "retrieve") {
        details.hidden = true;
        return;
      }
      details.appendChild(h("p", { class: "ds-cql-details__kind", text: M("kind-" + node.kind) }));
      var dl = h("dl", { class: "ds-cql-details__list" });
      items.forEach(function (m) {
        var value = safeHref(m.href) ? h("a", { href: m.href, text: m.value }) : h("span", { text: m.value });
        dl.appendChild(h("div", { class: "ds-cql-details__row" }, [
          h("dt", { text: M("meta-" + String(m.key).toLowerCase()) }),
          h("dd", null, [value]),
        ]));
      });
      details.appendChild(dl);
      details.hidden = false;
    }

    /* ---- the logic tree */

    var GROUP_LABEL = {
      and: "all-of", or: "any-of", not: "not", exists: "exists", "if": "if",
      "case": "case", when: "when", query: "query", union: "union",
      intersect: "intersect", except: "except", call: "call", op: "op", source: "query",
    };

    function chip(r) {
      return h("button", {
        type: "button",
        class: "ds-cql-chip",
        text: r.label,
        onclick: function (ev) {
          ev.stopPropagation();
          go(r.target, true);
        },
      });
    }

    function roleTag(node) {
      return node.role ? h("span", { class: "ds-cql-role", text: M("role-" + node.role) }) : null;
    }

    function renderNode(node) {
      var isGroup = node.children && node.children.length > 0;
      if (!isGroup) {
        var leaf = h("div", { class: "ds-cql-leaf ds-cql-leaf--" + node.kind }, [roleTag(node)]);
        var label = h("code", { class: "ds-cql-leaf__text", text: node.label });
        if (node.target) {
          leaf.appendChild(h("button", {
            type: "button",
            class: "ds-cql-leaf__link",
            onclick: function () { go(node.target, true); },
          }, [label]));
        } else {
          leaf.appendChild(label);
        }
        if (node.lines) leaf.appendChild(linesButton(node.lines));
        if (node.refs && node.refs.length) {
          leaf.appendChild(h("span", { class: "ds-cql-chips" }, node.refs.map(chip)));
        }
        return leaf;
      }
      var box = h("div", { class: "ds-cql-group ds-cql-group--" + node.kind });
      var list = h("ol", { class: "ds-cql-group__kids" });
      var toggle = h("button", {
        type: "button",
        class: "ds-cql-toggle",
        "aria-expanded": "true",
        onclick: function () {
          setOpen(box, toggle.getAttribute("aria-expanded") !== "true");
        },
      }, [h("span", { class: "ds-cql-op", text: M(GROUP_LABEL[node.kind] || "op") })]);
      var head = h("div", { class: "ds-cql-group__head" }, [roleTag(node), toggle]);
      if (node.label) {
        if (node.target) {
          head.appendChild(h("button", {
            type: "button",
            class: "ds-cql-leaf__link",
            onclick: function () { go(node.target, true); },
          }, [h("code", { text: node.label })]));
        } else {
          head.appendChild(h("code", { class: "ds-cql-group__label", text: node.label }));
        }
      }
      if ((node.kind === "and" || node.kind === "or" || node.kind === "union") && node.children.length > 1) {
        head.appendChild(h("span", { class: "ds-cql-count", text: num(node.children.length) }));
      }
      if (node.lines) head.appendChild(linesButton(node.lines));
      box.appendChild(head);
      var joiner = node.kind === "and" ? M("join-and") : node.kind === "or" ? M("join-or") : null;
      node.children.forEach(function (c, i) {
        var li = h("li", { class: "ds-cql-group__kid" });
        if (joiner && i > 0) li.appendChild(h("span", { class: "ds-cql-join", text: joiner }));
        li.appendChild(renderNode(c));
        list.appendChild(li);
      });
      box.appendChild(list);
      return box;
    }

    function setOpen(group, open) {
      var t = group.querySelector(":scope > .ds-cql-group__head > .ds-cql-toggle");
      var kids = group.querySelector(":scope > .ds-cql-group__kids");
      if (t) t.setAttribute("aria-expanded", open ? "true" : "false");
      if (kids) kids.hidden = !open;
    }

    function showTree(id) {
      var d = defines[id];
      clear(treeEl);
      if (!d) {
        treeEl.appendChild(h("p", { class: "ds-muted", text: M("tree-empty") }));
        return;
      }
      title.textContent = d.name;
      treeEl.appendChild(renderNode(d.tree));
    }

    /** Selects a graph node: tree for a define, details for the others. */
    function go(id, push) {
      var node = nodes[id];
      if (!node) return;
      if (push && current && current !== id) history.push(current);
      current = id;
      back.hidden = history.length === 0;
      if (graphApi) graphApi.select(id, true);
      if (select && defines[id]) select.value = id;
      showDetails(node);
      if (defines[id]) {
        showTree(id);
        highlight(defines[id].lines, true);
      } else {
        title.textContent = node.label;
        clear(treeEl);
        highlight(null);
      }
      try {
        var name = defines[id] ? defines[id].name : "";
        var u = new URL(window.location.href);
        if (name) u.searchParams.set("define", name);
        window.history.replaceState(window.history.state, "", u.toString());
      } catch (e) {
        /* the address bar is a convenience */
      }
    }

    back.addEventListener("click", function () {
      var prev = history.pop();
      if (prev) go(prev, false);
      back.hidden = history.length === 0;
    });
    document.getElementById("cql-tree-expand").addEventListener("click", function () {
      treeEl.querySelectorAll(".ds-cql-group").forEach(function (g) { setOpen(g, true); });
    });
    document.getElementById("cql-tree-collapse").addEventListener("click", function () {
      treeEl.querySelectorAll(".ds-cql-group").forEach(function (g, i) { setOpen(g, i === 0); });
    });

    function render(data) {
      busy.hidden = true;
      if (data.status !== "ok") {
        var reason = data.reason ? M("reason-" + data.reason, { message: data.message || "" }) : M("error", { message: data.message || "" });
        fail(reason);
        clear(graphEl);
        return;
      }
      var notes = [];
      (data.errors || []).forEach(function (e) { notes.push(e); });
      var diag = document.getElementById("cql-diagnostics");
      var diagList = clear(document.getElementById("cql-diagnostics-list"));
      notes.forEach(function (n) { diagList.appendChild(h("li", { text: n })); });
      diag.hidden = notes.length === 0;
      if (data.missing && data.missing.length) {
        error.textContent = M("missing", { list: data.missing.join(", ") });
        error.hidden = false;
      }
      var a = data.analysis || { graph: { nodes: [], edges: [] }, defines: [] };
      a.defines.forEach(function (d) { defines[d.id] = d; });
      a.graph.nodes.forEach(function (n) { nodes[n.id] = n; });
      var counts = { define: 0, retrieve: 0, external: 0 };
      a.graph.nodes.forEach(function (n) {
        if (n.kind === "define" || n.kind === "function") counts.define++;
        else if (counts[n.kind] != null) counts[n.kind]++;
      });
      meta.textContent = M("graph-count", { defines: num(counts.define), retrieves: num(counts.retrieve), external: num(counts.external) }) +
        " · " + M(data.source === "engine" ? "source-engine" : "source-embedded") + (data.cached ? " (" + M("cached") + ")" : "");
      if (!a.graph.nodes.length) {
        clear(graphEl).appendChild(h("p", { class: "ds-muted", text: M("graph-empty") }));
      } else {
        graphApi = drawGraph(graphEl, a.graph, { onSelect: function (n) { go(n.id, true); } });
      }
      clear(select);
      select.appendChild(h("option", { value: "", text: "—" }));
      a.defines.slice().sort(function (x, y) { return x.name.localeCompare(y.name); }).forEach(function (d) {
        select.appendChild(h("option", { value: d.id, text: d.name }));
      });
      select.disabled = false;
      select.addEventListener("change", function () {
        if (select.value) go(select.value, true);
      });
      var start = wanted && defines["d:" + wanted] ? "d:" + wanted : null;
      if (start) {
        go(start, false);
        var card = document.getElementById("cql-graph");
        if (card && window.location.hash === "#cql-graph") card.scrollIntoView();
      }
    }

    if (!url) return fail(M("error", { message: "" }));
    fetch(url, { credentials: "same-origin", headers: { Accept: "application/json" } })
      .then(function (res) {
        return res.json().catch(function () {
          return { status: "error", message: String(res.status) };
        });
      })
      .then(render)
      .catch(function (e) {
        fail(M("error", { message: e && e.message ? e.message : "" }));
      });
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

  // The content-map graph (CQL logic) and the library page's logic view.
  onPage("cql-map", "#cql-map-graph", function () { initMap(); });
  onPage("cql-library", "#cql-lib", function () { initLibrary(); });
})();
