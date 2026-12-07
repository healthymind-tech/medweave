/* Typed value controls of the Resources search builder (hm/search-builder-typed).

   Once a condition row names a parameter, search-builder.js asks the server
   for the control that fits its search type (`/ui/resources/value-control`,
   decided in src/search_value.rs) and mounts it under the row with
   `HfsSearchValue.mount(panel, { onApply })`. This script is the thin adapter
   between that server-rendered form and the shared widgets of
   `fhir-inputs.js` (window.HfsFhirInputs — ValueSet chips, code type-ahead,
   reference picker, UCUM unit box, date picker): it installs them, keeps the
   picks they report, previews the query the form builds and hands the built
   pairs to the builder.

   The query string itself is built on the server
   (`/ui/resources/condition`, `search_value::build_parts`): prefixes,
   modifiers, `system|code`, comma OR, the `ge`+`le` pair of a range, chained
   keys, composites and FHIR escaping are tested there, not re-implemented
   here. */
(function () {
  "use strict";

  var CONDITION = "/ui/resources/condition";

  function debounce(fn, ms) {
    var timer = 0;
    return function () {
      clearTimeout(timer);
      timer = setTimeout(fn, ms);
    };
  }

  /* The form as a query string, with what the widgets hold rather than what
     their text boxes show: chips become `value`s, a picked code replaces its
     display label, picked references become `value`s. */
  function formQuery(form) {
    var data = new URLSearchParams();
    var kind = form.dataset.kind;
    Array.prototype.forEach.call(form.elements, function (el) {
      if (!el.name || el.disabled) return;
      if ((el.type === "radio" || el.type === "checkbox") && !el.checked) return;
      if (el.closest("[hidden]")) return;
      var value = el.value;
      if (el.name === "code" && el.dataset.svCode !== undefined) {
        value = el.dataset.svCode;
      }
      data.append(el.name, value);
    });
    if (kind === "valueset") {
      form.querySelectorAll("[data-fhir-chip]").forEach(function (chip) {
        var code = chip.dataset.code || "";
        if (code) data.append("value", code);
      });
    }
    if (kind === "reference") {
      var picks = form.querySelectorAll("[data-sv-pick]");
      if (picks.length && !(form.elements.chain_type && form.elements.chain_type.value)) {
        data.delete("text");
        picks.forEach(function (pick) {
          data.append("value", pick.dataset.svPick);
        });
      }
    }
    return data.toString();
  }

  function build(form) {
    return fetch(CONDITION + "?" + formQuery(form), { credentials: "same-origin" })
      .then(function (response) {
        return response.ok ? response.text() : "";
      })
      .then(function (html) {
        var tpl = document.createElement("template");
        tpl.innerHTML = html;
        var out = tpl.content.querySelector("[data-parts]");
        return {
          node: out,
          parts: out && out.dataset.error !== "true"
            ? (out.dataset.parts || "").split("&").filter(Boolean)
            : [],
        };
      });
  }

  function pickChip(host, reference, label) {
    if (host.querySelector('[data-sv-pick="' + CSS.escape(reference) + '"]')) return;
    var chip = document.createElement("span");
    chip.className = "ds-chip ds-fhir-chip";
    chip.dataset.svPick = reference;
    var text = document.createElement("span");
    text.className = "ds-fhir-chip__label";
    text.textContent = label && label !== reference ? label + " · " + reference : reference;
    var remove = document.createElement("button");
    remove.type = "button";
    remove.className = "ds-fhir-chip__remove";
    remove.setAttribute("aria-label", "× " + reference);
    remove.textContent = "×";
    remove.addEventListener("click", function () {
      chip.remove();
      host.dispatchEvent(new Event("input", { bubbles: true }));
    });
    chip.appendChild(text);
    chip.appendChild(remove);
    host.appendChild(chip);
  }

  var leafSeq = 0;

  /* Wires one server-rendered control. `opts.onApply(parts)` receives the
     built `key=value` pairs; `opts.initialValues` are the row's current
     references (a reference row opens with them as picks). */
  function mount(root, opts) {
    var form = root.querySelector("form[data-search-value]");
    if (!form) return null;
    opts = opts || {};
    if (window.HfsFhirInputs) window.HfsFhirInputs.install(form);
    var preview = form.querySelector("[data-sv-preview]");
    var seq = 0;

    function refreshPreview() {
      var mine = ++seq;
      build(form).then(function (result) {
        if (mine !== seq || !preview) return;
        preview.textContent = "";
        /* The live preview only shows a built query; why nothing builds
           yet is said on Apply, not while the person is still choosing. */
        if (result.node && result.parts.length) {
          Array.prototype.slice.call(result.node.childNodes).forEach(function (n) {
            preview.appendChild(n);
          });
        }
      });
    }
    var schedule = debounce(refreshPreview, 200);

    /* Code type-ahead: keep the picked code, not the label it displays. */
    form.addEventListener("fhir-input:select", function (event) {
      var target = event.target;
      var detail = event.detail || {};
      if (target.name === "code") {
        target.dataset.svCode = detail.code || "";
        if (form.elements.system && detail.system) form.elements.system.value = detail.system;
      } else if (target.dataset.fhirInput === "reference" && detail.reference) {
        var picks = form.querySelector("[data-sv-picks]");
        if (picks) {
          pickChip(picks, detail.reference, detail.display);
          target.value = "";
        }
      }
      schedule();
    });
    form.addEventListener("fhir-input:free", function (event) {
      if (event.target.name === "code") delete event.target.dataset.svCode;
      schedule();
    });
    form.addEventListener("input", function (event) {
      if (event.target.name === "code") delete event.target.dataset.svCode;
      schedule();
    });
    form.addEventListener("change", schedule);
    form.addEventListener("fhir-input:multi", schedule);
    form.addEventListener("fhir-input:commit", schedule);

    /* Date range: the single value hides while the from/to pair shows. */
    var range = form.querySelector("[data-sv-range]");
    if (range) {
      range.addEventListener("change", function () {
        var single = form.querySelector("[data-sv-single]");
        var pair = form.querySelector("[data-sv-range-fields]");
        if (single) single.hidden = range.checked;
        if (pair) pair.hidden = !range.checked;
      });
    }

    /* Guided chain: the leaf list follows the chosen target type. */
    var chainType = form.querySelector("[data-sv-chain-type]");
    var chainLeaf = form.querySelector("[data-sv-chain-leaf]");
    if (chainType && chainLeaf) {
      form.querySelectorAll("datalist[data-sv-leaves]").forEach(function (list) {
        list.id = "sv-leaves-" + ++leafSeq;
      });
      var syncLeaves = function () {
        var list = form.querySelector(
          'datalist[data-sv-leaves="' + CSS.escape(chainType.value) + '"]',
        );
        if (list) chainLeaf.setAttribute("list", list.id);
        else chainLeaf.removeAttribute("list");
        chainLeaf.disabled = !chainType.value;
        /* Chaining matches a field of the target, not a reference: the
           picker steps aside for the chained value. */
        var refGroup = form.querySelector("[data-sv-ref-group]");
        var chainValue = form.querySelector("[data-sv-chain-value]");
        if (refGroup) refGroup.hidden = !!chainType.value;
        if (chainValue) chainValue.hidden = !chainType.value;
        schedule();
      };
      chainType.addEventListener("change", syncLeaves);
      syncLeaves();
    }

    /* A reference row opens with its current references as picks. */
    var picksHost = form.querySelector("[data-sv-picks]");
    if (picksHost && opts.initialValues && opts.initialValues.length > 1) {
      var text = form.elements.text;
      if (text) text.value = "";
      opts.initialValues.forEach(function (reference) {
        pickChip(picksHost, reference, "");
      });
    }

    form.addEventListener("submit", function (event) {
      /* This form sits inside the builder's own form: its submit must not
         reach that one (which would run the search). */
      event.preventDefault();
      event.stopPropagation();
      build(form).then(function (result) {
        if (preview && result.node) {
          preview.textContent = "";
          Array.prototype.slice.call(result.node.childNodes).forEach(function (n) {
            preview.appendChild(n);
          });
        }
        if (result.parts.length && opts.onApply) opts.onApply(result.parts);
      });
    });

    refreshPreview();
    return {
      form: form,
      destroy: function () {
        if (window.HfsFhirInputs) window.HfsFhirInputs.destroy(form);
      },
    };
  }

  window.HfsSearchValue = { mount: mount, formQuery: formQuery };
})();
