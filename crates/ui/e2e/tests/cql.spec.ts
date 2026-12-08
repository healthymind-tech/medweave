import { readFileSync } from "node:fs";
import { dsSelect, dsSelectTrigger } from "../pages/ds-select";
import { join } from "node:path";
import { test, expect } from "../pages/fixtures";
import { createResource, deleteResources } from "../pages/api";
import AxeBuilder from "@axe-core/playwright";
import { axeSummary } from "../pages/axe";

// The CQL logic console: a Library published with CQL and ELM (the EXM124
// fixture, the same one the Rust unit tests read) and a Measure that uses it.
// Drives the content map, the Library page's define graph, the logic tree
// and the source highlight, and the Measure → define jump.
const FIXTURES = join(__dirname, "..", "..", "tests", "fixtures", "cql");
const b64 = (file: string) => readFileSync(join(FIXTURES, file)).toString("base64");

const RUN = `e2e${Date.now()}`;
const LIB_URL = `http://example.test/${RUN}/Library/EXM124`;

let libraryId = "";
let measureId = "";

test.beforeAll(async ({ request }) => {
  libraryId = await createResource(request, "Library", {
    url: LIB_URL,
    name: `EXM124${RUN}`,
    version: "9.0.000",
    status: "active",
    type: { coding: [{ system: "http://terminology.hl7.org/CodeSystem/library-type", code: "logic-library" }] },
    content: [
      { contentType: "text/cql", data: b64("exm124.cql") },
      { contentType: "application/elm+json", data: b64("exm124.elm.json") },
    ],
  });
  const measure = JSON.parse(readFileSync(join(FIXTURES, "measure-exm124.json"), "utf8"));
  delete measure.id;
  measure.url = `http://example.test/${RUN}/Measure/EXM124`;
  measure.name = `Measure${RUN}`;
  measure.library = [LIB_URL];
  measureId = await createResource(request, "Measure", measure);
});

test.afterAll(async ({ request }) => {
  await deleteResources(request, "Measure", [measureId]);
  await deleteResources(request, "Library", [libraryId]);
});

test("the content map lists the artifacts and draws their relationship", async ({ page }) => {
  await page.goto(`/ui/cql?q=${RUN}`);
  await expect(page.locator("h1.ds-page-head__title")).toHaveText(/CQL/);
  const table = page.locator(".ds-table");
  await expect(table.getByRole("link", { name: `EXM124${RUN}` })).toBeVisible();
  await expect(table.getByRole("link", { name: `Measure${RUN}` })).toBeVisible();
  // Measure → Library edge in the SVG graph.
  await expect(page.locator("#cql-map-graph .ds-cql-node")).toHaveCount(2);
  await expect(page.locator("#cql-map-graph .ds-cql-edge")).toHaveCount(1);
});

test("the library page draws the define graph and the logic tree", async ({ page }) => {
  await page.goto(`/ui/cql/library/${libraryId}`);
  await expect(page.locator("#cql-source .ds-cql-k").first()).toBeVisible();
  const graph = page.locator("#cql-define-graph");
  await expect(graph.locator(".ds-cql-node--define").first()).toBeVisible();
  await expect(graph.locator(".ds-cql-node--retrieve").first()).toBeVisible();
  await dsSelect(page.locator("#cql-define-select"), { label: "Initial Population" });
  const tree = page.locator("#cql-tree");
  await expect(tree.locator(".ds-cql-group--and").first()).toBeVisible();
  await expect(tree).toContainText("Patient.gender = 'female'");
  await expect(page.locator("#L45")).toHaveClass(/is-hl/);
  // A reference in the tree jumps to that define.
  await tree.getByRole("button", { name: /AdultOutpatientEncounters/ }).first().click();
  await expect(page.locator("#cql-node-details")).toBeVisible();
});

test("a measure population links to its define", async ({ page }) => {
  await page.goto(`/ui/cql/measure/${measureId}`);
  // The scoring is one of the measure's summary facts (detail page template).
  await expect(page.locator(".ds-detail__field").filter({ hasText: "Proportion" }).first()).toBeVisible();
  await page.getByRole("link", { name: "Numerator" }).first().click();
  await expect(page).toHaveURL(/define=Numerator/);
  await expect(page.locator("#cql-logic-title")).toHaveText("Numerator");
  await expect(page.locator("#cql-tree .ds-cql-group--or").first()).toBeVisible();
});

// The populated pages are not on the shared route list (they need seeded
// artifacts), so they get their own WCAG 2.2 AA scan, in both themes, with
// the graph drawn and a define's tree open.
for (const theme of ["light", "dark"] as const) {
  test(`the CQL pages are free of WCAG 2.2 AA violations — ${theme}`, async ({ page, chrome }) => {
    test.setTimeout(120_000);
    await chrome.seedTheme(theme);
    const pages = [
      `/ui/cql?q=${RUN}`,
      `/ui/cql/library/${libraryId}?define=${encodeURIComponent("Initial Population")}`,
      `/ui/cql/measure/${measureId}`,
    ];
    for (const path of pages) {
      await page.goto(path, { waitUntil: "networkidle" });
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
      if (path.includes("/library/")) await expect(page.locator("#cql-tree .ds-cql-group").first()).toBeVisible();
      const { violations } = await new AxeBuilder({ page })
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(violations, `${path}:\n${axeSummary(violations)}`).toEqual([]);
    }
  });
}
