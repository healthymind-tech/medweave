// The manager leg (boot.mjs HFS_E2E_MANAGER=1): sign-in, an idempotent seed
// and the console route list the mobile and geometry guards sweep
// (tests/mobile-guard.spec.ts, tests/geometry-guard.spec.ts). The seed only
// adds what is missing, so it can run after (or before) page-templates.spec.ts
// against the same server.
import { expect, type APIRequestContext, type Page } from "@playwright/test";

export const MANAGER_BASE = process.env.HFS_E2E_MANAGER_BASE_URL || "http://127.0.0.1:8090";
const PASSWORD = process.env.HFS_E2E_ADMIN_PASSWORD || "e2e-breakglass-local-1";

/** Every console route of each page type (placeholders filled by `seed`). */
export const MANAGER_ROUTES: string[] = [
  "/ui",
  "/ui/e/default",
  "/ui/e/default/data",
  "/ui/e/default/data/validation-scan",
  "/ui/e/default/data/subscriptions",
  "/ui/idp/main",
  "/ui/terminology",
  "/ui/find?q=patient",
  "/ui/e/default/sync",
  "/ui/e/default/audit",
  "/ui/e/default/history",
  "/ui/e/default/data/resources?type=Patient",
  "/ui/e/default/data/search?type=Patient",
  "/ui/e/default/data/bulk-import",
  "/ui/e/default/data/bulk-export",
  "/ui/e/default/data/search-parameters",
  "/ui/e/default/data/compartments",
  "/ui/tenants",
  "/ui/packages",
  "/ui/e/default/data/cql",
  "/ui/e/default/data/sql/export",
  "/ui/sync",
  "/ui/settings/users",
  "/ui/idp",
  "/ui/idp/main/clients",
  "/ui/idp/main/users",
  "/ui/idp/main/roles",
  "/ui/idp/main/apis",
  "/ui/idp/main/keys",
  "/ui/idp/main/sessions",
  "/ui/terminology/code-systems",
  "/ui/terminology/value-sets",
  "/ui/terminology/concept-maps",
  "/ui/terminology/jobs",
  "/ui/terminology/manage",
  "/ui/about",
  "/ui/e/default/data/editor?type=Patient&id={patient}",
  "/ui/e/default/data/history?type=Patient&id={patient}",
  "/ui/e/default/data/capability-statement",
  "/ui/e/default/data/sql/view-definitions",
  "/ui/e/default/data/sql/queries",
  "/ui/e/default/data/sql/views",
  "/ui/terminology/code-systems/e2e-depts",
  "/ui/terminology/capability-statement",
  "/ui/e/default/config",
  "/ui/e/default/security",
  "/ui/e/default/validation",
  "/ui/e/default/terminology",
  "/ui/settings/auth",
  "/ui/account",
  "/ui/idp/main/settings",
  "/ui/endpoints/new",
  "/ui/e/default/duplicate",
  "/ui/e/default/data/batch",
  "/ui/e/default/data/validate",
  "/ui/e/default/data/bulk-export/new",
  "/ui/e/default/data/sql/export/new",
  "/ui/sync/new",
  "/ui/idp/new",
  "/ui/idp/main/test",
  "/ui/terminology/import",
  "/ui/this-does-not-exist",
  "/ui/login",
];

async function csrf(req: APIRequestContext, path: string): Promise<string> {
  const html = await (await req.get(MANAGER_BASE + path)).text();
  const m = html.match(/name="_csrf" value="([^"]+)"/) || html.match(/name="csrf-token" content="([^"]+)"/);
  return m ? m[1] : "";
}

export async function signIn(page: Page): Promise<void> {
  const res = await page.request.post(MANAGER_BASE + "/ui/login/local", {
    form: { username: "admin", password: PASSWORD, next: "/ui" },
    headers: { Origin: MANAGER_BASE },
    maxRedirects: 0,
  });
  expect([302, 303], `break-glass sign-in answered ${res.status()}`).toContain(res.status());
}

/** Seed what the routes need (idempotent); returns placeholder values. */
export async function seed(page: Page): Promise<Record<string, string>> {
  const req = page.request;
  const vars: Record<string, string> = {};
  let bundle = await (await req.get(MANAGER_BASE + "/Patient?_count=1")).json();
  if (!bundle.entry?.length) {
    for (let i = 1; i <= 3; i++) {
      await req.post(MANAGER_BASE + "/Patient", {
        headers: { "Content-Type": "application/fhir+json" },
        data: JSON.stringify({ resourceType: "Patient", name: [{ family: `Demo${i}`, given: ["Ann"] }], gender: "female" }),
      });
    }
    bundle = await (await req.get(MANAGER_BASE + "/Patient?_count=1")).json();
  }
  vars.patient = bundle.entry?.[0]?.resource?.id ?? "example";
  const cs = await req.get(MANAGER_BASE + "/tx/CodeSystem/e2e-depts");
  if (cs.status() !== 200) {
    const c = await csrf(req, "/ui/terminology");
    await req.put(MANAGER_BASE + "/tx/CodeSystem/e2e-depts", {
      headers: { Origin: MANAGER_BASE, "Content-Type": "application/fhir+json", "X-CSRF-Token": c },
      data: JSON.stringify({
        resourceType: "CodeSystem", id: "e2e-depts", status: "active", content: "complete",
        url: "https://terminology.example-hospital-network.org/fhir/CodeSystem/clinical-departments-and-specialty-service-lines",
        name: "Departments", title: "臨床科別 Clinical departments", version: "2026.12.0",
        concept: [{ code: "D1", display: "Internal medicine" }, { code: "D2", display: "Surgery" }],
      }),
    });
  }
  if ((await req.get(MANAGER_BASE + "/ui/idp/main", { maxRedirects: 0 })).status() !== 200) {
    await page.goto(MANAGER_BASE + "/ui/idp/new", { waitUntil: "networkidle" });
    for (let i = 0; i < 12 && page.url().includes("/ui/idp/new"); i++) {
      for (const [sel, val] of [["input[name=name]", "main"], ["input[name=display_name]", "Main sign-in"], ["input[name=title]", "Main"]]) {
        const el = page.locator(sel).first();
        if ((await el.count()) && (await el.isVisible()) && !(await el.inputValue())) await el.fill(val);
      }
      const submit = page.locator("form button[type=submit].ds-btn--primary").last();
      if (!(await submit.count())) break;
      await Promise.all([page.waitForLoadState("networkidle"), submit.click()]);
    }
  }
  return vars;
}

export function fill(path: string, vars: Record<string, string>): string {
  return path.replace(/\{(\w+)\}/g, (_, k) => vars[k] ?? "");
}
