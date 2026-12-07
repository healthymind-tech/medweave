import { test, expect, type Page } from "@playwright/test";

// In-place navigation guard (persistent shell, crates/ui/assets/shell.js).
//
// Between console pages the shell swaps #main in place: no full document load
// — every page script is lifecycle-clean (data-swap-safe, HM.page) — and a
// click on the page already shown (its sidebar entry or route tab) asks the
// server for nothing. Runs against the manager leg (HFS_E2E_MANAGER_BASE_URL,
// see page-templates.spec.ts and .github/workflows/hm-ui.yml).

const BASE = process.env.HFS_E2E_MANAGER_BASE_URL || "http://127.0.0.1:8090";
const PASSWORD = process.env.HFS_E2E_ADMIN_PASSWORD || "e2e-breakglass-local-1";

const PAGES = [
  "/ui/e/default",
  "/ui/e/default/data/resources",
  "/ui/e/default/data/batch",
  "/ui/e/default/data/validate",
  "/ui/e/default/data/bulk-import",
  "/ui/e/default/data/bulk-export",
  "/ui/e/default/data/validation-scan",
  "/ui/e/default/data/sql/view-definitions",
  "/ui/e/default/data/sql/queries",
  "/ui/e/default/data/sql/views",
  "/ui/e/default/data/sql/export",
  "/ui/e/default/data/cql",
  "/ui/e/default/data/capability-statement",
  "/ui/e/default/data/search-parameters",
  "/ui/e/default/data/compartments",
  "/ui/e/default/data/subscriptions",
  "/ui/e/default/config",
  "/ui/e/default/sync",
  "/ui/sync",
  "/ui/idp",
  "/ui/terminology",
  "/ui/terminology/code-systems",
  "/ui/terminology/manage",
  "/ui/terminology/import",
  "/ui/settings/auth",
  "/ui/settings/users",
  "/ui/tenants",
  "/ui/packages",
  "/ui/account",
  "/ui",
];

async function signIn(page: Page) {
  const res = await page.request.post(BASE + "/ui/login/local", {
    form: { username: "admin", password: PASSWORD, next: "/ui" },
    headers: { Origin: BASE },
    maxRedirects: 0,
  });
  expect([302, 303]).toContain(res.status());
}

/** Follow a link the way a user does: a boosted <a> inside the shell. */
async function follow(page: Page, href: string) {
  await page.evaluate((h) => {
    const a = document.createElement("a");
    a.href = h;
    (document.querySelector("#main") || document.body).appendChild(a);
    (window as unknown as { htmx?: { process(e: Element): void } }).htmx?.process(a);
    a.click();
  }, href);
  // Poll with evaluate (the console's CSP forbids waitForFunction's eval).
  const want = href.split("?")[0].replace(/\/+$/, "");
  await expect
    .poll(async () => (await page.evaluate(() => location.pathname)).replace(/\/+$/, ""), { timeout: 20_000 })
    .toBe(want);
  await page.waitForLoadState("networkidle");
}

test.describe("in-place navigation", () => {
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(300_000);

  test("console pages swap in place and re-clicking the current page asks for nothing", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await signIn(page);
    await page.goto(BASE + "/ui", { waitUntil: "networkidle" });
    const loads: string[] = [];
    const warnings: string[] = [];
    page.on("load", () => loads.push(page.url()));
    page.on("console", (m) => {
      if (m.text().includes("[hm]")) warnings.push(m.text().slice(0, 200));
    });
    page.on("pageerror", (e) => warnings.push(`pageerror ${String(e).slice(0, 200)}`));
    const problems: string[] = [];
    for (const path of PAGES) {
      const before = loads.length;
      await follow(page, path);
      if (loads.length > before) problems.push(`${path}: full document load`);
      // The page's own entry (sidebar or route tab): no request to it.
      // The route tab when the page has one (a sidebar group entry links the
      // group's first page), else the sidebar entry.
      const tab = page.locator('main .ds-route-tabs a[aria-current="page"]').first();
      const current = (await tab.count()) ? tab : page.locator('aside.sidebar a[aria-current="page"]').first();
      const here = (await page.evaluate(() => location.pathname)).replace(/\/+$/, "");
      const curHref = (await current.count()) ? new URL((await current.getAttribute("href")) || "", BASE).pathname : "";
      // A page reached through its group entry (IG Packages under Data tools)
      // has no entry of its own to re-click.
      if (curHref.replace(/\/+$/, "") === here) {
        const href = curHref;
        const hits: string[] = [];
        const onReq = (r: { url(): string }) => {
          if (new URL(r.url()).pathname === href) hits.push(r.url());
        };
        page.on("request", onReq);
        const loadsBefore = loads.length;
        await current.click();
        await page.waitForTimeout(500);
        page.off("request", onReq);
        if (hits.length) problems.push(`${path}: re-click requested ${hits.join(", ")}`);
        if (loads.length > loadsBefore) problems.push(`${path}: re-click reloaded the document`);
      }
    }
    expect([...problems, ...warnings], [...problems, ...warnings].join("\n")).toEqual([]);
  });
});
