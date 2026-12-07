/* Shared typed FHIR value inputs (hm/editor-smart-inputs).

   One progressively enhanced module for every console screen that edits or
   filters a FHIR value — the resource editor's guided form and the Resources
   search builder share it, so a ValueSet picker, a reference picker or a UCUM
   unit box looks and behaves the same everywhere. The module knows nothing
   about the page it runs on: markup declares what a field is, and the module
   reports what the user chose through bubbling CustomEvents. Without
   JavaScript every field stays the plain input the server rendered.

   Markup contract (all attributes on the element carrying `data-fhir-input`):

   data-fhir-input="code"       <input> — ValueSet combobox.
       data-vs-url      bound ValueSet canonical (searched through
                        /ui/editor/expand when no embedded options)
       data-options     JSON [{s,c,d}] embedded expansion (optional)
       data-strength    required | extensible | preferred | example; only
                        `required` refuses free text
       data-system / data-code / data-display   the current coding
   data-fhir-input="multi"      <div> — chips + searchable checkbox list.
       same data-vs-url / data-options / data-strength, plus data-max
       (0 = unbounded); chips are its `[data-fhir-chip]` children
       (data-index, data-system, data-code), each with a
       `[data-fhir-chip-remove]` button; the search box is its
       `input[data-fhir-multi-search]`. Changes are buffered while the list
       is open and reported once it closes.
   data-fhir-input="reference"  <input> — resource picker over the FHIR API.
       data-targets     comma-separated resource types ("" = common types)
       data-mode        "canonical" picks a canonical resource's `url`
   data-fhir-input="unit"       <input> — UCUM unit combobox (common units
                        embedded below; free text allowed).
   data-fhir-input="date"       wrapper <span> holding the text input
       (`[data-fhir-date-text]`) and a `<details class="ds-fhir-date__picker">`
       with native pickers; data-kind = date | datetime | instant | time.
       Partial dates (YYYY, YYYY-MM) stay typeable in the text box.
   data-fhir-check="KIND"       any <input>/<textarea> — live validation.
       KIND: integer | positiveInt | unsignedInt | decimal | date | datetime
             | instant | time | uri | url | canonical | text | reference
       data-min / data-max (+ data-min-exclusive / data-max-exclusive),
       data-maxlength, data-closed (a code field that must come from its
       list). The message lands in the nearest `[data-fhir-check-msg]`
       inside the closest `[data-fhir-field]`; `aria-invalid` is kept in
       step. Numeric kinds refuse characters that can never be valid.

   Events (bubble from the field element):
     fhir-input:select   detail {system, code, display} (code/unit/multi item)
                         or {reference, display, type, id, url} (reference)
     fhir-input:free     detail {text}         free entry accepted
     fhir-input:clear    detail {}             field emptied
     fhir-input:multi    detail {items}        ordered; each item is
                         {index} (an existing chip) or {system, code, display}
     fhir-input:commit   detail {value}        a picker wrote the text box

   API (window.HfsFhirInputs):
     install(scope)      enhance every field under scope (idempotent; also
                         runs on load and after htmx swaps)
     destroy(scope)      close popups opened from fields under scope
     expand(url, filter, count) -> Promise {codes:[{system,code,display}],
                         total, unavailable} — cached for the session
     searchResources(types, query, mode) -> Promise [{type,id,reference,
                         display,url}]
     units               the embedded UCUM list [{c, u, d}]
     validate(kind, value, opts) -> null | message text
     check(field)        runs a field's live check now; true when valid
     invalidFields(scope) -> the fields under scope currently invalid

   Messages come from `#hfs-fhir-input-msgs` (`partials/fhir-input-
   messages.html`, `data-msg-*`), so every locale is served; the English
   fallbacks below only cover a page that forgot the partial. Popups use the
   shared `.ds-combobox__listbox` / `.ds-combobox__option` look, positioned fixed
   inside the viewport (flipped above when there is no room below) so no
   scrolling or overflow-hidden ancestor clips them. */
(function () {
  "use strict";

  if (window.HfsFhirInputs) return;

  /* ---- messages --------------------------------------------------------- */

  var FALLBACK = {
    invalidInteger: "Enter a whole number.",
    invalidDecimal: "Enter a number, e.g. 1.50.",
    invalidDate: "Use YYYY, YYYY-MM or YYYY-MM-DD.",
    invalidDatetime: "Use YYYY, YYYY-MM, YYYY-MM-DD or YYYY-MM-DDThh:mm:ss with a time zone.",
    invalidInstant: "Use YYYY-MM-DDThh:mm:ss.sss with a time zone.",
    invalidTime: "Use hh:mm:ss.",
    invalidUri: "A URI cannot contain spaces.",
    invalidUrl: "Enter an absolute URL, e.g. https://example.org/x.",
    invalidCanonical: "Enter a canonical URL, optionally with |version.",
    invalidReference: "Use Type/id, an absolute URL or #contained-id.",
    blank: "Enter a value or remove the field.",
    tooLong: "At most {max} characters.",
    belowMin: "Must be at least {min}.",
    aboveMax: "Must be at most {max}.",
    belowMinExclusive: "Must be greater than {min}.",
    aboveMaxExclusive: "Must be less than {max}.",
    notInList: "Choose a value from the list.",
    noMatches: "No matches.",
    typeToSearch: "Type to search…",
    searching: "Searching…",
    unavailable: "Value set not available — type a code.",
    tooMany: "Showing {shown} of {total} — type to narrow.",
    maxItems: "At most {max} selected.",
    useTyped: "Use “{text}”",
    removeChip: "Remove {label}",
  };

  function msg(key, args) {
    var host = document.getElementById("hfs-fhir-input-msgs");
    var attr = "msg" + key.charAt(0).toUpperCase() + key.slice(1);
    var text = (host && host.dataset[attr]) || FALLBACK[key] || key;
    Object.keys(args || {}).forEach(function (name) {
      text = text.split("{" + name + "}").join(String(args[name]));
    });
    return text;
  }

  function emit(el, name, detail) {
    el.dispatchEvent(new CustomEvent(name, { bubbles: true, detail: detail || {} }));
  }

  /* ---- validation -------------------------------------------------------- */

  var RE = {
    integer: /^[-+]?(0|[1-9][0-9]*)$/,
    decimal: /^-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?$/,
    date: /^([0-9]{4})(-(0[1-9]|1[0-2])(-(0[1-9]|[12][0-9]|3[01]))?)?$/,
    datetime: /^([0-9]{4})(-(0[1-9]|1[0-2])(-(0[1-9]|[12][0-9]|3[01])(T([01][0-9]|2[0-3]):[0-5][0-9]:([0-5][0-9]|60)(\.[0-9]{1,9})?(Z|[+-]((0[0-9]|1[0-3]):[0-5][0-9]|14:00)))?)?)?$/,
    instant: /^([0-9]{4})-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T([01][0-9]|2[0-3]):[0-5][0-9]:([0-5][0-9]|60)(\.[0-9]{1,9})?(Z|[+-]((0[0-9]|1[0-3]):[0-5][0-9]|14:00))$/,
    time: /^([01][0-9]|2[0-3]):[0-5][0-9]:([0-5][0-9]|60)(\.[0-9]{1,9})?$/,
    uri: /^\S*$/,
    url: /^[A-Za-z][A-Za-z0-9+.-]*:\S+$/,
    canonical: /^\S+$/,
    reference: /^([A-Z][A-Za-z]+\/[A-Za-z0-9.-]{1,64}(\/_history\/[A-Za-z0-9.-]{1,64})?|#\S*|[A-Za-z][A-Za-z0-9+.-]*:\S+)$/,
  };

  /* A calendar date that the regex accepts but no calendar has (02-30). */
  function realDay(text) {
    var m = /^(\d{4})-(\d{2})-(\d{2})/.exec(text);
    if (!m) return true;
    var d = new Date(Date.UTC(+m[1], +m[2] - 1, +m[3]));
    return d.getUTCMonth() === +m[2] - 1 && d.getUTCDate() === +m[3];
  }

  /* `opts`: {min, max, minExclusive, maxExclusive, maxLength, closed,
     listed}. Returns the message for an invalid value, null when fine.
     Empty is fine: removing the field is how FHIR spells "no value". */
  function validate(kind, value, opts) {
    opts = opts || {};
    if (value === "" || value == null) return null;
    var numeric = kind === "integer" || kind === "positiveInt" || kind === "unsignedInt" ||
      kind === "integer64" || kind === "decimal";
    if (numeric) {
      var re = kind === "decimal" ? RE.decimal : RE.integer;
      if (!re.test(value)) return msg(kind === "decimal" ? "invalidDecimal" : "invalidInteger");
      var n = parseFloat(value);
      var min = opts.min !== undefined && opts.min !== "" ? parseFloat(opts.min) : NaN;
      var max = opts.max !== undefined && opts.max !== "" ? parseFloat(opts.max) : NaN;
      if (!isNaN(min) && (opts.minExclusive ? n <= min : n < min)) {
        return msg(opts.minExclusive ? "belowMinExclusive" : "belowMin", { min: opts.min });
      }
      if (!isNaN(max) && (opts.maxExclusive ? n >= max : n > max)) {
        return msg(opts.maxExclusive ? "aboveMaxExclusive" : "aboveMax", { max: opts.max });
      }
      return null;
    }
    if (kind === "date" || kind === "datetime" || kind === "instant" || kind === "time") {
      if (!RE[kind].test(value) || !realDay(value)) {
        return msg("invalid" + kind.charAt(0).toUpperCase() + kind.slice(1));
      }
      return null;
    }
    if (RE[kind] && !RE[kind].test(value)) {
      return msg("invalid" + kind.charAt(0).toUpperCase() + kind.slice(1));
    }
    if (!value.trim()) return msg("blank");
    if (opts.maxLength && value.length > Number(opts.maxLength)) {
      return msg("tooLong", { max: opts.maxLength });
    }
    if (opts.closed && opts.listed === false) return msg("notInList");
    return null;
  }

  function optsOf(field) {
    var d = field.dataset;
    return {
      min: d.min,
      max: d.max,
      minExclusive: d.minExclusive === "true",
      maxExclusive: d.maxExclusive === "true",
      maxLength: d.maxlength,
      closed: d.closed === "true",
      listed: d.listed === undefined ? undefined : d.listed === "true",
    };
  }

  function messageSlot(field) {
    var box = field.closest("[data-fhir-field]");
    return box ? box.querySelector("[data-fhir-check-msg]") : null;
  }

  function check(field) {
    var kind = field.dataset.fhirCheck;
    if (!kind) return true;
    var problem = validate(kind, field.value, optsOf(field));
    var slot = messageSlot(field);
    if (problem) {
      field.setAttribute("aria-invalid", "true");
      if (slot) { slot.textContent = problem; slot.hidden = false; }
    } else {
      field.removeAttribute("aria-invalid");
      if (slot) { slot.textContent = ""; slot.hidden = true; }
    }
    return !problem;
  }

  function invalidFields(scope) {
    return Array.prototype.filter.call(
      (scope || document).querySelectorAll("[data-fhir-check]"),
      function (field) { return !check(field); }
    );
  }

  /* Characters a numeric kind can never contain, refused as they are typed. */
  var ALLOWED = {
    integer: /^[-+0-9]*$/,
    integer64: /^[-+0-9]*$/,
    positiveInt: /^[+0-9]*$/,
    unsignedInt: /^[+0-9]*$/,
    decimal: /^[-+0-9.eE]*$/,
  };

  document.addEventListener("beforeinput", function (event) {
    var field = event.target;
    if (!field || !field.dataset || !ALLOWED[field.dataset.fhirCheck]) return;
    if (event.data == null || /^delete|^history/.test(event.inputType || "")) return;
    if (!ALLOWED[field.dataset.fhirCheck].test(event.data)) event.preventDefault();
  });

  document.addEventListener("input", function (event) {
    var field = event.target;
    if (field && field.dataset && field.dataset.fhirCheck) check(field);
  });

  /* ---- terminology ------------------------------------------------------- */

  var expandCache = new Map();
  var STORE_KEY = "hfs-fhir-expand:";

  function expand(url, filter, count) {
    filter = filter || "";
    count = count || 50;
    var key = url + "|" + filter + "|" + count;
    if (expandCache.has(key)) return expandCache.get(key);
    try {
      var stored = window.sessionStorage.getItem(STORE_KEY + key);
      if (stored) {
        var hit = Promise.resolve(JSON.parse(stored));
        expandCache.set(key, hit);
        return hit;
      }
    } catch (ignored) { /* private mode */ }
    var pending = fetch(
      "/ui/editor/expand?url=" + encodeURIComponent(url) +
        "&filter=" + encodeURIComponent(filter) + "&count=" + count,
      { credentials: "same-origin" }
    )
      .then(function (r) { return r.status === 200 ? r.json() : null; })
      .then(function (data) {
        var result = data
          ? { codes: data.codes || [], total: data.total == null ? (data.codes || []).length : data.total, unavailable: false }
          : { codes: [], total: 0, unavailable: true };
        if (!result.unavailable) {
          try { window.sessionStorage.setItem(STORE_KEY + key, JSON.stringify(result)); } catch (ignored) {}
        } else {
          expandCache.delete(key);
        }
        return result;
      })
      .catch(function () { expandCache.delete(key); return { codes: [], total: 0, unavailable: true }; });
    expandCache.set(key, pending);
    return pending;
  }

  /* ---- the FHIR API (reference picker) ---------------------------------- */

  function meta(name) {
    var el = document.querySelector('meta[name="' + name + '"]');
    return el ? el.content || "" : "";
  }
  function fhirUrl(path) {
    var base = meta("hfs-fhir-base").replace(/\/+$/, "");
    return base + path;
  }
  function fhirHeaders() {
    var h = { Accept: "application/fhir+json" };
    var tenant = meta("hfs-tenant");
    if (tenant) h["X-Tenant-ID"] = tenant;
    return h;
  }

  var NAMED = /^(Patient|Practitioner|PractitionerRole|RelatedPerson|Person|Organization|Location|HealthcareService|Group|Endpoint|InsurancePlan|Device|Medication|Substance|ResearchStudy)$/;
  var CANONICAL = /^(ValueSet|CodeSystem|StructureDefinition|Questionnaire|PlanDefinition|ActivityDefinition|Library|Measure|SearchParameter|OperationDefinition|ConceptMap|CapabilityStatement|ImplementationGuide|NamingSystem|GraphDefinition|StructureMap|ObservationDefinition|SpecimenDefinition|MessageDefinition|EventDefinition|ChargeItemDefinition|CompartmentDefinition|TerminologyCapabilities|ExampleScenario|EffectEvidenceSynthesis|Evidence|EvidenceVariable|RiskEvidenceSynthesis|ResearchDefinition|ResearchElementDefinition|TestScript)$/;
  var COMMON = ["Patient", "Practitioner", "Organization", "Location", "Encounter"];

  function humanName(name) {
    if (!name) return "";
    if (name.text) return name.text;
    return [(name.prefix || []).join(" "), (name.given || []).join(" "), name.family || ""]
      .join(" ").replace(/\s+/g, " ").trim();
  }

  function displayOf(resource) {
    var name = resource.name;
    if (Array.isArray(name) && name.length) return humanName(name[0]) || "";
    if (typeof name === "string") return resource.title || name;
    if (resource.title) return resource.title;
    if (resource.code && resource.code.text) return resource.code.text;
    if (resource.code && resource.code.coding && resource.code.coding[0]) {
      return resource.code.coding[0].display || resource.code.coding[0].code || "";
    }
    if (resource.deviceName && resource.deviceName[0]) return resource.deviceName[0].name || "";
    return "";
  }

  function searchResources(types, query, mode) {
    query = (query || "").trim();
    var list = (types && types.length ? types : COMMON).slice(0, 6);
    var direct = /^([A-Z][A-Za-z]+)\/([A-Za-z0-9.-]{1,64})$/.exec(query);
    var requests;
    if (direct) {
      requests = [fhirUrl("/" + direct[1] + "/" + direct[2])];
    } else {
      requests = list.map(function (type) {
        var params = ["_count=8"];
        if (query) {
          if (mode === "canonical" || CANONICAL.test(type)) params.push("name=" + encodeURIComponent(query));
          else if (NAMED.test(type)) params.push("name=" + encodeURIComponent(query));
          else if (/^[A-Za-z0-9.-]{1,64}$/.test(query)) params.push("_id=" + encodeURIComponent(query));
          else return null;
        } else {
          params.push("_sort=-_lastUpdated");
        }
        if (mode === "canonical") params.push("_elements=url,version,name,title");
        return fhirUrl("/" + type + "?" + params.join("&"));
      }).filter(Boolean);
    }
    return Promise.all(requests.map(function (url) {
      return fetch(url, { headers: fhirHeaders(), credentials: "same-origin" })
        .then(function (r) { return r.ok ? r.json() : null; })
        .catch(function () { return null; });
    })).then(function (bodies) {
      var out = [];
      bodies.forEach(function (body) {
        if (!body) return;
        var resources = body.resourceType === "Bundle"
          ? (body.entry || []).map(function (e) { return e.resource; }).filter(Boolean)
          : [body];
        resources.forEach(function (res) {
          if (!res.resourceType || !res.id) return;
          if (types && types.length && types.indexOf(res.resourceType) < 0) return;
          out.push({
            type: res.resourceType,
            id: res.id,
            reference: res.resourceType + "/" + res.id,
            display: displayOf(res),
            url: res.url || "",
            version: res.version || "",
          });
        });
      });
      return out;
    });
  }

  /* ---- UCUM -------------------------------------------------------------- */

  /* Common UCUM units: c = UCUM code (Quantity.code), u = the human unit
     (Quantity.unit), d = description searched as well. */
  var UNITS = [
    ["mg", "mg", "milligram"], ["g", "g", "gram"], ["kg", "kg", "kilogram"], ["ug", "µg", "microgram"],
    ["ng", "ng", "nanogram"], ["[lb_av]", "lb", "pound"], ["[oz_av]", "oz", "ounce"],
    ["mL", "mL", "milliliter"], ["L", "L", "liter"], ["dL", "dL", "deciliter"], ["uL", "µL", "microliter"],
    ["m", "m", "meter"], ["cm", "cm", "centimeter"], ["mm", "mm", "millimeter"], ["[in_i]", "in", "inch"],
    ["[ft_i]", "ft", "foot"], ["km", "km", "kilometer"],
    ["s", "s", "second"], ["min", "min", "minute"], ["h", "h", "hour"], ["d", "d", "day"],
    ["wk", "wk", "week"], ["mo", "mo", "month"], ["a", "a", "year"],
    ["Cel", "°C", "degree Celsius"], ["[degF]", "°F", "degree Fahrenheit"], ["K", "K", "kelvin"],
    ["mm[Hg]", "mmHg", "millimeter of mercury"], ["kPa", "kPa", "kilopascal"], ["cm[H2O]", "cmH2O", "centimeter of water"],
    ["/min", "/min", "per minute"], ["{beats}/min", "beats/min", "heart beats per minute"],
    ["{breaths}/min", "breaths/min", "breaths per minute"], ["/h", "/h", "per hour"], ["/d", "/d", "per day"],
    ["%", "%", "percent"], ["1", "1", "unity (no unit)"], ["{score}", "score", "score"],
    ["kg/m2", "kg/m2", "kilogram per square meter (BMI)"], ["m2", "m2", "square meter"],
    ["mg/dL", "mg/dL", "milligram per deciliter"], ["g/dL", "g/dL", "gram per deciliter"],
    ["g/L", "g/L", "gram per liter"], ["mg/L", "mg/L", "milligram per liter"], ["ug/L", "µg/L", "microgram per liter"],
    ["ng/mL", "ng/mL", "nanogram per milliliter"], ["pg/mL", "pg/mL", "picogram per milliliter"],
    ["mmol/L", "mmol/L", "millimole per liter"], ["umol/L", "µmol/L", "micromole per liter"],
    ["mol/L", "mol/L", "mole per liter"], ["meq/L", "mEq/L", "milliequivalent per liter"],
    ["U/L", "U/L", "unit per liter"], ["[IU]/L", "IU/L", "international unit per liter"], ["[IU]", "IU", "international unit"],
    ["U", "U", "unit"], ["10*3/uL", "10³/µL", "thousand per microliter"], ["10*6/uL", "10⁶/µL", "million per microliter"],
    ["10*9/L", "10⁹/L", "billion per liter"], ["10*12/L", "10¹²/L", "trillion per liter"],
    ["fL", "fL", "femtoliter"], ["pg", "pg", "picogram"], ["mL/min", "mL/min", "milliliter per minute"],
    ["mL/min/{1.73_m2}", "mL/min/1.73m2", "mL/min per 1.73 m2 (eGFR)"], ["L/min", "L/min", "liter per minute"],
    ["mg/kg", "mg/kg", "milligram per kilogram"], ["mg/d", "mg/d", "milligram per day"],
    ["kcal", "kcal", "kilocalorie"], ["kcal/d", "kcal/d", "kilocalorie per day"],
    ["{tbl}", "tablet", "tablet"], ["{capsule}", "capsule", "capsule"], ["{puff}", "puff", "puff"],
    ["mm/h", "mm/h", "millimeter per hour"], ["dB", "dB", "decibel"], ["[pH]", "pH", "pH"],
  ].map(function (u) { return { c: u[0], u: u[1], d: u[2] }; });

  /* ---- popup listbox ------------------------------------------------------ */

  var popupSeq = 0;
  var openPopup = null;

  function placement(rect, height) {
    var margin = 8, gap = 4;
    var vw = document.documentElement.clientWidth || window.innerWidth;
    var vh = window.innerHeight;
    var width = Math.max(0, Math.min(Math.max(rect.width, 220), vw - margin * 2));
    var below = Math.max(0, vh - rect.bottom - gap - margin);
    var above = Math.max(0, rect.top - gap - margin);
    var wanted = Math.min(height, 300);
    var up = wanted > below && (wanted <= above || above > below);
    var maxHeight = Math.min(300, up ? above : below);
    var actual = Math.min(wanted, maxHeight);
    return {
      left: Math.max(margin, Math.min(rect.left, vw - width - margin)),
      top: up ? rect.top - gap - actual : rect.bottom + gap,
      width: width,
      maxHeight: maxHeight,
    };
  }

  /* One listbox per field: owned by the field's container (so a modal
     dialog keeps focus and clicks inside), positioned fixed. */
  /* Commit on blur. Focus moving to another control (an Add button, the next
   * field) commits at once, inside the blur: that control's click handler
   * then sees the committed value, where a commit deferred to the next task
   * arrived after the editor's next mutation and was dropped (C9: a code
   * typed into a code field and an immediate Add lost the code). Without a
   * focus target (a click on the page, a popup option keeps focus) the
   * commit still waits a task, so choosing an option is not pre-empted. */
  function commitOnBlur(input, popup, commit) {
    // The editor's Add / Remove flush (editor-add.js) commits a typed value
    // synchronously before its own mutation; the blur that follows then has
    // nothing left to commit.
    input.addEventListener("fhir-input:flush", function () {
      popup.close();
      commit();
      input.dataset.flushed = "1";
    });
    input.addEventListener("blur", function (event) {
      if (input.dataset.flushed) { delete input.dataset.flushed; return; }
      var to = event.relatedTarget;
      if (to && to !== input && !(popup.list && popup.list.contains(to))) {
        popup.close();
        commit();
        return;
      }
      setTimeout(function () { if (document.activeElement !== input) { popup.close(); commit(); } }, 0);
    });
  }

  function Popup(input, opts) {
    this.input = input;
    this.opts = opts;
    this.items = [];
    this.active = -1;
    var list = document.createElement("div");
    list.className = "ds-combobox__listbox ds-fhir-input__listbox";
    list.id = (input.id || "fhir-input") + "-list-" + ++popupSeq;
    list.setAttribute("role", "listbox");
    if (opts.multi) list.setAttribute("aria-multiselectable", "true");
    list.hidden = true;
    input.setAttribute("role", "combobox");
    input.setAttribute("aria-autocomplete", "list");
    input.setAttribute("aria-expanded", "false");
    input.setAttribute("aria-controls", list.id);
    input.setAttribute("autocomplete", "off");
    (opts.owner || input.parentNode).appendChild(list);
    this.list = list;
    var self = this;
    list.addEventListener("mousedown", function (event) { event.preventDefault(); });
    list.addEventListener("click", function (event) {
      var option = event.target.closest("[role=option]");
      if (option && !option.hasAttribute("aria-disabled")) self.choose(Number(option.dataset.index));
    });
    this.reposition = function () { if (!self.list.hidden) self.position(); };
  }

  Popup.prototype.position = function () {
    var rect = this.input.getBoundingClientRect();
    // The field scrolled out of view: a list hanging from nothing is noise.
    if (rect.bottom < 0 || rect.top > window.innerHeight || (!rect.width && !rect.height)) {
      this.close();
      return;
    }
    var p = placement(rect, 0);
    this.list.style.width = p.width + "px";
    this.list.style.maxHeight = "300px";
    p = placement(rect, this.list.scrollHeight + 2);
    this.list.style.left = p.left + "px";
    this.list.style.top = p.top + "px";
    this.list.style.maxHeight = p.maxHeight + "px";
  };

  Popup.prototype.open = function () {
    if (openPopup && openPopup !== this) openPopup.close();
    openPopup = this;
    this.list.hidden = false;
    this.input.setAttribute("aria-expanded", "true");
    this.position();
    window.addEventListener("scroll", this.reposition, true);
    window.addEventListener("resize", this.reposition);
  };

  Popup.prototype.close = function () {
    if (this.list.hidden) return;
    this.list.hidden = true;
    this.input.setAttribute("aria-expanded", "false");
    this.input.removeAttribute("aria-activedescendant");
    window.removeEventListener("scroll", this.reposition, true);
    window.removeEventListener("resize", this.reposition);
    if (openPopup === this) openPopup = null;
    if (this.opts.onClose) this.opts.onClose();
  };

  Popup.prototype.isOpen = function () { return !this.list.hidden; };

  /* items: [{label, detail, selected, disabled}], note: footer text. */
  Popup.prototype.render = function (items, note) {
    this.items = items;
    this.list.textContent = "";
    var self = this;
    items.forEach(function (item, index) {
      var option = document.createElement("div");
      option.className = "ds-combobox__option ds-fhir-input__option";
      option.id = self.list.id + "-o" + index;
      option.setAttribute("role", "option");
      option.dataset.index = String(index);
      option.setAttribute("aria-selected", item.selected ? "true" : "false");
      if (item.disabled) option.setAttribute("aria-disabled", "true");
      if (self.opts.multi) {
        var box = document.createElement("span");
        box.className = "ds-fhir-input__check";
        box.setAttribute("aria-hidden", "true");
        option.appendChild(box);
      }
      var label = document.createElement("span");
      label.className = "ds-fhir-input__label";
      label.textContent = item.label;
      option.appendChild(label);
      if (item.title) option.title = item.title;
      if (item.detail) {
        var detail = document.createElement("span");
        detail.className = "ds-fhir-input__detail";
        detail.textContent = item.detail;
        option.appendChild(detail);
      }
      self.list.appendChild(option);
    });
    if (note) {
      var footer = document.createElement("div");
      footer.className = "ds-fhir-input__note";
      footer.setAttribute("role", "presentation");
      footer.textContent = note;
      this.list.appendChild(footer);
    }
    this.setActive(items.length ? Math.min(Math.max(this.active, 0), items.length - 1) : -1);
    if (this.isOpen()) this.position();
  };

  Popup.prototype.setActive = function (index) {
    var options = this.list.querySelectorAll("[role=option]");
    options.forEach(function (o) { o.classList.remove("ds-combobox__option--active"); });
    this.active = index;
    if (index < 0 || !options[index]) { this.input.removeAttribute("aria-activedescendant"); return; }
    options[index].classList.add("ds-combobox__option--active");
    this.input.setAttribute("aria-activedescendant", options[index].id);
    var o = options[index];
    if (o.offsetTop < this.list.scrollTop) this.list.scrollTop = o.offsetTop;
    else if (o.offsetTop + o.offsetHeight > this.list.scrollTop + this.list.clientHeight) {
      this.list.scrollTop = o.offsetTop + o.offsetHeight - this.list.clientHeight;
    }
  };

  Popup.prototype.choose = function (index) {
    var item = this.items[index];
    if (item && this.opts.onChoose) this.opts.onChoose(item, index);
  };

  /* Shared key handling. Returns true when the key was consumed. */
  Popup.prototype.key = function (event) {
    var n = this.items.length;
    switch (event.key) {
      case "ArrowDown":
        if (!this.isOpen()) { this.opts.onOpen(); return true; }
        if (n) this.setActive((this.active + 1) % n);
        return true;
      case "ArrowUp":
        if (!this.isOpen()) { this.opts.onOpen(); return true; }
        if (n) this.setActive((this.active - 1 + n) % n);
        return true;
      case "Home":
        if (this.isOpen() && n) { this.setActive(0); return true; }
        return false;
      case "End":
        if (this.isOpen() && n) { this.setActive(n - 1); return true; }
        return false;
      case "Enter":
        if (this.isOpen() && this.active >= 0) { this.choose(this.active); return true; }
        return false;
      case "Escape":
        if (this.isOpen()) { this.close(); return true; }
        return false;
      default:
        return false;
    }
  };

  document.addEventListener("mousedown", function (event) {
    if (!openPopup) return;
    if (openPopup.list.contains(event.target) || openPopup.input.contains(event.target)) return;
    var host = openPopup.opts.host;
    if (host && host.contains(event.target)) return;
    openPopup.close();
  });

  function debounce(fn, ms) {
    var timer = 0;
    return function () {
      var args = arguments, self = this;
      clearTimeout(timer);
      timer = setTimeout(function () { fn.apply(self, args); }, ms);
    };
  }

  function parseOptions(text) {
    try {
      return (JSON.parse(text || "[]") || []).map(function (o) {
        return { system: o.s || o.system || "", code: o.c || o.code || "", display: o.d || o.display || "" };
      });
    } catch (ignored) { return []; }
  }

  function matches(option, needle) {
    if (!needle) return true;
    needle = needle.toLowerCase();
    return option.code.toLowerCase().indexOf(needle) >= 0 ||
      option.display.toLowerCase().indexOf(needle) >= 0;
  }

  /* Codes for `needle`: the embedded options filtered here, else the
     terminology service (`$expand?filter=`), else nothing. */
  function lookup(embedded, vsUrl, needle) {
    if (embedded.length) {
      var hits = embedded.filter(function (o) { return matches(o, needle); });
      return Promise.resolve({ codes: hits.slice(0, 100), total: hits.length, unavailable: false });
    }
    if (!vsUrl) return Promise.resolve({ codes: [], total: 0, unavailable: true });
    return expand(vsUrl, needle, 50);
  }

  function codeLabel(o) { return o.display || o.code; }
  /* The code under its display; the system (usually one per value set,
     and long) is the option's tooltip rather than another wrapped line. */
  function codeDetail(o) {
    return o.display ? o.code : "";
  }

  /* ---- code combobox ------------------------------------------------------ */

  function enhanceCode(input) {
    var embedded = parseOptions(input.dataset.options);
    var vsUrl = input.dataset.vsUrl || "";
    var closed = input.dataset.strength === "required";
    var current = { system: input.dataset.system || "", code: input.dataset.code || "", display: input.dataset.display || "" };
    var shown = input.value;
    var seq = 0;
    var results = [];
    var popup = new Popup(input, {
      onOpen: function () { refresh(""); },
      onChoose: function (item) {
        if (item.free) {
          popup.close();
          commitFree();
          return;
        }
        pick(item.option);
      },
    });

    function pick(option) {
      current = option;
      input.value = codeLabel(option);
      shown = input.value;
      input.dataset.system = option.system;
      input.dataset.code = option.code;
      input.dataset.display = option.display;
      input.dataset.listed = "true";
      check(input);
      popup.close();
      emit(input, "fhir-input:select", { system: option.system, code: option.code, display: option.display });
    }

    // The editor reports a commit that did not land (a failed set): the
    // shown value is no longer the committed one, so the next commit (a
    // retry) sends it again.
    input.addEventListener("fhir-input:uncommitted", function () { shown = ""; });
    function commitFree() {
      var text = input.value.trim();
      if (text === shown.trim()) return;
      if (!text) {
        current = { system: "", code: "", display: "" };
        shown = "";
        emit(input, "fhir-input:clear", {});
        return;
      }
      // A typed code or display that is in the list is a pick, not free text.
      var exact = results.concat(embedded).filter(function (o) {
        return o.code === text || o.display.toLowerCase() === text.toLowerCase();
      })[0];
      if (exact) { pick(exact); return; }
      if (closed && (embedded.length || results.length)) {
        input.dataset.listed = "false";
        check(input);
        return;
      }
      shown = text;
      emit(input, "fhir-input:free", { text: text });
    }

    function refresh(needle) {
      var mine = ++seq;
      if (!embedded.length && vsUrl) popup.render([], msg("searching"));
      popup.open();
      lookup(embedded, vsUrl, needle).then(function (found) {
        if (mine !== seq) return;
        results = found.codes;
        var items = found.codes.map(function (o) {
          return {
            label: codeLabel(o),
            detail: codeDetail(o),
            title: o.system,
            selected: o.code === current.code && (!current.system || o.system === current.system),
            option: o,
          };
        });
        var typed = input.value.trim();
        if (!closed && typed && typed !== shown && !found.codes.some(function (o) { return o.code === typed; })) {
          items.push({ label: msg("useTyped", { text: typed }), free: true });
        }
        var note = "";
        if (found.unavailable) note = needle ? msg("unavailable") : msg("typeToSearch");
        else if (!items.length) note = msg("noMatches");
        else if (found.total > found.codes.length) note = msg("tooMany", { shown: found.codes.length, total: found.total });
        popup.render(items, note);
      });
    }

    var search = debounce(function () { refresh(input.value === shown ? "" : input.value.trim()); }, 250);
    input.addEventListener("input", function () { input.dataset.listed = ""; delete input.dataset.listed; search(); });
    input.addEventListener("keydown", function (event) {
      if (popup.key(event)) { event.preventDefault(); event.stopPropagation(); return; }
      if (event.key === "Enter") { event.preventDefault(); commitFree(); }
    });
    input.addEventListener("click", function () { if (!popup.isOpen()) refresh(""); });
    commitOnBlur(input, popup, commitFree);
    return popup;
  }

  /* ---- unit combobox ------------------------------------------------------ */

  function enhanceUnit(input) {
    var shown = input.value;
    var popup = new Popup(input, {
      onOpen: function () { refresh(""); },
      onChoose: function (item) {
        input.value = item.unit.u;
        shown = input.value;
        popup.close();
        emit(input, "fhir-input:select", { system: "http://unitsofmeasure.org", code: item.unit.c, display: item.unit.u });
      },
    });
    function refresh(needle) {
      needle = (needle || "").toLowerCase();
      var hits = UNITS.filter(function (u) {
        return !needle || u.c.toLowerCase().indexOf(needle) >= 0 || u.u.toLowerCase().indexOf(needle) >= 0 ||
          u.d.toLowerCase().indexOf(needle) >= 0;
      });
      popup.open();
      popup.render(hits.slice(0, 60).map(function (u) {
        return { label: u.u, detail: u.d + " (" + u.c + ")", selected: u.u === input.value, unit: u };
      }), hits.length ? "" : msg("noMatches"));
    }
    function commit() {
      var text = input.value.trim();
      if (text === shown.trim()) return;
      shown = text;
      if (!text) { emit(input, "fhir-input:clear", {}); return; }
      var known = UNITS.filter(function (u) { return u.c === text || u.u === text; })[0];
      if (known) emit(input, "fhir-input:select", { system: "http://unitsofmeasure.org", code: known.c, display: known.u });
      else emit(input, "fhir-input:free", { text: text });
    }
    var search = debounce(function () { refresh(input.value.trim()); }, 120);
    input.addEventListener("input", search);
    input.addEventListener("keydown", function (event) {
      if (popup.key(event)) { event.preventDefault(); event.stopPropagation(); return; }
      if (event.key === "Enter") { event.preventDefault(); commit(); }
    });
    input.addEventListener("click", function () { if (!popup.isOpen()) refresh(""); });
    commitOnBlur(input, popup, commit);
    return popup;
  }

  /* ---- reference picker ---------------------------------------------------- */

  function enhanceReference(input) {
    var targets = (input.dataset.targets || "").split(",").map(function (t) { return t.trim(); }).filter(Boolean);
    var mode = input.dataset.mode || "reference";
    var shown = input.value;
    var seq = 0;
    var popup = new Popup(input, {
      onOpen: function () { refresh(""); },
      onChoose: function (item) {
        popup.close();
        if (item.free) { commit(true); return; }
        var r = item.resource;
        input.value = mode === "canonical" ? r.url : r.reference;
        shown = input.value;
        check(input);
        emit(input, "fhir-input:select", {
          reference: r.reference, display: r.display, type: r.type, id: r.id,
          url: r.url, version: r.version,
        });
      },
    });
    function refresh(query) {
      var mine = ++seq;
      popup.open();
      popup.render([], msg("searching"));
      searchResources(targets, query, mode).then(function (found) {
        if (mine !== seq) return;
        if (mode === "canonical") found = found.filter(function (r) { return r.url; });
        var items = found.map(function (r) {
          return {
            label: (mode === "canonical" ? (r.display || r.url) : (r.display || r.reference)),
            detail: mode === "canonical" ? r.url + (r.version ? "|" + r.version : "") : r.reference,
            selected: input.value === (mode === "canonical" ? r.url : r.reference),
            resource: r,
          };
        });
        var typed = input.value.trim();
        if (typed && typed !== shown && !validate(mode === "canonical" ? "canonical" : "reference", typed)) {
          items.push({ label: msg("useTyped", { text: typed }), free: true });
        }
        popup.render(items, items.length ? "" : msg("noMatches"));
      });
    }
    /* Search text is not a reference, so the format is judged only when
       the field is committed (Enter, leaving it), never while typing. */
    var kind = mode === "canonical" ? "canonical" : "reference";
    function mark(problem) {
      var slot = messageSlot(input);
      if (problem) input.setAttribute("aria-invalid", "true");
      else input.removeAttribute("aria-invalid");
      if (slot) { slot.textContent = problem || ""; slot.hidden = !problem; }
    }
    function commit(force) {
      var text = input.value.trim();
      if (!force && text === shown.trim()) return;
      if (!text) { shown = text; mark(null); emit(input, "fhir-input:clear", {}); return; }
      var problem = validate(kind, text);
      mark(problem);
      if (problem) return;
      shown = text;
      emit(input, "fhir-input:free", { text: text });
    }
    input.addEventListener("input", function () { mark(null); });
    var search = debounce(function () { refresh(input.value.trim() === shown.trim() ? "" : input.value.trim()); }, 300);
    input.addEventListener("input", search);
    input.addEventListener("keydown", function (event) {
      if (popup.key(event)) { event.preventDefault(); event.stopPropagation(); return; }
      if (event.key === "Enter") { event.preventDefault(); popup.close(); commit(false); }
    });
    input.addEventListener("click", function () { if (!popup.isOpen()) refresh(""); });
    commitOnBlur(input, popup, function () { commit(false); });
    return popup;
  }

  /* ---- multi-select ------------------------------------------------------- */

  function enhanceMulti(box) {
    var search = box.querySelector("input[data-fhir-multi-search]");
    var chipsHost = box.querySelector("[data-fhir-chips]");
    if (!search || !chipsHost) return null;
    var embedded = parseOptions(box.dataset.options);
    var vsUrl = box.dataset.vsUrl || "";
    var max = parseInt(box.dataset.max || "0", 10) || 0;
    var closed = box.dataset.strength === "required";
    var status = box.querySelector("[data-fhir-multi-status]");
    var dirty = false;
    var seq = 0;
    var results = [];

    /* The working selection, in order: existing chips are {index, system,
       code, label}; new picks are {system, code, display, label}. */
    var selection = Array.prototype.map.call(box.querySelectorAll("[data-fhir-chip]"), function (chip) {
      return {
        index: Number(chip.dataset.index),
        system: chip.dataset.system || "",
        code: chip.dataset.code || "",
        label: chip.dataset.label || chip.textContent.trim(),
      };
    });

    function key(o) { return (o.system || "") + "|" + o.code; }
    function selectedIndex(o) {
      for (var i = 0; i < selection.length; i++) {
        var s = selection[i];
        if (s.code === o.code && (!s.system || !o.system || s.system === o.system)) return i;
      }
      return -1;
    }

    function say(text) { if (status) status.textContent = text; }

    function renderChips() {
      chipsHost.textContent = "";
      selection.forEach(function (item, position) {
        var chip = document.createElement("span");
        chip.className = "ds-chip ds-fhir-chip";
        chip.setAttribute("data-fhir-chip", "");
        if (item.index !== undefined) chip.dataset.index = String(item.index);
        chip.dataset.system = item.system || "";
        chip.dataset.code = item.code || "";
        chip.dataset.label = item.label;
        var text = document.createElement("span");
        text.className = "ds-fhir-chip__label";
        text.textContent = item.label;
        chip.title = item.code ? item.code + (item.system ? " · " + item.system : "") : item.label;
        var remove = document.createElement("button");
        remove.type = "button";
        remove.className = "ds-fhir-chip__remove";
        remove.setAttribute("data-fhir-chip-remove", "");
        remove.dataset.position = String(position);
        remove.setAttribute("aria-label", msg("removeChip", { label: item.label }));
        remove.textContent = "×";
        chip.appendChild(text);
        chip.appendChild(remove);
        chipsHost.appendChild(chip);
      });
    }

    function commit() {
      if (!dirty) return;
      dirty = false;
      emit(box, "fhir-input:multi", {
        items: selection.map(function (s) {
          return s.index !== undefined ? { index: s.index } : { system: s.system, code: s.code, display: s.display || "" };
        }),
      });
    }

    var popup = new Popup(search, {
      multi: true,
      owner: box,
      host: box,
      onOpen: function () { refresh(""); },
      onClose: commit,
      onChoose: function (item) {
        if (item.free) {
          toggle({ system: "", code: search.value.trim(), display: "" });
          search.value = "";
          refresh("");
          return;
        }
        toggle(item.option);
        refresh(search.value.trim());
      },
    });

    function toggle(option) {
      var at = selectedIndex(option);
      if (at >= 0) {
        selection.splice(at, 1);
      } else {
        if (max && selection.length >= max) { say(msg("maxItems", { max: max })); return; }
        selection.push({ system: option.system, code: option.code, display: option.display, label: codeLabel(option) });
      }
      say("");
      dirty = true;
      renderChips();
    }

    function refresh(needle) {
      var mine = ++seq;
      if (!embedded.length && vsUrl) popup.render([], msg("searching"));
      popup.open();
      lookup(embedded, vsUrl, needle).then(function (found) {
        if (mine !== seq) return;
        results = found.codes;
        var full = max && selection.length >= max;
        var items = found.codes.map(function (o) {
          var on = selectedIndex(o) >= 0;
          return { label: codeLabel(o), detail: codeDetail(o), title: o.system, selected: on, disabled: full && !on, option: o };
        });
        var typed = search.value.trim();
        if (!closed && typed && !found.codes.some(function (o) { return o.code === typed; })) {
          items.push({ label: msg("useTyped", { text: typed }), free: true, disabled: !!full });
        }
        var note = "";
        if (found.unavailable) note = needle ? msg("unavailable") : msg("typeToSearch");
        else if (!items.length) note = msg("noMatches");
        else if (found.total > found.codes.length) note = msg("tooMany", { shown: found.codes.length, total: found.total });
        popup.render(items, note);
      });
    }

    chipsHost.addEventListener("click", function (event) {
      var remove = event.target.closest("[data-fhir-chip-remove]");
      if (!remove) return;
      selection.splice(Number(remove.dataset.position), 1);
      dirty = true;
      renderChips();
      if (popup.isOpen()) refresh(search.value.trim());
      else commit();
      search.focus();
    });

    var find = debounce(function () { refresh(search.value.trim()); }, 250);
    search.addEventListener("input", find);
    search.addEventListener("keydown", function (event) {
      if (popup.key(event)) { event.preventDefault(); event.stopPropagation(); return; }
      if (event.key === "Backspace" && !search.value && selection.length) {
        selection.pop();
        dirty = true;
        renderChips();
        if (popup.isOpen()) refresh("");
      }
      if (event.key === "Tab") popup.close();
    });
    search.addEventListener("click", function () { if (!popup.isOpen()) refresh(""); });
    search.addEventListener("blur", function () {
      setTimeout(function () {
        if (!box.contains(document.activeElement)) popup.close();
      }, 0);
    });
    return popup;
  }

  /* ---- date / time picker ------------------------------------------------- */

  function pad(n) { return (n < 10 ? "0" : "") + n; }

  function localOffset() {
    var minutes = -new Date().getTimezoneOffset();
    var sign = minutes < 0 ? "-" : "+";
    minutes = Math.abs(minutes);
    return sign + pad(Math.floor(minutes / 60)) + ":" + pad(minutes % 60);
  }

  function enhanceDate(wrap) {
    var text = wrap.querySelector("[data-fhir-date-text]");
    var picker = wrap.querySelector("details.ds-fhir-date__picker");
    if (!text || !picker) return null;
    var kind = wrap.dataset.kind || "date";
    var native = picker.querySelector("[data-fhir-date-native]");
    var zone = picker.querySelector("[data-fhir-date-zone]");
    var precision = picker.querySelector("[data-fhir-date-precision]");
    var apply = picker.querySelector("[data-fhir-date-apply]");
    if (zone && !zone.value) zone.value = localOffset();

    /* Seed the native controls from the text box when the panel opens. */
    picker.addEventListener("toggle", function () {
      if (!picker.open || !native) return;
      var v = text.value;
      var m;
      if (kind === "time") {
        native.value = /^\d{2}:\d{2}/.test(v) ? v.slice(0, 8) : "";
      } else if (kind === "date") {
        native.value = /^\d{4}-\d{2}-\d{2}$/.test(v) ? v : "";
        if (precision) precision.value = v.length === 4 ? "year" : v.length === 7 ? "month" : "day";
      } else if ((m = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2}(:\d{2})?)(\.\d+)?(Z|[+-]\d{2}:\d{2})?$/.exec(v))) {
        native.value = m[1] + "T" + m[2];
        if (zone && m[5]) zone.value = m[5] === "Z" ? "+00:00" : m[5];
      }
      native.focus();
    });

    function compose() {
      var v = native ? native.value : "";
      if (!v) return "";
      if (kind === "time") return v.length === 5 ? v + ":00" : v;
      if (kind === "date") {
        var p = precision ? precision.value : "day";
        return p === "year" ? v.slice(0, 4) : p === "month" ? v.slice(0, 7) : v;
      }
      var t = v.length === 16 ? v + ":00" : v;
      var z = zone ? zone.value : localOffset();
      if (kind === "instant" && !/\.\d+$/.test(t)) t += ".000";
      return t + (z === "+00:00" ? "Z" : z);
    }

    function write() {
      var value = compose();
      if (!value) return;
      text.value = value;
      check(text);
      picker.open = false;
      text.focus();
      emit(text, "fhir-input:commit", { value: value });
    }
    if (apply) apply.addEventListener("click", write);
    if (native) native.addEventListener("keydown", function (event) {
      if (event.key === "Enter") { event.preventDefault(); write(); }
    });
    return null;
  }

  /* ---- install ------------------------------------------------------------ */

  var mounted = new WeakMap();

  function enhance(el) {
    if (mounted.has(el)) return;
    var kind = el.dataset.fhirInput;
    var popup = null;
    if (kind === "code") popup = enhanceCode(el);
    else if (kind === "unit") popup = enhanceUnit(el);
    else if (kind === "reference") popup = enhanceReference(el);
    else if (kind === "multi") popup = enhanceMulti(el);
    else if (kind === "date") popup = enhanceDate(el);
    mounted.set(el, popup || true);
    el.setAttribute("data-fhir-ready", "true");
  }

  function install(scope) {
    scope = scope || document;
    if (scope.matches && scope.matches("[data-fhir-input]")) enhance(scope);
    scope.querySelectorAll("[data-fhir-input]").forEach(enhance);
  }

  function destroy(scope) {
    if (openPopup && (!scope || scope.contains(openPopup.input))) openPopup.close();
  }

  document.addEventListener("htmx:afterSwap", function (event) { install(event.target); });
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", function () { install(document); });
  } else {
    install(document);
  }

  window.HfsFhirInputs = {
    install: install,
    destroy: destroy,
    expand: expand,
    searchResources: searchResources,
    units: UNITS,
    validate: validate,
    check: check,
    invalidFields: invalidFields,
  };
})();
