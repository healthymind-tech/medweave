/*
 * MedWeave design system — the few behaviours the ds components need on
 * touch screens (DESIGN.md § 4a "Mobile & touch"). Loaded once per document
 * by both consoles; everything degrades to plain markup without it.
 *
 *  1. Scrolling strips (`ds-route-tabs`, `ds-segmented`, `ds-scroll-x`,
 *     the phone type rail): the current item is scrolled into view on load
 *     (`aria-current` / `aria-selected`), and `data-ds-overflow` says which
 *     edges have more to show ("start", "end", "start end") so the CSS fades
 *     only an edge that really continues.
 *  2. Dialogs: ds::dialog is a native modal <dialog> opened by its
 *     ds::dialog_trigger (`HfsDialog.open/close`, below). `HfsDialog.trap`
 *     keeps Tab / Shift+Tab inside an open dialog and returns a release
 *     function; `HfsDialog.focusFirst` moves focus to its first field —
 *     resources.js uses both for the editor modal.
 *  3. Stacked tables: a cell with no visible content (whitespace only) is
 *     marked `data-ds-empty`, so its label is not printed alone on a phone.
 *
 * The sidebar persists across in-place navigations (shell.js swaps #main),
 * so everything re-runs on `htmx:afterSettle` and `hm:navigated` too.
 */
(function () {
  "use strict";

  var STRIPS = ".ds-route-tabs, .ds-segmented, .ds-scroll-x, .ds-rail .ds-filter-rail__list";
  var CURRENT = '[aria-current]:not([aria-current="false"]), [aria-selected="true"]';

  function edges(strip) {
    var max = strip.scrollWidth - strip.clientWidth;
    if (max <= 1) {
      strip.removeAttribute("data-ds-overflow");
      return;
    }
    // Logical start/end follow the writing direction.
    var rtl = getComputedStyle(strip).direction === "rtl";
    var pos = Math.abs(strip.scrollLeft);
    var parts = [];
    if (pos > 1) parts.push(rtl ? "end" : "start");
    if (pos < max - 1) parts.push(rtl ? "start" : "end");
    strip.setAttribute("data-ds-overflow", parts.join(" "));
  }

  function reveal(strip) {
    var cur = strip.querySelector(CURRENT);
    if (!cur || strip.scrollWidth <= strip.clientWidth + 1) return;
    var s = strip.getBoundingClientRect();
    var c = cur.getBoundingClientRect();
    // Centre the current item when it is not fully visible; never scroll the
    // page itself (scrollIntoView would move the window vertically too).
    if (c.left < s.left || c.right > s.right) {
      strip.scrollLeft += c.left - s.left - (s.width - c.width) / 2;
    }
  }

  function wire(root) {
    var strips = (root || document).querySelectorAll(STRIPS);
    for (var i = 0; i < strips.length; i++) {
      var strip = strips[i];
      reveal(strip);
      edges(strip);
      if (!strip.hasAttribute("data-ds-wired")) {
        strip.setAttribute("data-ds-wired", "");
        strip.addEventListener("scroll", onScroll, { passive: true });
      }
    }
    markEmpty(root || document);
  }

  function onScroll(event) {
    edges(event.currentTarget);
  }

  var resizeTimer = 0;
  window.addEventListener("resize", function () {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(function () {
      var strips = document.querySelectorAll(STRIPS);
      for (var i = 0; i < strips.length; i++) edges(strips[i]);
    }, 100);
  });

  /* ---- stacked tables: empty cells ------------------------------------- */
  function markEmpty(root) {
    var cells = root.querySelectorAll("table.data-table--stack td[data-label]");
    for (var i = 0; i < cells.length; i++) {
      var td = cells[i];
      var empty = !td.textContent.trim() && !td.querySelector("input, select, textarea, button, img, svg, progress, a[href]");
      if (empty) td.setAttribute("data-ds-empty", "");
      else td.removeAttribute("data-ds-empty");
    }
  }

  /* ---- dialogs ---------------------------------------------------------- */
  var FOCUSABLE =
    'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), ' +
    'textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])';

  function focusables(panel) {
    return Array.prototype.filter.call(panel.querySelectorAll(FOCUSABLE), function (el) {
      if (el.closest("[hidden], [inert]")) return false;
      var r = el.getBoundingClientRect();
      return r.width > 0 || r.height > 0;
    });
  }

  function focusFirst(panel, force) {
    if (!panel || (!force && panel.contains(document.activeElement))) return;
    var entry = panel.querySelector("[data-addbox-initial-focus], [autofocus]");
    if (!entry) {
      // The first form field; else the first control that is not the ×.
      var list = focusables(panel);
      entry =
        list.filter(function (el) { return el.matches("input, select, textarea"); })[0] ||
        list.filter(function (el) { return !el.matches("[data-addbox-close], [data-modal-close], [data-ds-dialog-close]"); })[0] ||
        list[0];
    }
    if (entry) entry.focus({ preventScroll: false });
    else {
      if (!panel.hasAttribute("tabindex")) panel.setAttribute("tabindex", "-1");
      panel.focus();
    }
  }

  function trap(panel) {
    function onKey(event) {
      if (event.key !== "Tab") return;
      var list = focusables(panel);
      if (!list.length) {
        event.preventDefault();
        return;
      }
      var first = list[0];
      var last = list[list.length - 1];
      var inside = panel.contains(document.activeElement);
      if (event.shiftKey && (document.activeElement === first || !inside)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (document.activeElement === last || !inside)) {
        event.preventDefault();
        first.focus();
      }
    }
    document.addEventListener("keydown", onKey, true);
    return function release() {
      document.removeEventListener("keydown", onKey, true);
    };
  }

  /* ---- ds::dialog: native modal <dialog> -------------------------------
   * The trigger (a.ds-dialog-trigger[data-ds-dialog-open]) stays a normal
   * button in place; the dialog opens with showModal() (top layer, ::backdrop
   * scrim, the page inert), focus moves to its first field and stays inside,
   * Esc / × / Cancel / a backdrop click ask before discarding edits (the
   * shared HfsUnsaved check), reset its forms and hand focus back to the
   * trigger. Without JavaScript the trigger's #id link opens it via :target. */
  var reduced = window.matchMedia ? window.matchMedia("(prefers-reduced-motion: reduce)") : { matches: false };
  var openers = new WeakMap();
  var traps = new WeakMap();

  function dialogOf(id) {
    var el = id && document.getElementById(id);
    return el && el.tagName === "DIALOG" && el.classList.contains("ds-dialog") ? el : null;
  }

  function openDialog(dialog, trigger) {
    if (!dialog || dialog.open && dialog.matches(":modal")) return;
    if (dialog.open) dialog.close(); // rendered open (no-JS fallback) → modal
    openers.set(dialog, trigger || document.querySelector('[data-ds-dialog-open="' + dialog.id + '"]'));
    dialog.removeAttribute("data-closing");
    dialog.showModal();
    if (!traps.has(dialog)) traps.set(dialog, trap(dialog));
    // showModal() focuses the first control (the ×); the first field is
    // where the user starts.
    focusFirst(dialog, true);
  }

  function finishClose(dialog) {
    dialog.removeAttribute("data-closing");
    if (dialog.open) dialog.close();
  }

  function closeDialog(dialog, opts) {
    if (!dialog || !dialog.open || dialog.hasAttribute("data-closing")) return;
    var asked = opts && opts.force ? Promise.resolve(true)
      : window.HfsUnsaved ? window.HfsUnsaved.confirmDiscard(dialog) : Promise.resolve(true);
    asked.then(function (discard) {
      if (!discard || !dialog.open) return;
      if (!(opts && opts.keep)) {
        dialog.querySelectorAll("form").forEach(function (form) { form.reset(); });
      }
      if (reduced.matches) { finishClose(dialog); return; }
      // A short fade out (ds.css keys it off data-closing), then close.
      dialog.setAttribute("data-closing", "");
      setTimeout(function () { finishClose(dialog); }, 140);
    });
  }

  document.addEventListener("close", function (event) {
    var dialog = event.target;
    if (!dialog || !dialog.classList || !dialog.classList.contains("ds-dialog")) return;
    if (traps.has(dialog)) { traps.get(dialog)(); traps.delete(dialog); }
    var trigger = openers.get(dialog);
    openers.delete(dialog);
    if (trigger && document.contains(trigger) && typeof trigger.focus === "function") trigger.focus();
    if (window.location.hash === "#" + dialog.id && window.history.replaceState) {
      window.history.replaceState(null, "", window.location.pathname + window.location.search);
    }
  }, true);

  document.addEventListener("cancel", function (event) {
    var dialog = event.target;
    if (!dialog || !dialog.classList || !dialog.classList.contains("ds-dialog") || dialog.id === "resource-modal") return;
    event.preventDefault();
    closeDialog(dialog);
  }, true);

  document.addEventListener("click", function (event) {
    var t = event.target;
    var open = t.closest && t.closest("[data-ds-dialog-open]");
    if (open) {
      var dialog = dialogOf(open.getAttribute("data-ds-dialog-open"));
      if (dialog) {
        event.preventDefault();
        openDialog(dialog, open);
      }
      return;
    }
    var closer = t.closest && t.closest("[data-ds-dialog-close], [data-addbox-close]");
    var owner = closer && closer.closest("dialog.ds-dialog");
    if (owner && owner.id !== "resource-modal") {
      event.preventDefault();
      closeDialog(owner);
      return;
    }
    // A click on the ::backdrop lands on the <dialog> element itself.
    if (t.tagName === "DIALOG" && t.classList.contains("ds-dialog") && t.id !== "resource-modal" && t.matches(":modal")) {
      var r = t.getBoundingClientRect();
      var inside = event.clientX >= r.left && event.clientX <= r.right && event.clientY >= r.top && event.clientY <= r.bottom;
      if (!inside) closeDialog(t);
    }
  });

  window.HfsDialog = {
    trap: trap,
    focusFirst: focusFirst,
    open: function (dialog, trigger) { openDialog(typeof dialog === "string" ? dialogOf(dialog) : dialog, trigger); },
    close: function (dialog, opts) { closeDialog(typeof dialog === "string" ? dialogOf(dialog) : dialog, opts); },
  };

  function boot() {
    wire(document);
    // A dialog the server rendered open (a submit that failed validation),
    // or one named by the URL hash, opens as a real modal.
    var auto = document.querySelectorAll("dialog.ds-dialog[data-ds-dialog-autoopen][open]");
    for (var i = 0; i < auto.length; i++) openDialog(auto[i]);
    var hashed = window.location.hash.length > 1 ? dialogOf(decodeURIComponent(window.location.hash.slice(1))) : null;
    if (hashed) openDialog(hashed);
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot);
  else boot();
  document.addEventListener("htmx:afterSettle", function (event) {
    wire(event.target && event.target.querySelectorAll ? event.target : document);
  });
  document.addEventListener("hm:navigated", function () {
    wire(document);
  });
  window.addEventListener("load", function () {
    wire(document);
  });
})();
