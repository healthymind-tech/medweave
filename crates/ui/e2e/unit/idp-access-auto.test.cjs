const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

// "Automatic" in the authorization-server user's add-resource picker
// (idp-access.js, C9): a single pick of the user's own type on an endpoint
// where they have no identity yet becomes their identity (fhirUser).
function load() {
  const document = {
    readyState: "complete",
    querySelector() { return null; },
    querySelectorAll() { return []; },
    addEventListener() {},
  };
  const window = {};
  const context = vm.createContext({ window, document });
  const source = fs.readFileSync(path.resolve(__dirname, "../../assets/idp-access.js"), "utf8");
  vm.runInContext(source, context, { filename: "idp-access.js" });
  return window.HfsAccess.autoKind;
}

test("a patient's own record becomes their identity", () => {
  const autoKind = load();
  assert.equal(autoKind("Patient/1", "default", 1, "Patient", ""), "fhirUser");
});

test("a practitioner's Practitioner or PractitionerRole becomes their identity", () => {
  const autoKind = load();
  assert.equal(autoKind("Practitioner/9", "ep", 1, "Practitioner PractitionerRole", ""), "fhirUser");
  assert.equal(autoKind("PractitionerRole/9", "ep", 1, "Practitioner PractitionerRole", ""), "fhirUser");
  // A practitioner's Patient pick is a patient they may open.
  assert.equal(autoKind("Patient/2", "ep", 1, "Practitioner PractitionerRole", ""), "patient");
});

test("an identity already on that endpoint, several picks or staff keep the old rule", () => {
  const autoKind = load();
  assert.equal(autoKind("Patient/1", "default", 1, "Patient", "default"), "patient");
  assert.equal(autoKind("Patient/1", "other", 1, "Patient", "default"), "fhirUser");
  assert.equal(autoKind("Patient/1", "default", 2, "Patient", ""), "patient");
  assert.equal(autoKind("Patient/1", "default", 1, "", ""), "patient");
  assert.equal(autoKind("Organization/1", "default", 1, "", ""), "link");
});
