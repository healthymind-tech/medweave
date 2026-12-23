import { expect, type APIRequestContext, type Page } from "@playwright/test";

// The manager-leg route inventory shared by the structural guards
// (page-templates.spec.ts, whitespace-guard.spec.ts): every console route
// with the page type its layout declares, plus the sign-in and the seed
// that makes the {placeholder} routes exist.
//
// Runs against the manager leg: HFS_E2E_MANAGER=1 node boot.mjs (see
// .github/workflows/hm-ui.yml), base URL HFS_E2E_MANAGER_BASE_URL.

export const BASE = process.env.HFS_E2E_MANAGER_BASE_URL || "http://127.0.0.1:8090";
export const PASSWORD = process.env.HFS_E2E_ADMIN_PASSWORD || "e2e-breakglass-local-1";

export type PageType = "list" | "detail" | "settings" | "dashboard" | "wizard" | "message" | "auth";

// [type, path]. Paths with {placeholders} are discovered after seeding.
export const ROUTES: [PageType, string][] = [
  ["dashboard", "/ui"],
  ["dashboard", "/ui/e/default"],
  ["dashboard", "/ui/e/default/data"],
  ["dashboard", "/ui/e/default/data/validation-scan"],
  ["dashboard", "/ui/e/default/data/subscriptions"],
  ["dashboard", "/ui/idp/main"],
  ["dashboard", "/ui/terminology"],
  ["list", "/ui/find?q=patient"],
  ["list", "/ui/e/default/sync"],
  ["list", "/ui/e/default/audit"],
  ["list", "/ui/e/twcore/history"],
  ["list", "/ui/e/default/data/resources?type=Patient"],
  ["list", "/ui/e/default/data/search?type=Patient"],
  ["list", "/ui/e/default/data/bulk-import"],
  ["list", "/ui/e/default/data/bulk-export"],
  ["list", "/ui/e/default/data/search-parameters"],
  ["list", "/ui/e/default/data/compartments"],
  ["list", "/ui/tenants"],
  ["list", "/ui/packages"],
  ["list", "/ui/packages?view=market"],
  ["list", "/ui/packages?view=jobs"],
  ["list", "/ui/e/default/data/cql"],
  ["list", "/ui/e/default/data/sql/export"],
  ["list", "/ui/sync"],
  ["list", "/ui/admin-log"],
  ["list", "/ui/settings/users"],
  ["list", "/ui/idp"],
  ["list", "/ui/idp/main/clients"],
  ["list", "/ui/idp/main/users"],
  ["list", "/ui/idp/main/roles"],
  ["list", "/ui/idp/main/apis"],
  ["list", "/ui/idp/main/keys"],
  ["list", "/ui/idp/main/sessions"],
  ["list", "/ui/terminology/code-systems"],
  ["list", "/ui/terminology/value-sets"],
  ["list", "/ui/terminology/concept-maps"],
  ["list", "/ui/terminology/jobs"],
  ["list", "/ui/terminology/manage"],
  ["detail", "/ui/about"],
  ["detail", "/ui/e/default/data/editor?type=Patient&id={patient}"],
  ["detail", "/ui/e/default/data/history?type=Patient&id={patient}"],
  ["detail", "/ui/e/default/data/capability-statement"],
  ["detail", "/ui/e/default/data/sql/view-definitions"],
  ["detail", "/ui/e/default/data/sql/queries"],
  ["detail", "/ui/e/default/data/sql/views"],
  ["detail", "/ui/sync/{syncjob}"],
  ["detail", "/ui/terminology/code-systems/e2e-depts"],
  ["detail", "/ui/terminology/capability-statement"],
  ["detail", "/ui/e/default/data/cql/library/demo-adults"],
  ["detail", "/ui/idp/main/clients/patient-portal"],
  ["detail", "{idpuser}"],
  ["settings", "/ui/e/twcore/config"],
  ["settings", "/ui/e/twcore/security"],
  ["settings", "/ui/e/twcore/validation"],
  ["settings", "/ui/e/twcore/terminology"],
  ["settings", "/ui/settings/auth"],
  ["settings", "/ui/account"],
  ["settings", "/ui/account/password"],
  ["settings", "/ui/idp/main/settings"],
  ["wizard", "/ui/endpoints/new"],
  ["wizard", "/ui/e/twcore/duplicate"],
  ["wizard", "/ui/e/default/data/batch"],
  ["wizard", "/ui/e/default/data/validate"],
  ["wizard", "/ui/e/default/data/bulk-export/new"],
  ["wizard", "/ui/e/default/data/sql/export/new"],
  ["wizard", "/ui/sync/new"],
  ["wizard", "/ui/idp/new"],
  ["wizard", "/ui/idp/main/test"],
  ["wizard", "/ui/terminology/import"],
  ["message", "/ui/this-does-not-exist"],
  ["message", "/ui/e/nope"],
  ["message", "/ui/terminology/code-systems/does-not-exist"],
];

export async function csrf(req: APIRequestContext, path: string): Promise<string> {
  const html = await (await req.get(BASE + path)).text();
  const m = html.match(/name="_csrf" value="([^"]+)"/) || html.match(/name="csrf-token" content="([^"]+)"/);
  return m ? m[1] : "";
}

export async function signIn(page: Page): Promise<void> {
  const res = await page.request.post(BASE + "/ui/login/local", {
    form: { username: "admin", password: PASSWORD, next: "/ui" },
    headers: { Origin: BASE },
    maxRedirects: 0,
  });
  expect([302, 303], `break-glass sign-in answered ${res.status()}`).toContain(res.status());
}

export const vars: Record<string, string> = {};

export async function seed(page: Page): Promise<void> {
  const req = page.request;
  const H = { Origin: BASE };
  // A second endpoint (settings, history, duplicate pages) and some data.
  let c = await csrf(req, "/ui/endpoints/new");
  await req.post(BASE + "/ui/endpoints", {
    headers: H,
    maxRedirects: 0,
    form: {
      _csrf: c, display_name: "TW Core 沙箱", name: "twcore", fhir_version: "R4", data_source: "empty",
      description: "e2e", labels: "env=test", auth_choice: "inherit", val_choice: "inherit", term_choice: "inherit",
    },
  });
  for (let i = 1; i <= 3; i++) {
    await req.post(BASE + "/Patient", {
      headers: { "Content-Type": "application/fhir+json" },
      data: JSON.stringify({ resourceType: "Patient", name: [{ family: `Demo${i}`, given: ["Ann"] }], gender: "female" }),
    });
  }
  const bundle = await (await req.get(BASE + "/Patient?_count=1")).json();
  vars.patient = bundle.entry?.[0]?.resource?.id ?? "example";
  // A sync job (list + detail).
  c = await csrf(req, "/ui/sync/new");
  const job = await req.post(BASE + "/ui/sync/new", {
    headers: H,
    maxRedirects: 0,
    form: {
      _csrf: c, name: "default to twcore", source_kind: "endpoint", source_endpoint: "default", target_kind: "endpoint",
      target_endpoint: "twcore", initial_load: "paged-read", trigger: "manual", conflict: "source-wins", batch_size: "50",
      enabled: "on",
    },
  });
  vars.syncjob = (job.headers()["location"] || "").split("/").pop() || "";
  if (!vars.syncjob) {
    // Already seeded (a rerun against the same server): use the listed job.
    const list = await (await req.get(BASE + "/ui/sync")).text();
    vars.syncjob = (list.match(/\/ui\/sync\/([0-9a-f-]{36})/) || [])[1] || "";
  }
  // A code system in the embedded terminology server (terminology detail).
  c = await csrf(req, "/ui/terminology");
  await req.put(BASE + "/tx/CodeSystem/e2e-depts", {
    headers: { ...H, "Content-Type": "application/fhir+json", "X-CSRF-Token": c },
    data: JSON.stringify({
      resourceType: "CodeSystem", id: "e2e-depts", status: "active", content: "complete",
      url: "https://terminology.example-hospital-network.org/fhir/CodeSystem/clinical-departments-and-specialty-service-lines",
      name: "Departments", title: "臨床科別 Clinical departments", version: "2026.12.0",
      concept: [{ code: "D1", display: "Internal medicine" }, { code: "D2", display: "Surgery" }],
    }),
  });
  // An IdP realm `main`, through the new-realm wizard.
  await page.goto(BASE + "/ui/idp/new", { waitUntil: "networkidle" });
  for (let i = 0; i < 12 && page.url().includes("/ui/idp/new"); i++) {
    for (const [sel, val] of [["input[name=name]", "main"], ["input[name=display_name]", "Main sign-in"], ["input[name=title]", "Main"]]) {
      const el = page.locator(sel).first();
      if ((await el.count()) && (await el.isVisible()) && !(await el.inputValue())) await el.fill(val);
    }
    const submit = page.locator("form button[type=submit].ds-btn--primary").last();
    if (!(await submit.count())) break;
    await Promise.all([page.waitForLoadState("networkidle"), submit.click()]);
  }
  // A CQL library (CQL library detail).
  const cql = [
    "library DemoAdults version '1.0.0'",
    "using FHIR version '4.0.1'",
    "context Patient",
    "define \"Is Adult\": AgeInYears() >= 18",
  ].join("\n");
  await req.put(BASE + "/Library/demo-adults", {
    headers: { "Content-Type": "application/fhir+json" },
    data: JSON.stringify({
      resourceType: "Library", id: "demo-adults", url: "http://example.org/Library/DemoAdults", name: "DemoAdults",
      version: "1.0.0", title: "Demo adults", status: "active",
      type: { coding: [{ system: "http://terminology.hl7.org/CodeSystem/library-type", code: "logic-library" }] },
      content: [{ contentType: "text/cql", data: Buffer.from(cql).toString("base64") }],
    }),
  });
  // An IdP app and user (their detail pages).
  c = await csrf(req, "/ui/idp/main/clients");
  await req.post(BASE + "/ui/idp/main/clients", {
    headers: { ...H, "X-CSRF-Token": c },
    maxRedirects: 0,
    form: {
      _csrf: c, client_kind: "public", client_name: "Patient portal (SMART app)", client_id: "patient-portal",
      redirect_uris: "https://portal.example-hospital.org/callback", launch: "standalone",
      scopes_text: "openid fhirUser patient/*.rs",
    },
  });
  c = await csrf(req, "/ui/idp/main/users");
  await req.post(BASE + "/ui/idp/main/users", {
    headers: { ...H, "X-CSRF-Token": c },
    maxRedirects: 0,
    form: {
      _csrf: c, user_username: "dr.lin", user_display: "林醫師 Dr Lin", user_kind: "practitioner", user_given: "醫師",
      user_family: "林", user_password: "Seed-User-Pass-2026x!", user_endpoint: "", user_reference: "",
    },
  });
  const users = await (await req.get(BASE + "/ui/idp/main/users")).text();
  vars.idpuser = (users.match(/href="(\/ui\/idp\/main\/users\/[^"?#]+)"/) || [])[1] || "/ui/idp/main/users";
}

/** A route with its {placeholders} filled from the seed. */
export function routePath(raw: string): string {
  return raw.replace(/\{(\w+)\}/g, (_, k) => vars[k] ?? "");
}
