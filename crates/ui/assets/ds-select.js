/* ds-select — the design system's select (DESIGN.md § Select).

   Every single-value <select> of the console is shown as a button with the
   current value and a chevron that opens a listbox popup; the native SELECT
   stays in the DOM as the one form control (its value submits, its `change`
   / `input` events fire, `select.value = …` updates the button), so page
   scripts and forms keep working unchanged, and without JavaScript the
   native control is what people use.

   - Markup: `ds::select` / `ds::field_select` / `ds::filter_select` render
     the native control; this script adopts every SELECT it finds (also ones
     added later — page scripts, htmx swaps — by a MutationObserver).
     `data-native-select` on a SELECT opts it out (none in the console).
   - Keyboard (WAI-ARIA select-only combobox): Enter / Space / Alt+↓ / ↓ / ↑
     open; ↑ ↓ Home End PageUp PageDown move; Enter / Space choose; Escape
     closes; Tab chooses nothing and closes; typing jumps (type-ahead).
   - Long lists (more than 10 options, or `data-ds-select-search`) get a
     filter box at the top of the popup.
   - Option groups render as labelled groups; disabled options are skipped.
   - The popup is a top-layer popover (never clipped by a dialog, a table
     or an overflow container); below 640 px it is a bottom sheet.

   window.HfsSelect: adopt(select[, {available}]), refresh(select), destroy(scope),
   create({name, id, options, value, label, className, size}) → SELECT,
   fixedPlacement(rect, height, vw, vh). */
(function (root, factory) {
  "use strict";
  var api = (root && root.HfsSelect) || factory(root);
  if (root) root.HfsSelect = api;
  if (typeof module === "object" && module.exports) module.exports = api;
  if (root && root.document) api.start(root.document);
})(typeof window !== "undefined" ? window : null, function (win) {
  "use strict";

  var SEARCH_AFTER = 10;
  var SHEET_BELOW = 640;
  var MAX_POPUP = 320;
  var mounts = typeof WeakMap === "function" ? new WeakMap() : null;
  // SELECTs given back to the page (destroy(), a failed mount): the
  // document observer does not take them again; adopt() / refresh() can.
  var released = typeof WeakSet === "function" ? new WeakSet() : null;
  var counter = 0;

  var WORDS = {
    en: { search: "Filter options", empty: "No matching options" },
    zh: { search: "篩選選項", empty: "沒有符合的選項" },
    de: { search: "Optionen filtern", empty: "Keine passenden Optionen" },
    es: { search: "Filtrar opciones", empty: "Ninguna opción coincide" },
  };
  function words(doc) {
    var lang = ((doc.documentElement && doc.documentElement.lang) || "en").toLowerCase().slice(0, 2);
    return WORDS[lang] || WORDS.en;
  }

  // Viewport coordinates of a popup under (or above) its button.
  function fixedPlacement(rect, height, viewportWidth, viewportHeight) {
    var margin = 8;
    var gap = 4;
    var width = Math.max(0, Math.min(Math.max(rect.width, 160), viewportWidth - margin * 2));
    var below = Math.max(0, viewportHeight - rect.bottom - gap - margin);
    var above = Math.max(0, rect.top - gap - margin);
    var wanted = Math.min(height, 280);
    var up = wanted > below && (wanted <= above || above > below);
    var maxHeight = Math.min(280, up ? above : below);
    var actualHeight = Math.min(wanted, maxHeight);
    return {
      left: Math.max(margin, Math.min(rect.left, viewportWidth - width - margin)),
      top: up ? rect.top - gap - actualHeight : rect.bottom + gap,
      width: width,
      maxHeight: maxHeight,
    };
  }

  // The look the button takes from the native control's design-system class.
  function lookOf(native) {
    var c = native.classList;
    if (c.contains("ds-filter__select")) return { variant: "filter", cls: "ds-filter__select" };
    if (c.contains("ds-field__control")) return { variant: "field", cls: "ds-field__control" };
    if (c.contains("ds-field__input")) return { variant: "field", cls: "ds-field__input" };
    return { variant: "inline", cls: "ds-field__input" };
  }

  function el(doc, tag, cls, attrs) {
    var n = doc.createElement(tag);
    if (cls) n.className = cls;
    if (attrs) Object.keys(attrs).forEach(function (k) { n.setAttribute(k, attrs[k]); });
    return n;
  }

  function chevron(doc) {
    var span = el(doc, "span", "ds-combobox__chevron", { "aria-hidden": "true" });
    var svg = doc.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 12 12");
    var path = doc.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", "M2.5 4.5 6 8l3.5-3.5");
    path.setAttribute("fill", "none");
    path.setAttribute("stroke", "currentColor");
    path.setAttribute("stroke-width", "1.5");
    path.setAttribute("stroke-linecap", "round");
    path.setAttribute("stroke-linejoin", "round");
    svg.appendChild(path);
    span.appendChild(svg);
    return span;
  }

  function createRoot(native) {
    var doc = native.ownerDocument;
    var look = lookOf(native);
    var root = el(doc, "span", "ds-combobox ds-combobox--fixed ds-select ds-select--" + look.variant +
      (look.variant === "inline" ? " ds-combobox--inline" : ""), {
      "data-combobox": "", "data-combobox-mode": "fixed", "data-combobox-generated": "",
    });
    root.id = native.id ? native.id + "-combobox" : "ds-select-" + ++counter;
    var enhancement = el(doc, "span", "ds-combobox__enhancement", { "data-combobox-enhancement": "" });
    enhancement.hidden = true;
    var control = el(doc, "span", "ds-combobox__control");
    var trigger = el(doc, "button", look.cls + " ds-combobox__trigger", {
      type: "button", role: "combobox", "aria-expanded": "false", "aria-haspopup": "listbox",
      "aria-controls": root.id + "-listbox",
    });
    trigger.disabled = true;
    var label = el(doc, "span", "", { "data-combobox-value": "" });
    label.id = root.id + "-value";
    trigger.appendChild(label);
    trigger.appendChild(chevron(doc));
    var listbox = el(doc, "span", "ds-combobox__listbox", { "data-combobox-listbox": "", role: "listbox" });
    listbox.id = root.id + "-listbox";
    control.appendChild(trigger);
    control.appendChild(listbox);
    enhancement.appendChild(control);
    root.appendChild(enhancement);
    native.parentNode.insertBefore(root, native);
    root.insertBefore(native, enhancement);
    return root;
  }

  function adopt(native, config) {
    if (!native || native.tagName !== "SELECT" || native.multiple || native.size > 1 || !native.parentNode) return null;
    if (native.hasAttribute("data-native-select")) return null;
    if (released) released.delete(native);
    var mounted = mounts && mounts.get(native);
    if (mounted) {
      if (config) mounted.refresh(config);
      return mounted;
    }
    var doc = native.ownerDocument;
    var view = doc.defaultView;
    var root = native.closest('[data-combobox-mode="fixed"]');
    if (root && root.querySelector("[data-combobox-native]") !== native && root.querySelector("select") !== native) root = null;
    // Whether the control applies: refresh({available}) or the SELECT's own
    // `hidden` (the last one set wins).
    var available = config && typeof config.available === "boolean" ? config.available : !native.hidden;
    var originalNativeMarker = native.getAttribute("data-combobox-native");
    var fallbackLabel = Array.prototype.map.call(native.labels || [], function (node) {
      var copy = node.cloneNode(true);
      copy.querySelectorAll("select, [data-combobox-enhancement]").forEach(function (child) { child.remove(); });
      return copy.textContent.trim();
    }).filter(Boolean).join(" ");
    try {
      if (!root) root = createRoot(native);
    } catch (_) {
      return null;
    }
    root.classList.add("ds-select");
    var enhancement = root.querySelector("[data-combobox-enhancement]");
    var trigger = root.querySelector('[role="combobox"]');
    var label = root.querySelector("[data-combobox-value]");
    var listbox = root.querySelector("[data-combobox-listbox]");
    if (!enhancement || !trigger || !label || !listbox) return null;
    var T = words(doc);
    // A cloned control (an htmx fragment, a restored page) carries the old
    // popup: unwrap its listbox and drop the rest.
    Array.prototype.forEach.call(root.querySelectorAll(".ds-select__popup"), function (old) {
      old.parentNode.insertBefore(listbox, old);
      old.remove();
    });

    // The popup: a top-layer popover around the listbox (and filter box).
    var popup = el(doc, "span", "ds-select__popup");
    popup.hidden = true;
    var canPopover = typeof popup.showPopover === "function";
    if (canPopover) popup.setAttribute("popover", "manual");
    var head = el(doc, "span", "ds-select__head", { "aria-hidden": "true" });
    var searchWrap = el(doc, "span", "ds-select__search");
    var search = el(doc, "input", "ds-field__control ds-select__filter", {
      type: "search", autocomplete: "off", spellcheck: "false", placeholder: T.search,
      "aria-label": T.search, "aria-controls": listbox.id, "aria-autocomplete": "list",
    });
    searchWrap.appendChild(search);
    searchWrap.hidden = true;
    var empty = el(doc, "span", "ds-select__empty", { role: "status" });
    empty.hidden = true;
    listbox.parentNode.insertBefore(popup, listbox);
    popup.appendChild(head);
    popup.appendChild(searchWrap);
    popup.appendChild(listbox);
    popup.appendChild(empty);
    listbox.hidden = false;

    var cleanup = [];
    var activeIndex = -1;
    var items = [];
    var signature = "";
    var destroyed = false;
    var resetTimer = 0;
    var anchorRect = null;
    var typed = "";
    var typedTimer = 0;
    var observer = null;
    var notifyRestore = !root.hasAttribute("data-combobox-generated");
    function listen(target, event, handler, opts) {
      target.addEventListener(event, handler, opts);
      cleanup.push(function () { target.removeEventListener(event, handler, opts); });
    }
    function isOpen() { return !popup.hidden; }
    function optionDisabled(index) {
      var option = native.options[index];
      return !option || option.disabled || (option.parentElement.tagName === "OPTGROUP" && option.parentElement.disabled);
    }
    function shown(index) { return items[index] && !items[index].hidden; }
    function usable(index) { return !optionDisabled(index) && (!isOpen() || shown(index)); }
    function firstEnabled(start, step) {
      for (var i = start; i >= 0 && i < native.options.length; i += step) {
        if (usable(i)) return i;
      }
      return -1;
    }
    function disabled() { return native.disabled || native.matches(":disabled"); }
    function sheet() { return (view.innerWidth || doc.documentElement.clientWidth) < SHEET_BELOW; }
    function focusTarget() { return searchWrap.hidden ? trigger : search; }
    function setActive(index) {
      activeIndex = index;
      items.forEach(function (item, i) { item.classList.toggle("ds-combobox__option--active", i === index); });
      var owner = focusTarget();
      [trigger, search].forEach(function (n) { if (n !== owner) n.removeAttribute("aria-activedescendant"); });
      if (index < 0 || !items[index]) owner.removeAttribute("aria-activedescendant");
      else {
        var item = items[index];
        owner.setAttribute("aria-activedescendant", item.id);
        // Scroll the list alone, never the page behind it.
        var top = item.offsetTop;
        if (top < listbox.scrollTop) listbox.scrollTop = top;
        else if (top + item.offsetHeight > listbox.scrollTop + listbox.clientHeight) {
          listbox.scrollTop = top + item.offsetHeight - listbox.clientHeight;
        }
      }
    }
    function close(event) {
      if (event && event.type === "resize" && popup.classList.contains("ds-select__popup--sheet")) return;
      if (event && event.type === "scroll") {
        if (!isOpen() || popup.contains(event.target) || popup.classList.contains("ds-select__popup--sheet")) return;
        var current = trigger.getBoundingClientRect();
        if (anchorRect && ["left", "top", "width", "height"].every(function (key) {
          return Math.abs(current[key] - anchorRect[key]) < 0.5;
        })) return;
      }
      if (!isOpen()) return;
      var hadFocus = popup.contains(doc.activeElement);
      anchorRect = null;
      if (canPopover) { try { popup.hidePopover(); } catch (_) { /* already hidden */ } }
      popup.hidden = true;
      trigger.setAttribute("aria-expanded", "false");
      search.value = "";
      filter("");
      setActive(-1);
      if (hadFocus && !destroyed) trigger.focus({ preventScroll: true });
    }
    function setLabels() {
      var labelledBy = native.getAttribute("aria-labelledby");
      var name = native.getAttribute("aria-label") || fallbackLabel || native.title || native.name;
      if (labelledBy) {
        trigger.setAttribute("aria-labelledby", labelledBy + " " + label.id);
        trigger.removeAttribute("aria-label");
        listbox.setAttribute("aria-labelledby", labelledBy);
        listbox.removeAttribute("aria-label");
      } else {
        trigger.removeAttribute("aria-labelledby");
        trigger.setAttribute("aria-label", (name + " " + label.textContent).trim());
        listbox.removeAttribute("aria-labelledby");
        listbox.setAttribute("aria-label", name);
      }
      head.textContent = labelledBy
        ? labelledBy.split(/\s+/).map(function (id) { var n = doc.getElementById(id); return n ? n.textContent.trim() : ""; }).join(" ").trim()
        : name;
    }
    function synchronize() {
      var option = native.options[native.selectedIndex];
      label.textContent = option ? option.textContent : "";
      label.classList.toggle("ds-select__placeholder", !!option && option.value === "" && !!native.required);
      setLabels();
      ["aria-describedby", "aria-invalid", "aria-required", "title"].forEach(function (attr) {
        if (native.hasAttribute(attr)) trigger.setAttribute(attr, native.getAttribute(attr));
        else if (attr !== "aria-required") trigger.removeAttribute(attr);
      });
      if (native.required) trigger.setAttribute("aria-required", "true");
      trigger.disabled = disabled() || native.options.length === 0;
      if (trigger.disabled && isOpen()) close();
      items.forEach(function (item, index) { item.setAttribute("aria-selected", String(index === native.selectedIndex)); });
      root.hidden = !available;
    }
    // Filter / inline buttons are as wide as their widest option, so the
    // toolbar does not move when the value changes.
    function measure() {
      if (lookOf(native).variant === "field" || !trigger.isConnected) return;
      var cs = view.getComputedStyle(trigger);
      if (!cs || !cs.font) return;
      var canvas = measure.canvas || (measure.canvas = doc.createElement("canvas"));
      var ctx = canvas.getContext && canvas.getContext("2d");
      if (!ctx) return;
      ctx.font = cs.font;
      var widest = 0;
      Array.prototype.forEach.call(native.options, function (o) {
        widest = Math.max(widest, ctx.measureText(o.textContent).width);
      });
      var chrome = parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight) + parseFloat(cs.borderLeftWidth) +
        parseFloat(cs.borderRightWidth) + 16 + parseFloat(cs.columnGap || cs.gap || 0);
      if (widest > 0) root.style.setProperty("--ds-select-w", Math.ceil(widest + chrome + 2) + "px");
    }
    function build() {
      listbox.replaceChildren();
      items = [];
      var group = null;
      var groupOf = null;
      Array.prototype.forEach.call(native.options, function (option, index) {
        var parent = option.parentElement;
        var target = listbox;
        if (parent && parent.tagName === "OPTGROUP") {
          if (groupOf !== parent) {
            groupOf = parent;
            group = el(doc, "span", "ds-select__group", { role: "group" });
            var gl = el(doc, "span", "ds-select__group-label", { role: "presentation" });
            gl.id = root.id + "-group-" + index;
            gl.textContent = parent.label || "";
            group.setAttribute("aria-labelledby", gl.id);
            group.appendChild(gl);
            listbox.appendChild(group);
          }
          target = group;
        } else {
          groupOf = null;
        }
        var item = el(doc, "span", "ds-combobox__option", {
          role: "option", "data-value": option.value, "aria-disabled": String(Boolean(optionDisabled(index))),
        });
        item.id = root.id + "-option-" + index;
        item.textContent = option.textContent;
        if (option.title) item.title = option.title;
        target.appendChild(item);
        items.push(item);
      });
      searchWrap.hidden = !(native.hasAttribute("data-ds-select-search") || native.options.length > SEARCH_AFTER);
    }
    function refresh(options) {
      if (destroyed) return null;
      if (options && typeof options.available === "boolean") available = options.available;
      var nextSignature = JSON.stringify(Array.prototype.map.call(native.options, function (option, index) {
        return [option.value, option.textContent, Boolean(optionDisabled(index)), option.parentElement.tagName === "OPTGROUP" ? option.parentElement.label : ""];
      }));
      if (signature !== nextSignature) {
        if (isOpen()) close();
        build();
        signature = nextSignature;
        measure();
      }
      synchronize();
      return api;
    }
    function filter(text) {
      var q = text.trim().toLowerCase();
      var any = false;
      items.forEach(function (item) {
        var hit = !q || item.textContent.toLowerCase().indexOf(q) >= 0;
        item.hidden = !hit;
        if (hit) any = true;
      });
      Array.prototype.forEach.call(listbox.querySelectorAll(".ds-select__group"), function (g) {
        g.hidden = !Array.prototype.some.call(g.querySelectorAll('[role="option"]'), function (o) { return !o.hidden; });
      });
      empty.textContent = T.empty;
      empty.hidden = any;
    }
    function position() {
      var asSheet = sheet();
      popup.classList.toggle("ds-select__popup--sheet", asSheet);
      if (asSheet) {
        popup.style.left = popup.style.top = popup.style.width = popup.style.maxHeight = "";
        return;
      }
      var rect = trigger.getBoundingClientRect();
      anchorRect = rect;
      var width = view.innerWidth || doc.documentElement.clientWidth;
      var height = view.innerHeight || doc.documentElement.clientHeight;
      var placement = fixedPlacement(rect, 0, width, height);
      // As wide as the button, wider when an option needs it (up to 400 px).
      popup.style.width = "max-content";
      popup.style.maxHeight = MAX_POPUP + "px";
      var wide = Math.min(Math.max(placement.width, Math.ceil(popup.getBoundingClientRect().width)), 400, width - 16);
      popup.style.width = wide + "px";
      placement.left = Math.max(8, Math.min(rect.left, width - wide - 8));
      var natural = popup.scrollHeight + 2;
      var wanted = Math.min(natural, MAX_POPUP);
      var below = height - rect.bottom - 12;
      var above = rect.top - 12;
      var up = wanted > below && (wanted <= above || above > below);
      var maxHeight = Math.max(120, Math.min(MAX_POPUP, up ? above : below));
      var actual = Math.min(wanted, maxHeight);
      popup.style.left = placement.left + "px";
      popup.style.top = (up ? rect.top - 4 - actual : rect.bottom + 4) + "px";
      popup.style.maxHeight = maxHeight + "px";
    }
    function open() {
      refresh();
      if (!available || trigger.disabled || !native.isConnected || isOpen()) return;
      popup.hidden = false;
      if (canPopover) { try { popup.showPopover(); } catch (_) { /* not connected */ } }
      trigger.setAttribute("aria-expanded", "true");
      filter("");
      position();
      setActive(optionDisabled(native.selectedIndex) ? firstEnabled(0, 1) : native.selectedIndex);
      if (!searchWrap.hidden) search.focus({ preventScroll: true });
    }
    function choose(index) {
      if (destroyed || !available || disabled() || !native.isConnected || optionDisabled(index) ||
          !items[index] || !native.options[index] || items[index].getAttribute("data-value") !== native.options[index].value) {
        refresh();
        return;
      }
      var changed = native.selectedIndex !== index;
      native.selectedIndex = index;
      synchronize();
      close();
      trigger.focus({ preventScroll: true });
      if (changed) {
        native.dispatchEvent(new view.Event("input", { bubbles: true }));
        native.dispatchEvent(new view.Event("change", { bubbles: true }));
      }
    }
    function move(step, from) {
      var start = from == null ? activeIndex + step : from;
      var next = firstEnabled(start, step);
      if (next >= 0) setActive(next);
    }
    function page(step) {
      var visible = items.filter(function (it, i) { return shown(i) && !optionDisabled(i); });
      if (!visible.length) return;
      var pos = visible.indexOf(items[activeIndex]);
      var jump = Math.max(1, Math.floor(listbox.clientHeight / ((visible[0].offsetHeight) || 32)) - 1);
      var target = visible[Math.max(0, Math.min(visible.length - 1, (pos < 0 ? 0 : pos) + step * jump))];
      setActive(items.indexOf(target));
    }
    function typeAhead(ch) {
      view.clearTimeout(typedTimer);
      typed += ch.toLowerCase();
      typedTimer = view.setTimeout(function () { typed = ""; }, 600);
      var all = typed.split("").every(function (c) { return c === typed[0]; });
      var needle = all ? typed[0] : typed;
      var n = native.options.length;
      var from = (isOpen() ? activeIndex : native.selectedIndex);
      var startAt = all || typed.length === 1 ? from + 1 : Math.max(from, 0);
      for (var k = 0; k < n; k++) {
        var i = (startAt + k) % n;
        if (!optionDisabled(i) && native.options[i].textContent.trim().toLowerCase().indexOf(needle) === 0) {
          if (isOpen()) setActive(i);
          else choose(i);
          return true;
        }
      }
      return false;
    }
    function onKey(event, fromSearch) {
      var key = event.key;
      if (key === "Tab") { close(); return; }
      if (key === "Escape") {
        if (isOpen()) {
          event.preventDefault();
          event.stopPropagation();
          close();
        }
        return;
      }
      if (!isOpen()) {
        if (["ArrowDown", "ArrowUp", "Enter", " "].indexOf(key) >= 0 || (key === "ArrowDown" && event.altKey)) {
          event.preventDefault();
          open();
          if (key === "ArrowUp" && isOpen() && searchWrap.hidden) move(-1);
          return;
        }
        if ((key === "Home" || key === "End") && !fromSearch) {
          event.preventDefault();
          open();
          if (isOpen()) setActive(key === "Home" ? firstEnabled(0, 1) : firstEnabled(items.length - 1, -1));
          return;
        }
        if (key.length === 1 && key !== " " && !event.ctrlKey && !event.metaKey && !event.altKey) {
          if (typeAhead(key)) event.preventDefault();
        }
        return;
      }
      if (event.altKey && key === "ArrowUp") { event.preventDefault(); choose(activeIndex); return; }
      switch (key) {
        case "ArrowDown": event.preventDefault(); move(1); return;
        case "ArrowUp": event.preventDefault(); move(-1); return;
        case "PageDown": event.preventDefault(); page(1); return;
        case "PageUp": event.preventDefault(); page(-1); return;
        // In the filter box, Home / End move the caret once there is text.
        case "Home":
          if (fromSearch && search.value) return;
          event.preventDefault(); setActive(firstEnabled(0, 1)); return;
        case "End":
          if (fromSearch && search.value) return;
          event.preventDefault(); setActive(firstEnabled(items.length - 1, -1)); return;
        case "Enter":
          event.preventDefault(); if (activeIndex >= 0) choose(activeIndex); return;
        case " ":
          if (fromSearch) return;
          event.preventDefault(); if (activeIndex >= 0) choose(activeIndex); return;
        default:
          if (!fromSearch && key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
            if (typeAhead(key)) event.preventDefault();
          }
      }
    }
    function destroy() {
      if (destroyed) return;
      close();
      destroyed = true;
      view.clearTimeout(resetTimer);
      view.clearTimeout(typedTimer);
      if (observer) observer.disconnect();
      cleanup.reverse().forEach(function (remove) { remove(); });
      if (ownValue) { delete native.value; delete native.selectedIndex; }
      native.classList.remove("ds-select__native");
      native.hidden = !available;
      if (originalNativeMarker === null) native.removeAttribute("data-combobox-native");
      else native.setAttribute("data-combobox-native", originalNativeMarker);
      if (mounts) mounts.delete(native);
      if (released) released.add(native);
      root.removeAttribute("data-combobox-ready");
      if (root.hasAttribute("data-combobox-generated") && root.parentNode) root.replaceWith(native);
      else {
        // A server-rendered fixed_select keeps its markup: put the listbox back.
        popup.parentNode.insertBefore(listbox, popup);
        listbox.hidden = true;
        listbox.replaceChildren();
        popup.remove();
        enhancement.hidden = true;
        trigger.disabled = true;
      }
    }
    var api = {
      root: root, trigger: trigger, native: native, refresh: refresh, close: close, destroy: destroy, open: open,
      focus: function () { if (!destroyed && available) trigger.focus(); },
    };

    // `select.value = …` / `selectedIndex = …` from page scripts update the
    // button (the browser fires no event for them).
    var ownValue = false;
    try {
      var proto = view.HTMLSelectElement.prototype;
      var vd = Object.getOwnPropertyDescriptor(proto, "value");
      var sd = Object.getOwnPropertyDescriptor(proto, "selectedIndex");
      Object.defineProperty(native, "value", { configurable: true, get: function () { return vd.get.call(this); },
        set: function (v) { vd.set.call(this, v); if (!destroyed) synchronize(); } });
      Object.defineProperty(native, "selectedIndex", { configurable: true, get: function () { return sd.get.call(this); },
        set: function (v) { sd.set.call(this, v); if (!destroyed) synchronize(); } });
      ownValue = true;
    } catch (_) { /* a frozen element: events and refresh() still sync */ }

    try {
      native.setAttribute("data-combobox-native", "");
      native.classList.add("ds-select__native");
      trigger.setAttribute("data-combobox-trigger", "");
      listen(trigger, "click", function () { if (isOpen()) close(); else open(); });
      listen(trigger, "keydown", function (event) { onKey(event, false); });
      listen(search, "keydown", function (event) { onKey(event, true); });
      listen(search, "input", function () {
        filter(search.value);
        setActive(firstEnabled(0, 1));
        if (!popup.classList.contains("ds-select__popup--sheet")) position();
      });
      listen(popup, "mousedown", function (event) { if (event.target !== search) event.preventDefault(); });
      listen(popup, "click", function (event) {
        var option = event.target.closest('[role="option"]');
        var index = items.indexOf(option);
        if (index >= 0) choose(index);
      });
      listen(popup, "mousemove", function (event) {
        var option = event.target.closest('[role="option"]');
        var index = items.indexOf(option);
        if (index >= 0 && index !== activeIndex && !optionDisabled(index)) setActive(index);
      });
      // The sheet's backdrop (::backdrop) hit-tests as the popup itself.
      listen(popup, "click", function (event) {
        if (event.target !== popup) return;
        var r = popup.getBoundingClientRect();
        if (event.clientY < r.top || event.clientY > r.bottom || event.clientX < r.left || event.clientX > r.right) close();
      });
      listen(root, "focusout", function (event) {
        if (!root.contains(event.relatedTarget)) close();
      });
      listen(root, "hfs:combobox-close", function () { close(); });
      listen(native, "change", function () { refresh(); });
      // A required SELECT the browser cannot focus: mark and focus the button.
      listen(native, "invalid", function () {
        trigger.setAttribute("aria-invalid", "true");
        trigger.focus();
      });
      listen(native, "focus", function () { trigger.focus(); });
      if (native.form) listen(native.form, "reset", function () {
        view.clearTimeout(resetTimer);
        resetTimer = view.setTimeout(function () {
          if (destroyed || !native.isConnected) return;
          refresh();
          if (notifyRestore) native.dispatchEvent(new view.Event("change", { bubbles: true }));
        }, 0);
      });
      listen(root, "hfs:combobox-restore", function () {
        if (!native.isConnected) return;
        refresh();
        if (notifyRestore) native.dispatchEvent(new view.Event("change", { bubbles: true }));
      });
      if (typeof view.MutationObserver === "function") {
        observer = new view.MutationObserver(function (records) {
          if (destroyed) return;
          if (records.some(function (r) { return r.type === "attributes" && r.attributeName === "hidden" && r.target === native; })) {
            available = !native.hidden;
          }
          refresh();
        });
        observer.observe(native, { childList: true, subtree: true, characterData: true, attributes: true,
          attributeFilter: ["hidden", "disabled", "label", "aria-invalid", "aria-describedby", "aria-label", "required"] });
      }
      refresh();
      enhancement.hidden = false;
      root.setAttribute("data-combobox-ready", "true");
      if (mounts) mounts.set(native, api);
      // Measured once styles apply (fonts may still be loading).
      view.requestAnimationFrame(measure);
      if (doc.fonts && doc.fonts.ready) doc.fonts.ready.then(function () { if (!destroyed) measure(); });
      return api;
    } catch (_) {
      destroy();
      return null;
    }
  }

  function refresh(native, config) {
    var mounted = mounts && mounts.get(native);
    return mounted ? mounted.refresh(config) : adopt(native, config);
  }

  function destroy(scope) {
    if (!scope || !scope.querySelectorAll || !mounts) return;
    var natives = scope.matches && scope.matches("select") ? [scope]
      : Array.prototype.slice.call(scope.querySelectorAll("select[data-combobox-native]"));
    natives.forEach(function (native) {
      var mounted = mounts.get(native);
      if (mounted) mounted.destroy();
    });
  }

  // adopt(), except for a SELECT given back to the page (released).
  function adoptAuto(native) {
    return native && released && released.has(native) ? null : adopt(native);
  }

  function adoptAll(scope) {
    if (!scope || !scope.querySelectorAll) return;
    var all = scope.tagName === "SELECT" ? [scope] : Array.prototype.slice.call(scope.querySelectorAll("select"));
    all.forEach(function (s) { if (!(released && released.has(s))) adopt(s); });
  }

  // A SELECT for page scripts: the same control the macros render.
  //   create({name, id, options: [{value, label, selected, disabled, group}],
  //           value, label (aria-label), className ("ds-field__control" by
  //           default; "ds-filter__select" for a toolbar), search: bool})
  function create(spec) {
    var doc = (spec && spec.document) || win.document;
    var s = doc.createElement("select");
    s.className = spec.className || "ds-field__control";
    if (spec.name) s.name = spec.name;
    if (spec.id) s.id = spec.id;
    if (spec.label) s.setAttribute("aria-label", spec.label);
    if (spec.search) s.setAttribute("data-ds-select-search", "");
    var groups = {};
    (spec.options || []).forEach(function (o) {
      var opt = doc.createElement("option");
      opt.value = o.value == null ? "" : String(o.value);
      opt.textContent = o.label == null ? opt.value : String(o.label);
      if (o.disabled) opt.disabled = true;
      if (o.selected) opt.selected = true;
      if (o.group) {
        var g = groups[o.group];
        if (!g) {
          g = groups[o.group] = doc.createElement("optgroup");
          g.label = o.group;
          s.appendChild(g);
        }
        g.appendChild(opt);
      } else s.appendChild(opt);
    });
    if (spec.value != null) s.value = String(spec.value);
    return s;
  }

  var started = typeof WeakSet === "function" ? new WeakSet() : null;
  function start(doc) {
    if (!doc || !doc.defaultView || (started && started.has(doc))) return;
    if (started) started.add(doc);
    var view = doc.defaultView;
    function boot() {
      adoptAll(doc.body);
      if (typeof view.MutationObserver === "function") {
        new view.MutationObserver(function (records) {
          records.forEach(function (r) {
            Array.prototype.forEach.call(r.addedNodes, function (n) {
              if (n.nodeType === 1 && (n.tagName === "SELECT" || n.querySelector)) adoptAll(n);
            });
          });
        }).observe(doc.body, { childList: true, subtree: true });
      }
    }
    if (doc.readyState === "loading") doc.addEventListener("DOMContentLoaded", boot);
    else boot();
    function closeAll(event) {
      doc.querySelectorAll('.ds-select[data-combobox-ready="true"]').forEach(function (root) {
        var native = root.querySelector("[data-combobox-native]");
        var mounted = native && mounts && mounts.get(native);
        if (mounted) mounted.close(event);
      });
    }
    view.addEventListener("scroll", closeAll, true);
    view.addEventListener("resize", closeAll);
    view.addEventListener("pageshow", function () {
      doc.querySelectorAll('.ds-select[data-combobox-ready="true"]').forEach(function (root) {
        root.dispatchEvent(new view.Event("hfs:combobox-restore"));
      });
    });
    doc.addEventListener("htmx:beforeCleanupElement", function (event) { destroy(event.target); });
    // A swap brings its SELECTs back into play, a once-failed mount included.
    doc.addEventListener("htmx:afterSwap", function (event) {
      var t = event.target;
      if (!t || !t.querySelectorAll) return;
      var all = t.tagName === "SELECT" ? [t] : Array.prototype.slice.call(t.querySelectorAll("select"));
      all.forEach(function (s) { if (released) released.delete(s); adopt(s); });
    });
    // A label of the native control focuses (and on click opens) the button.
    doc.addEventListener("click", function (event) {
      var lab = event.target.closest && event.target.closest("label");
      var native = lab && lab.control;
      var mounted = native && mounts && mounts.get(native);
      if (!mounted || mounted.root.contains(event.target)) return;
      event.preventDefault();
      mounted.focus();
    });
  }

  return { adopt: adopt, adoptAuto: adoptAuto, refresh: refresh, destroy: destroy, create: create, start: start,
    adoptAll: adoptAll, fixedPlacement: fixedPlacement };
});
