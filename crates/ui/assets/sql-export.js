/* Progressive enhancement for the Active SQL Exports job cards (#833 ticket
   03): "Copy job id" in each card's overflow menu. Every other action
   (Cancel/Retry/Run again/Remove from list) is a plain form and needs no
   script. This button itself is server-rendered `hidden` (and, on an
   in-progress card whose overflow would otherwise hold nothing else, its
   whole `<details class="menu">` starts `hidden` too) so a browser without
   the Clipboard API — or without JavaScript at all — never shows a control
   that cannot work. */
(function () {
  "use strict";

  function supportsClipboard() {
    return Boolean(window.navigator && navigator.clipboard && navigator.clipboard.writeText);
  }

  /* Reveals every Copy job id button under `root`, and the `<details>` menu
     wrapping it if that menu itself started hidden (the in-progress case,
     where Copy job id is the overflow's only item). */
  function reveal(root) {
    if (!supportsClipboard()) return;
    root.querySelectorAll("[data-copy-job-id]").forEach(function (button) {
      var details = button.closest("details.menu");
      if (details && details.hidden) details.hidden = false;
      button.hidden = false;
    });
  }

  function showCopied(button) {
    if (button.copyResetTimer) window.clearTimeout(button.copyResetTimer);
    var copiedLabel = button.dataset.copiedLabel;
    if (copiedLabel) button.textContent = copiedLabel;
    button.copyResetTimer = window.setTimeout(function () {
      var label = button.dataset.copyLabel;
      if (label) button.textContent = label;
      button.copyResetTimer = null;
    }, 2000);
  }

  document.addEventListener("click", function (event) {
    var button = event.target.closest("[data-copy-job-id]");
    if (!button || !supportsClipboard()) return;
    navigator.clipboard
      .writeText(button.dataset.copyJobId || "")
      .then(function () {
        showCopied(button);
      })
      .catch(function () {
        // Nothing to recover into: the button's label is left as-is, so a
        // denied clipboard permission is silent rather than misleadingly
        // claiming success.
      });
  });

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

  // Every job row — on load, after an in-place navigation, and each row a
  // poll swaps in (outerHTML) — gets its Copy button revealed.
  onPage("sql-export-job", ".ds-job-card, [data-copy-job-id]", function (el) {
    if (el.matches("[data-copy-job-id]")) reveal(el.parentNode || el);
    else reveal(el);
  });
})();
