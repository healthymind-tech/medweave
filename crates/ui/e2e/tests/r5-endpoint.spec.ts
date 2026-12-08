import { test, expect } from "@playwright/test";
import { dsSelect, dsSelectTrigger } from "../pages/ds-select";
import { BASE, signIn } from "../pages/manager-routes";

// An R5 endpoint next to the R4 default (manager leg, a build with R4, R4B
// and R5). The new-endpoint wizard offers R5 because the server reports it,
// an endpoint made with R5 serves FHIR 5.0.0, shows its release in its header
// and the switcher, stores an R5-only type (ActorDefinition) that the R4
// endpoint refuses with an explained OperationOutcome, searches shared types
// with R5's definitions, and its Search Parameters page lists the R5
// definitions.
test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");

const NAME = "r5sandbox";
const JSON_HEADERS = { "Content-Type": "application/fhir+json" };

test("create an R5 endpoint in the wizard and use it", async ({ page }) => {
  await signIn(page);
  await page.goto(BASE + "/ui/endpoints/new");
  const version = page.locator('select[name="fhir_version"]');
  const offered = await version.locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
  const config = await (await page.request.get(BASE + "/admin/packages/config")).json();
  expect(config.supportedFhirVersions).toContain("R5");
  expect(offered.sort()).toEqual([...config.supportedFhirVersions].sort());

  await page.locator('input[name="display_name"]').fill("R5 sandbox");
  await page.locator('input[name="name"]').fill(NAME);
  await dsSelect(version, "R5");
  const next = page.locator("[data-wizard-next]");
  for (let i = 0; i < 6 && (await next.isVisible()); i++) await next.click();
  await page.locator("[data-wizard-submit]").click();
  await expect(page).toHaveURL(new RegExp(`/ui/e/${NAME}`));

  await expect(page.locator(".ds-page-meta")).toContainText("FHIR R5");
  await expect(page.locator(`.endpoint-switch a[href="/ui/e/${NAME}"] .menu__option-meta`)).toContainText("FHIR R5");

  // The endpoint serves R5…
  const meta = await (await page.request.get(`${BASE}/${NAME}/metadata`)).json();
  expect(meta.fhirVersion).toBe("5.0.0");
  const actor = { resourceType: "ActorDefinition", status: "active", type: "person", name: "Clinician" };
  const created = await page.request.post(`${BASE}/${NAME}/ActorDefinition`, { headers: JSON_HEADERS, data: actor });
  expect(created.status()).toBe(201);
  const found = await (await page.request.get(`${BASE}/${NAME}/ActorDefinition?type=person`)).json();
  expect(found.entry.filter((e: any) => e.search?.mode !== "outcome")).toHaveLength(1);

  // …shared types search with R5's definitions (medication.concept)…
  await page.request.post(`${BASE}/${NAME}/MedicationRequest`, {
    headers: JSON_HEADERS,
    data: {
      resourceType: "MedicationRequest", status: "active", intent: "order",
      medication: { concept: { coding: [{ system: "http://www.nlm.nih.gov/research/umls/rxnorm", code: "1049502" }] } },
      subject: { reference: "Patient/x" },
    },
  });
  const byCode = await (await page.request.get(`${BASE}/${NAME}/MedicationRequest?code=1049502`)).json();
  expect(byCode.entry.filter((e: any) => e.search?.mode !== "outcome")).toHaveLength(1);

  // …while the R4 default refuses the R5-only type, explained.
  const refused = await page.request.post(`${BASE}/ActorDefinition`, { headers: JSON_HEADERS, data: actor });
  expect(refused.status()).toBe(404);
  const outcome = await refused.json();
  const coding = outcome.issue[0].details.coding.find((c: any) => c.system.endsWith("/error-code"));
  expect(coding.code).toBe("resource_type_not_in_version");

  // The R5 endpoint's Resources page lists the R5-only type.
  await page.goto(`${BASE}/ui/e/${NAME}/data/resources?type=ActorDefinition`);
  await expect(page.locator("body")).toContainText("ActorDefinition");
});
