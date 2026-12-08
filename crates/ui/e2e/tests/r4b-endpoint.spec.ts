import { test, expect } from "@playwright/test";
import { dsSelect, dsSelectTrigger } from "../pages/ds-select";
import { BASE, signIn } from "../pages/manager-routes";

// An R4B endpoint next to the R4 default (manager leg, a build with R4 and
// R4B). The new-endpoint wizard offers the FHIR releases the server was
// built with — read from the server, not hard-coded — and an endpoint made
// with R4B serves FHIR 4.3.0, shows its release in its header and in the
// endpoint switcher, and stores an R4B-only type (SubscriptionStatus) that
// the R4 endpoint refuses with an explained OperationOutcome.
test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");

const NAME = "r4bsandbox";

test("create an R4B endpoint in the wizard and use it", async ({ page }) => {
  await signIn(page);
  await page.goto(BASE + "/ui/endpoints/new");
  const version = page.locator('select[name="fhir_version"]');
  const offered = await version.locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
  expect(offered).toContain("R4");
  expect(offered).toContain("R4B");
  // Exactly what the server reports it supports.
  const config = await (await page.request.get(BASE + "/admin/packages/config")).json();
  expect(offered.sort()).toEqual([...config.supportedFhirVersions].sort());

  await page.locator('input[name="display_name"]').fill("R4B sandbox");
  await page.locator('input[name="name"]').fill(NAME);
  await dsSelect(version, "R4B");
  // Through the steps to the review, then create.
  const next = page.locator("[data-wizard-next]");
  for (let i = 0; i < 6 && (await next.isVisible()); i++) await next.click();
  await page.locator("[data-wizard-submit]").click();
  await expect(page).toHaveURL(new RegExp(`/ui/e/${NAME}`));

  // Its header says so, and so does the switcher.
  await expect(page.locator(".ds-page-meta")).toContainText("FHIR R4B");
  await expect(page.locator(`.endpoint-switch a[href="/ui/e/${NAME}"] .menu__option-meta`)).toContainText("FHIR R4B");

  // The endpoint serves R4B…
  const meta = await (await page.request.get(`${BASE}/${NAME}/metadata`)).json();
  expect(meta.fhirVersion).toBe("4.3.0");
  const created = await page.request.post(`${BASE}/${NAME}/SubscriptionStatus`, {
    headers: { "Content-Type": "application/fhir+json" },
    data: { resourceType: "SubscriptionStatus", status: "active", type: "heartbeat", topic: "http://example.org/topic" },
  });
  expect(created.status()).toBe(201);
  // …while the R4 default refuses the type, explained.
  const refused = await page.request.post(`${BASE}/SubscriptionStatus`, {
    headers: { "Content-Type": "application/fhir+json" },
    data: { resourceType: "SubscriptionStatus", status: "active", type: "heartbeat", topic: "http://example.org/topic" },
  });
  expect(refused.status()).toBe(404);
  const outcome = await refused.json();
  const coding = outcome.issue[0].details.coding.find((c: any) => c.system.endsWith("/error-code"));
  expect(coding.code).toBe("resource_type_not_in_version");

  // The R4B endpoint's Resources page lists the R4B-only type.
  await page.goto(`${BASE}/ui/e/${NAME}/data/resources?type=SubscriptionStatus`);
  await expect(page.locator("body")).toContainText("SubscriptionStatus");
});
