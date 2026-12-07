const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

// ds.js marks empty cells of a stacked (phone) table with data-ds-empty, so
// their label is not printed over nothing (DESIGN.md § 4a). The selector once
// still named the retired .data-table--stack, and no cell was ever marked
// (C9): the double answers only the current ds-table--stack selector.

function cell(text, control) {
  return {
    textContent: text,
    attributes: {},
    querySelector() { return control ? {} : null; },
    setAttribute(name, value) { this.attributes[name] = value; },
    removeAttribute(name) { delete this.attributes[name]; },
  };
}

test("empty cells of a stacked table are marked, filled ones are not", () => {
  const empty = cell("   ");
  const filled = cell("Patient/123");
  const withButton = cell("", true);
  const document = {
    readyState: "complete",
    querySelectorAll(selector) {
      return selector === "table.ds-table--stack td[data-label]" ? [empty, filled, withButton] : [];
    },
    addEventListener() {},
  };
  const window = { location: { hash: "" }, addEventListener() {} };
  const source = fs.readFileSync(path.resolve(__dirname, "../../assets/ds.js"), "utf8");
  vm.runInContext(source, vm.createContext({ document, window }), { filename: "ds.js" });

  assert.equal(empty.attributes["data-ds-empty"], "");
  assert.equal("data-ds-empty" in filled.attributes, false);
  assert.equal("data-ds-empty" in withButton.attributes, false);
});
