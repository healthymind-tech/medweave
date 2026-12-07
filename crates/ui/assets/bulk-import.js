/* Page script for /ui/bulk-import/{id} (#1240): opt the detail page's Edit
   dialog — which edits a stored submission — into the shared unsaved-changes
   tracker, cued next to its own Cancel/Save row. `ds.js` (ds::dialog) asks
   before Cancel, Escape or an outside click discards a dirty dialog; nothing
   more is needed here. The New Submission dialog on /ui/bulk-import is a
   one-shot submit form, not a saved document, so it is deliberately left
   untracked. The dialogs stay fully usable without this script. */
(function () {
  "use strict";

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

  onPage("bulk-import-edit", "dialog.ds-dialog form[action$='/edit']", function (form) {
    if (!window.HfsUnsaved) return;
    window.HfsUnsaved.track({ root: form, cue: form.querySelector(".ds-addbox__actions") });
  });
})();
