/*
 * Details JSON editor mount for SQL Queries / SQL Views (#840).
 *
 * Progressive enhancement over the plain `<textarea class="ds-json-editor"
 * name="json" form="lib-editor-form">` in the Details JSON card on
 * `/ui/sql/queries` and `/ui/sql/views` (both served by `sql-library.html`):
 * if the vendored CodeMirror 6 bundle (`/ui/assets/vendor/codemirror.bundle.js`,
 * global `window.HfsCodeMirror`) and the shared mount helper (`code-editor.js`,
 * global `window.HfsCodeEditor`) both loaded and that textarea exists, this
 * mounts a CodeMirror 6 editor with JSON syntax highlighting on top of it —
 * the shared preset `code-editor.js` exposes (`jsonHighlight()`), the same
 * one `vd-editor.js` uses for its own outer JSON grammar.
 *
 * The wrapper/sync/back-out plumbing (textarea as source of truth, Tab not
 * captured, aria-label, silent degradation without the bundle or on any
 * construction error) belongs to `code-editor.js`; driving the guided-form
 * card beside the editor — the JSON<->form sync, the validity chip, and the
 * row<->editor cross-highlight — belongs to the shared host `editor-pair.js`
 * (#840, the same one View Definitions uses). This file only owns the
 * mount call and the two `fields` that tell the shared guided-form loop
 * (`editor-form.js`) which document it is editing: `hidden: "content"` (the
 * SQL card below owns that attachment, never the Details panel) and
 * `legend: "sql-library"` (the two-line "checked as you type"/"checked on
 * save" legend `crate::render_lib_details_pane` already built the page's
 * own first paint with — see `editor::Legend`).
 *
 * The SQL pane on the same page (`#lib-editor-form textarea[name='sql']`,
 * `sql-editor.js`) is kept in sync with this Details JSON's own
 * `application/sql` attachment by `sql-library-sync.js` (#1233).
 *
 * `EditorPair.mount`'s own return value — `{formApi, host}` — is kept and
 * exposed as `window.HfsSqlLibraryDetails` (#841), the one point a page
 * script reaches the Details pairing through: `host.setDoc(text)` applies a
 * document-mutation endpoint's `data-document` response as one undoable
 * transaction (Ctrl+Z restores the pre-mutation text) that also refreshes
 * the guided form and, via the textarea's own `input` event, re-fires the
 * live run — see `sql-library-panels.js`. `undefined` when `EditorPair.mount`
 * itself did nothing (no bundle, no `editor-pair.js`, no textarea).
 *
 * Without the bundle, without the helper, without the textarea, without
 * `editor-pair.js`, without JS, or if anything below throws, this file does
 * nothing (or — no CodeMirror, but `editor-pair.js` present — hands it the
 * plain textarea to drive instead, exactly like `vd-editor.js` does for its
 * own editor).
 */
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

  onPage("sql-library-details", 'textarea[name="json"][form="lib-editor-form"]', function (textarea) {
    var CodeEditor = window.HfsCodeEditor;
    var CM = window.HfsCodeMirror;
    var EditorPair = window.HfsEditorPair;
    if (!EditorPair) return null;

    var grid = document.getElementById("lib-details-grid");
    var view = null;

    if (CodeEditor && CM) {
      // No `wrapperClass` — sizing comes from the shared `.ds-editor__doc
      // .cm-editor` rule; `id` alone gives tests a stable hook.
      view = CodeEditor.mount(textarea, {
        language: CM.json(),
        highlight: CM.syntaxHighlighting(CodeEditor.jsonHighlight()),
        fold: true,
        format: "json",
        id: "lib-details-editor",
      });
    }

    // Missing `grid` or a missing `editor-form.js` load leaves the editor
    // above exactly as it is — `EditorPair.mount` guards both itself.
    var api = EditorPair.mount({
      textarea: textarea,
      view: view,
      grid: grid,
      fields: { hidden: "content", legend: "sql-library" },
    });
    window.HfsSqlLibraryDetails = api;
    return function () {
      if (window.HfsSqlLibraryDetails === api) window.HfsSqlLibraryDetails = null;
      if (view && typeof view.destroy === "function") view.destroy();
    };
  });
})();
