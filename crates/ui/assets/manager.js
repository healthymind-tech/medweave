/*
 * Manager console behaviours (progressive enhancement only — every page works
 * without this script):
 *
 *  - [data-inherit-target]   "Inherit from server" switches disable their fieldset
 *  - [data-copy]             copy-to-clipboard buttons (base URLs)
 *  - [data-confirm]          in-page confirmation (HfsConfirm) before submitting
 *  - [data-typed-confirm]    "type the name to delete" forms
 *  - [data-reveal]           radio cards that reveal their detail panel
 *  - [data-slug-from]        endpoint name suggested from the display name
 *  - [data-wizard]           the new-endpoint stepper
 *  - [data-autofocus]        error summaries take focus after a failed save
 *  - [data-dialog-href]      a link whose page opens in a modal <dialog> instead
 *                            (its HX-Request fragment); [data-dialog-close] closes it
 *  - [data-busy-submit]      forms whose submit button shows its busy label
 *  - [data-fill-input]       buttons that put a suggested value into an input
 */
(function () {
  "use strict";

  function each(sel, root, fn) {
    var nodes = (root || document).querySelectorAll(sel);
    for (var i = 0; i < nodes.length; i++) fn(nodes[i]);
  }

  // Inherit switches.
  function syncInherit(input) {
    (input.getAttribute("data-inherit-target") || "").split(/\s+/).forEach(function (id) {
      var target = id && document.getElementById(id);
      if (target) target.disabled = input.checked;
    });
    // The read-only "what inheriting means" box (UX-11).
    each('[data-inherit-shows="' + input.name + '"]', input.form || document, function (box) {
      box.hidden = !input.checked;
    });
  }
  // Customising (console redesign §7): the section's form, hidden while
  // inheriting, expands into place (260 ms) instead of appearing at once.
  var reducedMotion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  function revealInherit(input) {
    if (reducedMotion) return;
    (input.getAttribute("data-inherit-target") || "").split(/\s+/).forEach(function (id) {
      var target = id && document.getElementById(id);
      if (!target || !target.animate || !target.offsetHeight) return;
      target.style.overflow = "hidden";
      var anim = target.animate(
        [{ height: "0px", opacity: 0 }, { height: target.offsetHeight + "px", opacity: 1 }],
        { duration: 260, easing: "cubic-bezier(.2,.7,.2,1)" }
      );
      anim.onfinish = anim.oncancel = function () {
        target.style.overflow = "";
      };
    });
  }
  document.addEventListener("change", function (e) {
    var t = e.target;
    if (t && t.matches && t.matches("[data-inherit-target]")) {
      syncInherit(t);
      if (!t.checked) revealInherit(t);
    }
    if (t && t.matches && t.matches("input[type=radio][data-reveal]")) syncReveal(t.name);
  });

  // Copy buttons.
  var live = document.createElement("div");
  live.className = "visually-hidden";
  live.setAttribute("aria-live", "polite");
  function attachLive() {
    if (!live.isConnected) document.body.appendChild(live);
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", attachLive);
  else attachLive();
  document.addEventListener("click", function (e) {
    var btn = e.target.closest && e.target.closest("[data-copy]");
    if (!btn) return;
    var text = btn.getAttribute("data-copy");
    var done = function () {
      var msg = document.body.getAttribute("data-msg-copied") || "Copied";
      live.textContent = msg;
      btn.classList.add("is-copied");
      if (window.HM && window.HM.toast) window.HM.toast(msg);
      setTimeout(function () {
        btn.classList.remove("is-copied");
        live.textContent = "";
      }, 1500);
    };
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(done, function () {});
    }
  });

  // Confirmations through the shared in-page dialog.
  document.addEventListener("click", function (e) {
    // A button carrying the question, or a submit button of a form that
    // carries it (`<form data-confirm>`: console user and sync job Delete).
    var btn = e.target.closest && e.target.closest(
      "button[data-confirm], form[data-confirm] button[type=submit], form[data-confirm] button:not([type])"
    );
    // conformance-crud.js asks for its own Delete buttons (View Definitions,
    // SQL Queries/Views...): asking here too opened a second dialog that
    // superseded the first, and the delete never ran.
    if (!btn || btn.hasAttribute("data-confirmed") || btn.hasAttribute("data-crud-delete")) return;
    var question = btn.getAttribute("data-confirm") || (btn.form && btn.form.getAttribute("data-confirm"));
    if (!question || !window.HfsConfirm) return;
    e.preventDefault();
    window.HfsConfirm.ask(question, { danger: true }).then(function (ok) {
      if (!ok) return;
      // The pass is for this one click: a page restored from the
      // back/forward cache must ask again.
      btn.setAttribute("data-confirmed", "");
      try {
        btn.click();
      } finally {
        btn.removeAttribute("data-confirmed");
      }
    });
  });

  // Link → modal dialog (the endpoint delete dialog). Without <dialog> or on
  // any failure the link simply navigates to the full page.
  document.addEventListener("click", function (e) {
    var a = e.target.closest && e.target.closest("a[data-dialog-href]");
    if (!a || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    if (typeof HTMLDialogElement !== "function") return;
    e.preventDefault();
    fetch(a.href, { headers: { "HX-Request": "true" }, credentials: "same-origin" })
      .then(function (r) {
        if (!r.ok) throw new Error(String(r.status));
        return r.text();
      })
      .then(function (html) {
        var d = document.getElementById("mgr-dialog");
        if (!d) {
          d = document.createElement("dialog");
          d.id = "mgr-dialog";
          d.className = "ds-ep-delete-dialog";
          d.setAttribute("aria-labelledby", "ep-delete-title");
          document.body.appendChild(d);
          d.addEventListener("close", function () {
            d.innerHTML = "";
            a.focus();
          });
        }
        d.innerHTML = html;
        d.showModal();
        init();
        var input = d.querySelector("input[name=confirm]");
        if (input) input.focus();
      })
      .catch(function () {
        window.location.href = a.href;
      });
  });
  document.addEventListener("click", function (e) {
    var close = e.target.closest && e.target.closest("[data-dialog-close]");
    var d = close && close.closest("dialog");
    if (!d) return;
    e.preventDefault();
    d.close();
  });

  // Busy state of a submitting form: its submit button says what is going on.
  document.addEventListener("submit", function (e) {
    var form = e.target;
    if (!form.matches || !form.matches("form[data-busy-submit]") || e.defaultPrevented) return;
    var btn = e.submitter || form.querySelector("[data-busy-label]");
    if (!btn) return;
    var label = btn.getAttribute("data-busy-label");
    if (label) btn.textContent = label;
    btn.setAttribute("aria-busy", "true");
    btn.classList.add("is-busy");
    var status = form.querySelector("[data-busy-status]");
    if (status && label) status.textContent = label;
    // Disabled after this tick, so the click still submits the form.
    setTimeout(function () {
      btn.disabled = true;
    }, 0);
  });

  // Suggested values ("Use default1-2").
  document.addEventListener("click", function (e) {
    var b = e.target.closest && e.target.closest("[data-fill-input]");
    if (!b) return;
    var input = document.getElementById(b.getAttribute("data-fill-input"));
    if (!input) return;
    input.value = b.getAttribute("data-fill-value") || "";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.focus();
  });

  // Typed-name confirmations.
  function wireTyped(form) {
    var expected = form.getAttribute("data-typed-confirm");
    var input = form.querySelector("input[name=confirm]");
    var submit = form.querySelector("[data-typed-confirm-submit]");
    if (!input || !submit) return;
    var sync = function () {
      submit.disabled = input.value.trim() !== expected;
    };
    input.addEventListener("input", sync);
    sync();
  }

  // Reveal panels of radio cards.
  function syncReveal(name) {
    each('input[type=radio][name="' + name + '"][data-reveal]', document, function (r) {
      each('[data-reveal-id="' + r.getAttribute("data-reveal") + '"]', document, function (panel) {
        panel.classList.toggle("is-shown", r.checked);
      });
    });
  }

  // Slug suggestion: lower-case, a-z0-9 and dashes, until the user edits it.
  function wireSlug(input) {
    var source = input.form && input.form.elements[input.getAttribute("data-slug-from")];
    if (!source) return;
    var touched = input.value !== "";
    input.addEventListener("input", function () {
      touched = true;
    });
    source.addEventListener("input", function () {
      if (touched) return;
      var slug = source.value
        .toLowerCase()
        .normalize("NFKD")
        .replace(/[^a-z0-9]+/g, "-")
        .replace(/^-+|-+$/g, "")
        .replace(/^[^a-z]+/, "")
        .slice(0, 63)
        .replace(/-+$/, "");
      input.value = slug;
      input.dispatchEvent(new Event("change", { bubbles: true }));
    });
  }

  // The new-endpoint URL preview (G1-32): the base URL the endpoint will
  // get, from Path (or Name while Path is empty).
  document.addEventListener("input", function (e) {
    var t = e.target;
    if (!t || !t.matches || !t.matches("[data-url-part]") || !t.form) return;
    var out = t.form.querySelector("[data-url-preview]");
    if (!out) return;
    var path = t.form.elements.path && t.form.elements.path.value.trim();
    var name = t.form.elements.name && t.form.elements.name.value.trim();
    out.textContent = out.getAttribute("data-url-preview") + (path || name || "");
  });
  document.addEventListener("change", function (e) {
    var t = e.target;
    if (t && t.matches && t.matches("[data-url-part]")) t.dispatchEvent(new Event("input", { bubbles: true }));
  });

  // The new-endpoint stepper.
  function wireWizard(form) {
    var steps = form.querySelectorAll("[data-wizard-step]");
    var nav = form.querySelector("[data-wizard-steps]");
    var back = form.querySelector("[data-wizard-back]");
    var next = form.querySelector("[data-wizard-next]");
    var submit = form.querySelector("[data-wizard-submit]");
    if (!steps.length || !nav) return;
    var current = 0;
    // A failed submit lands on the first step with an error.
    for (var i = 0; i < steps.length; i++) {
      if (steps[i].querySelector(".ds-field--error, .ds-field__error")) {
        current = i;
        break;
      }
    }
    nav.hidden = false;
    next.hidden = false;
    function show(n, focus) {
      current = Math.max(0, Math.min(steps.length - 1, n));
      for (var i = 0; i < steps.length; i++) steps[i].hidden = i !== current;
      var buttons = nav.querySelectorAll("[data-wizard-go]");
      for (var j = 0; j < buttons.length; j++) {
        if (j === current) buttons[j].setAttribute("aria-current", "step");
        else buttons[j].removeAttribute("aria-current");
        buttons[j].classList.toggle("is-done", j < current);
        // ds steps: the step's state class (done / current / todo).
        var li = buttons[j].closest(".ds-steps__step");
        if (li) {
          li.classList.toggle("ds-steps__step--done", j < current);
          li.classList.toggle("ds-steps__step--current", j === current);
          li.classList.toggle("ds-steps__step--todo", j > current);
        }
      }
      // No Back on the first step (G1-31).
      back.hidden = current === 0;
      var last = current === steps.length - 1;
      next.hidden = last;
      submit.hidden = !last;
      if (last && window.htmx) {
        var preview = form.querySelector("[data-wizard-preview]");
        if (preview) window.htmx.trigger(preview, "click");
      }
      var heading = steps[current].querySelector("h2");
      if (heading && focus) {
        heading.setAttribute("tabindex", "-1");
        heading.focus({ preventScroll: false });
      }
    }
    // The stepper, and the review's "Edit" links (UX-22), go to a step.
    form.addEventListener("click", function (e) {
      var b = e.target.closest("[data-wizard-go]");
      if (b) show(parseInt(b.getAttribute("data-wizard-go"), 10), true);
    });
    back.addEventListener("click", function () {
      show(current - 1, true);
    });
    next.addEventListener("click", function () {
      // Native constraint check of the visible step before moving on.
      var fields = steps[current].querySelectorAll("input, select, textarea");
      for (var i = 0; i < fields.length; i++) {
        if (!fields[i].disabled && fields[i].offsetParent !== null && !fields[i].checkValidity()) {
          fields[i].reportValidity();
          return;
        }
      }
      show(current + 1, true);
    });
    show(current, false);
  }

  // `data-show-when="field=value1|value2"`: show the block only while the
  // form's control `field` has one of the values (the sync job form's
  // per-kind / per-auth fields). Without script every block stays visible.
  function syncShowWhen(root) {
    each("[data-show-when]", root || document, function (el) {
      var rule = el.getAttribute("data-show-when").split("=");
      var form = el.closest("form");
      var control = form && form.elements[rule[0]];
      if (!control) return;
      var value = control.value;
      el.hidden = rule[1].split("|").indexOf(value) < 0;
    });
  }

  document.addEventListener("change", function (event) {
    var form = event.target && event.target.form;
    if (form && form.querySelector("[data-show-when]")) syncShowWhen(form);
  });

  // Unsaved-changes guard (UX-04) for every configuration form and the
  // wizard: any navigation away from an edited form (sidebar, endpoint
  // switcher, Back, in-page links, tab close) asks first; Save and Cancel
  // do not.
  function wireUnsaved(form) {
    if (!window.HfsUnsaved || form.__hmUnsaved) return;
    form.__hmUnsaved = true;
    var cue = form.querySelector(".ds-save-bar__actions, .ds-save-bar") || form;
    window.HfsUnsaved.track({ root: form, form: form, cue: cue });
  }

  // Verify panels (UX-02/07/08): stale marking when a checked field
  // changes, "Go to field", "Use suggested value", automatic run.
  function verifyPanels(form) {
    var out = [];
    if (!form) return out;
    each("[data-verify]", form, function (p) {
      out.push(p);
    });
    return out;
  }
  function watched(panel, name) {
    var list = (panel.getAttribute("data-verify-watch") || "").split(/\s+/);
    return list.indexOf(name) >= 0;
  }
  document.addEventListener("input", onVerifyEdit);
  document.addEventListener("change", onVerifyEdit);
  function onVerifyEdit(e) {
    var t = e.target;
    if (!t || !t.name || !t.form) return;
    verifyPanels(t.form).forEach(function (panel) {
      if (!watched(panel, t.name)) return;
      if (panel.querySelector("[data-verify-summary]")) {
        panel.classList.add("is-stale");
        each("[data-verify-stale]", panel, function (s) {
          s.hidden = false;
        });
      }
      if (panel.hasAttribute("data-verify-auto") && e.type === "input") {
        clearTimeout(panel.__hmAuto);
        panel.__hmAuto = setTimeout(function () {
          var run = panel.querySelector("[data-verify-run]");
          if (run && !run.disabled && run.offsetParent !== null) run.click();
        }, 600);
      }
    });
  }
  document.addEventListener("click", function (e) {
    var go = e.target.closest && e.target.closest("[data-verify-goto]");
    if (go) {
      var input = document.getElementById(go.getAttribute("data-verify-goto"));
      if (!input) return;
      e.preventDefault();
      // Reveal it: a wizard step, a closed disclosure, an inherit switch.
      var step = input.closest("[data-wizard-step]");
      if (step && step.hidden) {
        var form = input.closest("form");
        var steps = form ? form.querySelectorAll("[data-wizard-step]") : [];
        for (var i = 0; i < steps.length; i++) {
          if (steps[i] === step) {
            var goBtn = form.querySelector('[data-wizard-go="' + i + '"]');
            if (goBtn) goBtn.click();
          }
        }
      }
      var details = input.closest("details");
      if (details) details.open = true;
      // A field of an inherited section is hidden (console redesign §6):
      // point at that section's "Inherit from server" switch instead.
      var inherited = input.closest("fieldset.ds-inherit-target:disabled");
      if (inherited) {
        var sw = document.querySelector('[data-inherit-target~="' + inherited.id + '"]');
        if (sw) input = sw;
      }
      input.scrollIntoView({ block: "center" });
      input.focus({ preventScroll: true });
      var field = input.closest(".ds-field");
      if (field) {
        field.classList.add("is-verify-target");
        setTimeout(function () {
          field.classList.remove("is-verify-target");
        }, 2500);
      }
      return;
    }
    var fill = e.target.closest && e.target.closest("[data-verify-fill]");
    if (fill) {
      var target = document.getElementById(fill.getAttribute("data-verify-fill"));
      if (!target) return;
      target.value = fill.getAttribute("data-verify-value") || "";
      target.dispatchEvent(new Event("input", { bubbles: true }));
      target.dispatchEvent(new Event("change", { bubbles: true }));
      target.focus();
    }
  });
  // A fresh result takes focus so screen readers hear the outcome.
  document.addEventListener("htmx:afterSwap", function (e) {
    var t = e.detail && e.detail.target;
    if (!t || !t.matches || !t.matches("[data-verify-result]")) return;
    var panel = t.closest("[data-verify]");
    if (panel) panel.classList.remove("is-stale");
    var summary = t.querySelector("[data-verify-summary]");
    if (summary && !(panel && panel.hasAttribute("data-verify-auto"))) {
      summary.focus({ preventScroll: true });
      revealVerifyResult(t, summary);
    }
  });

  // Bring the first failing step (else the summary) into view above the
  // sticky save bar: its height becomes the steps' scroll margin, so the
  // bar never covers what the check found.
  function revealVerifyResult(result, summary) {
    var bar = document.querySelector(".ds-save-bar");
    var barHeight = bar ? Math.ceil(bar.getBoundingClientRect().height) : 0;
    document.documentElement.style.setProperty("--save-bar-h", barHeight + "px");
    var first = result.querySelector(".ds-verify-step--fail") ||
      result.querySelector(".ds-verify-step--warn") || summary;
    // Instant: a smooth scroll can still be under way when the reader (or
    // a screenshot) looks, with the step half under the bar.
    first.scrollIntoView({ block: "nearest", behavior: "auto" });
    // In the Verify aside (its own scroll box) the scroll margin is measured
    // against the aside, not the floating bar: nudge whatever scrolls until
    // the step clears the bar.
    var top = bar ? bar.getBoundingClientRect().top : Infinity;
    var limit = Math.min(window.innerHeight, top > 0 && top < window.innerHeight ? top - 8 : Infinity);
    var over = first.getBoundingClientRect().bottom - limit;
    var box = first.closest(".config-aside");
    if (over > 0 && box && box.scrollHeight > box.clientHeight) {
      box.scrollTop += over;
      over = first.getBoundingClientRect().bottom - limit;
    }
    if (over > 0) window.scrollBy(0, over);
  }

  // Elements wired once each (pages swapped in place bring new elements).
  function once(el, key) {
    if (el["__hm" + key]) return false;
    el["__hm" + key] = true;
    return true;
  }

  // Absolute URLs on this origin (what to register at an IdP, UX-12).
  function absolutize() {
    each("[data-absolute]", document, function (el) {
      el.textContent = location.origin + el.getAttribute("data-absolute");
    });
    each("[data-absolute-copy]", document, function (el) {
      el.setAttribute("data-copy", location.origin + el.getAttribute("data-absolute-copy"));
    });
  }

  function init() {
    absolutize();
    syncShowWhen(document);
    each("[data-inherit-target]", document, syncInherit);
    each("form[data-typed-confirm]", document, function (f) {
      if (once(f, "Typed")) wireTyped(f);
    });
    each("form[data-unsaved-form], form[data-unsaved-form-auto]", document, wireUnsaved);
    var names = {};
    each("input[type=radio][data-reveal]", document, function (r) {
      names[r.name] = true;
    });
    Object.keys(names).forEach(syncReveal);
    each("[data-slug-from]", document, function (i) {
      if (once(i, "Slug")) wireSlug(i);
    });
    each("form[data-wizard]", document, function (f) {
      if (once(f, "Wizard")) wireWizard(f);
    });
    var focus = document.querySelector("[data-autofocus]");
    if (focus && once(focus, "Focus")) focus.focus();
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
  // Pages swapped in place by the shell (shell.js).
  document.addEventListener("hm:navigated", init);
})();
