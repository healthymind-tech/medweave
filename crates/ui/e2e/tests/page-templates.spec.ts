import { test, expect, type APIRequestContext, type Page } from "@playwright/test";

// Page-template structural guard (DESIGN.md § 6, Phase C).
//
// Every console route declares its page type on <main data-page-type>, set by
// the one page-type layout it extends (crates/ui-chrome/templates/ds/pages/).
// For each type this asserts the geometry the layout promises — the same
// numbers on every page of the type, within tight tolerances:
//   head        y 68, height 80 (context 20 / title 32 / sub 20), h1 22px/600
//   route tabs  16 px under the head; body 24 px under the tabs (or the head)
//   content     x = main's left padding, full content width, for every type
//   cards       radius 10 px; list card flush with its toolbar on top
//   tables      header row 36 px, body rows ≥ 36 px
//   settings    every section's label column and field column on one x
//   dashboard   KPI tiles ≤ 96 px tall, one row
// plus "no route without a page type": every route listed here and every
// sidebar / route-tab link reachable from them declares one.
//
// Runs against the manager leg: HFS_E2E_MANAGER=1 node boot.mjs (see
// .github/workflows/hm-ui.yml), base URL HFS_E2E_MANAGER_BASE_URL.

const BASE = process.env.HFS_E2E_MANAGER_BASE_URL || "http://127.0.0.1:8090";
const PASSWORD = process.env.HFS_E2E_ADMIN_PASSWORD || "e2e-breakglass-local-1";

type PageType = "list" | "detail" | "settings" | "dashboard" | "wizard" | "message" | "auth";

// Shared per-type geometry (px). Change DESIGN.md § 6 and ds.css § page
// templates together with these.
const G = {
  headTop: 68,
  headHeight: 80,
  contextHeight: 20,
  titleSize: "22px",
  titleWeight: "600",
  headToTabs: 16,
  toBody: 24,
  radius: "10px",
  headRow: 36,
  minRow: 36,
  kpiMax: 96,
  tol: 1.5,
};

// [type, path]. Paths with {placeholders} are discovered after seeding.
const ROUTES: [PageType, string][] = [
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
  ["list", "/ui/e/default/data/cql"],
  ["list", "/ui/e/default/data/sql/export"],
  ["list", "/ui/sync"],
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
  ["settings", "/ui/e/twcore/config"],
  ["settings", "/ui/e/twcore/security"],
  ["settings", "/ui/e/twcore/validation"],
  ["settings", "/ui/e/twcore/terminology"],
  ["settings", "/ui/settings/auth"],
  ["settings", "/ui/account"],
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

async function csrf(req: APIRequestContext, path: string): Promise<string> {
  const html = await (await req.get(BASE + path)).text();
  const m = html.match(/name="_csrf" value="([^"]+)"/) || html.match(/name="csrf-token" content="([^"]+)"/);
  return m ? m[1] : "";
}

async function signIn(page: Page): Promise<void> {
  const res = await page.request.post(BASE + "/ui/login/local", {
    form: { username: "admin", password: PASSWORD, next: "/ui" },
    headers: { Origin: BASE },
    maxRedirects: 0,
  });
  expect([302, 303], `break-glass sign-in answered ${res.status()}`).toContain(res.status());
}

const vars: Record<string, string> = {};

async function seed(page: Page): Promise<void> {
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
}

async function measure(page: Page) {
  return page.evaluate(() => {
    const main = document.querySelector("main#main") as HTMLElement;
    const box = (el: Element | null) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      return { x: r.left, y: r.top + scrollY, w: r.width, h: r.height, right: r.right, bottom: r.bottom + scrollY };
    };
    const vis = (el: Element) => {
      const r = el.getBoundingClientRect();
      const cs = getComputedStyle(el);
      return r.width > 0 && r.height > 0 && cs.display !== "none" && cs.visibility !== "hidden";
    };
    const head = main.querySelector(".ds-pg-head");
    const h1 = head?.querySelector("h1") ?? null;
    const tabs = Array.from(main.querySelectorAll(":scope > .ds-route-tabs")).find(vis) ?? null;
    const body = main.querySelector(":scope > .ds-pg-body");
    const cs = getComputedStyle(main);
    const firstCard = body ? Array.from(body.querySelectorAll(".ds-card")).find(vis) ?? null : null;
    const listCard = main.querySelector("#page-card.ds-pg-list__card");
    const toolbar = listCard ? Array.from(listCard.querySelectorAll(":scope > .ds-pg-toolbar")).find(vis) ?? null : null;
    const table = body ? Array.from(body.querySelectorAll("table.ds-table")).find(vis) ?? null : null;
    const headRow = table?.querySelector("thead tr") ?? null;
    const rows = table ? Array.from(table.querySelectorAll("tbody tr")).filter(vis).map((r) => r.getBoundingClientRect().height) : [];
    const intros = Array.from(main.querySelectorAll(".ds-pg-sections .ds-settings__intro")).filter(vis).map((e) => e.getBoundingClientRect().left);
    const bodies = Array.from(main.querySelectorAll(".ds-pg-sections .ds-settings__body")).filter(vis).map((e) => e.getBoundingClientRect().left);
    const kpis = Array.from(main.querySelectorAll(".ds-kpi")).filter(vis).map((e) => box(e)!);
    return {
      type: main.getAttribute("data-page-type") || "",
      authType: document.querySelector("[data-page-type]")?.getAttribute("data-page-type") || "",
      h1Count: document.querySelectorAll("h1").length,
      head: box(head),
      context: box(head?.querySelector(".ds-pg-head__context") ?? null),
      h1: h1 ? { size: getComputedStyle(h1).fontSize, weight: getComputedStyle(h1).fontWeight } : null,
      tabs: box(tabs),
      body: box(body),
      main: { x: main.getBoundingClientRect().left, w: main.clientWidth, padL: parseFloat(cs.paddingLeft), padR: parseFloat(cs.paddingRight) },
      firstCard: firstCard ? { ...box(firstCard)!, radius: getComputedStyle(firstCard).borderTopLeftRadius } : null,
      listCard: box(listCard),
      toolbar: box(toolbar),
      headRow: headRow ? headRow.getBoundingClientRect().height : 0,
      rows,
      intros,
      bodies,
      kpis,
      hscroll: document.documentElement.scrollWidth - document.documentElement.clientWidth,
    };
  });
}

test.describe("page templates", () => {
  test.describe.configure({ mode: "serial" });
  // Only where a manager leg is running (hm-ui.yml sets the URL).
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(600_000);

  test("every route declares its page type and keeps the type's geometry", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await signIn(page);
    await seed(page);
    const users = await (await page.request.get(BASE + "/ui/idp/main/users")).text();
    vars.idpuser = (users.match(/href="(\/ui\/idp\/main\/users\/[^"]+)"/) || [])[1] || "";

    const problems: string[] = [];
    const near = (a: number, b: number) => Math.abs(a - b) <= G.tol;
    for (const [want, raw] of ROUTES) {
      const path = raw.replace(/\{(\w+)\}/g, (_, k) => vars[k] ?? "");
      await page.goto(BASE + path, { waitUntil: "networkidle" });
      const at = (msg: string) => problems.push(`${path} [${want}]: ${msg}`);
      // A route that renders no <main id="main"> (an error page, a redirect
      // off the console) is a finding on that route, not a crash of the sweep.
      const m = await measure(page).catch((e: unknown) => {
        at(`cannot measure (${String(e).split("\n")[0].slice(0, 120)}) at ${page.url()}`);
        return null;
      });
      if (!m) continue;
      if (m.type !== want) { at(`data-page-type="${m.type}"`); continue; }
      if (m.h1Count !== 1) at(`${m.h1Count} <h1>`);
      if (!m.head || !m.body) { at("no page head / body slot"); continue; }
      if (!near(m.head.y, G.headTop)) at(`head y ${m.head.y.toFixed(1)} ≠ ${G.headTop}`);
      if (!near(m.head.h, G.headHeight)) at(`head height ${m.head.h.toFixed(1)} ≠ ${G.headHeight}`);
      if (!m.context || !near(m.context.h, G.contextHeight)) at(`context row ${m.context?.h}`);
      if (m.h1?.size !== G.titleSize || m.h1?.weight !== G.titleWeight) at(`h1 ${m.h1?.size}/${m.h1?.weight}`);
      // Order and gaps: head → (tabs) → body.
      if (m.tabs) {
        if (!near(m.tabs.y - m.head.bottom, G.headToTabs)) at(`head→tabs ${(m.tabs.y - m.head.bottom).toFixed(1)}`);
        if (!near(m.body.y - m.tabs.bottom, G.toBody)) at(`tabs→body ${(m.body.y - m.tabs.bottom).toFixed(1)}`);
      } else if (!near(m.body.y - m.head.bottom, G.toBody)) {
        at(`head→body ${(m.body.y - m.head.bottom).toFixed(1)}`);
      }
      // One content width for every type.
      const left = m.main.x + m.main.padL;
      const width = m.main.w - m.main.padL - m.main.padR;
      if (!near(m.head.x, left) || !near(m.body.x, left)) at(`content x ${m.body.x} ≠ ${left}`);
      if (!near(m.body.w, width) || !near(m.head.w, width)) at(`content width ${m.body.w} ≠ ${width}`);
      if (m.hscroll > 0) at(`horizontal scroll ${m.hscroll}`);
      if (m.firstCard && m.firstCard.radius !== G.radius) at(`card radius ${m.firstCard.radius}`);
      if (m.headRow && !near(m.headRow, G.headRow)) at(`table head row ${m.headRow}`);
      if (m.rows.some((h) => h < G.minRow - G.tol)) at(`table row < ${G.minRow}: ${m.rows.join(",")}`);
      if (want === "list") {
        if (!m.listCard) at("no list card");
        else if (m.toolbar && !near(m.toolbar.y, m.listCard.y + 1)) at("toolbar is not the list card's first row");
      }
      if (want === "settings") {
        if (!m.intros.length) at("no settings sections");
        if (new Set(m.intros.map(Math.round)).size > 1) at(`label columns at ${[...new Set(m.intros.map(Math.round))]}`);
        if (new Set(m.bodies.map(Math.round)).size > 1) at(`field columns at ${[...new Set(m.bodies.map(Math.round))]}`);
      }
      if (want === "dashboard") {
        if (m.kpis.some((k) => k.h > G.kpiMax)) at(`KPI tile taller than ${G.kpiMax}`);
        if (new Set(m.kpis.slice(0, 4).map((k) => Math.round(k.y))).size > 1) at("KPI tiles not on one row");
      }
    }
    expect(problems, problems.join("\n")).toEqual([]);
  });

  test("no route without a page type", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await signIn(page);
    const seen = new Set<string>();
    const queue = ["/ui", "/ui/e/default", "/ui/e/default/data/resources", "/ui/idp/main", "/ui/terminology", "/ui/settings/auth"];
    const missing: string[] = [];
    while (queue.length && seen.size < 120) {
      const path = queue.shift()!;
      if (seen.has(path)) continue;
      seen.add(path);
      await page.goto(BASE + path, { waitUntil: "domcontentloaded" });
      const { type, links } = await page.evaluate(() => ({
        type: (document.querySelector("[data-page-type]") as HTMLElement | null)?.dataset.pageType || "",
        links: Array.from(document.querySelectorAll("aside.sidebar a[href^='/ui'], main .ds-route-tabs a[href^='/ui']"))
          .map((a) => (a as HTMLAnchorElement).getAttribute("href")!)
          .filter((h) => !h.includes("/logout") && !h.startsWith("/ui/assets")),
      }));
      if (!type) missing.push(path);
      for (const l of links) if (!seen.has(l)) queue.push(l);
    }
    expect(missing, `routes without data-page-type:\n${missing.join("\n")}`).toEqual([]);
    expect(seen.size).toBeGreaterThan(20);
  });
});
