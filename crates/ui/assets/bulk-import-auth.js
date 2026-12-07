/* Bulk Import dialogs (/ui/bulk-import and /ui/bulk-import/{id}): the auth
   fieldset shared by New Submission and Edit Submission. */
(function () {
  "use strict";

  /* The auth fieldset of the New / Edit Submission dialogs (G3-20): Client
     ID, Token URL, the JWKS note and Test authentication only apply to
     backend-services authentication, so they fold away while "None" is
     chosen. Without this script every field stays visible. */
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

  onPage("bulk-import-auth", "[data-auth-fieldset]", function (fieldset) {
    var backend = fieldset.querySelector("[data-auth-backend]");
    if (!backend) return;
    function sync() {
      var chosen = fieldset.querySelector('input[name="auth"]:checked');
      backend.hidden = !chosen || chosen.value !== "backend-services";
    }
    fieldset.addEventListener("change", sync);
    sync();
  });

})();
