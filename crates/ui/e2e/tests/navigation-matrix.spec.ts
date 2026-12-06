import { test, expect, type Page } from "@playwright/test";
import { BASE, seed, signIn } from "../pages/manager-routes";

// Navigation matrix (C8, DESIGN.md § 6a "Back goes to the origin").
//
// For each row: an origin page with state (a filter, a query, a tab) → open
// a page from it →
//   (a) the page head's back link points at, and returns to, exactly that
//       origin URL (query and fragment included), with the state visible;
//   (b) browser Back returns to the same, state visible;
//   (c) Forward goes to the opened page again;
// plus the history rules: a route-tab switch adds an entry, typing in a
// live filter does not (it replaces the entry, so the address tracks the
// filter), and a hostile return_to never becomes a back link (the crumbs,
// structural, are the way up). At 1440 and at 390 (phone, touch).
//
// Runs against the manager leg (HFS_E2E_MANAGER_BASE_URL), like the other
// structural guards.

const url = (page: Page) => {
  const u = new URL(page.url());
  return u.pathname + u.search + u.hash;
};

async function backLink(page: Page) {
  return page.locator("#page-head .ds-pg-head__context [data-origin-back]");
}

async function settle(page: Page) {
  await page.waitForLoadState("networkidle");
}

type Row = {
  name: string;
  /** The origin with its state. */
  origin: string;
  /** What shows the state on the origin (checked after returning). */
  state?: (page: Page) => Promise<void>;
  /** Opens the next page from the origin. */
  open: (page: Page) => Promise<void>;
  /** The opened page's path. */
  opened: RegExp;
};

const ROWS: Row[] = [
  {
    name: "terminology code systems, filtered → code system",
    origin: "/ui/terminology/code-systems?name=Departments",
    state: async (page) => {
      await expect(page.locator("#hts-cs-filters input[name=name]")).toHaveValue("Departments");
    },
    open: async (page) => {
      await page.locator("#hts-cs-rows a[href*='/code-systems/e2e-depts']").first().click();
    },
    opened: /\/ui\/terminology\/code-systems\/e2e-depts/,
  },
  {
    name: "IdP apps → app",
    origin: "/ui/idp/main/clients#apps",
    open: async (page) => {
      await page.locator("#page-body a[href*='/ui/idp/main/clients/patient-portal']").first().click();
    },
    opened: /\/ui\/idp\/main\/clients\/patient-portal/,
  },
  {
    name: "IdP users → user",
    origin: "/ui/idp/main/users",
    open: async (page) => {
      await page.locator("#page-body a[href^='/ui/idp/main/users/']").first().click();
    },
    opened: /\/ui\/idp\/main\/users\/[^/?]+/,
  },
  {
    name: "sync jobs → job",
    origin: "/ui/sync",
    open: async (page) => {
      await page.locator("#page-body a[href*='/ui/sync/']:not([href$='/new'])").first().click();
    },
    opened: /\/ui\/sync\/[0-9a-f-]{36}/,
  },
  {
    // The Resources workbench edits in a modal (no navigation); the full
    // editor page is reached from the conformance catalogs.
    name: "search parameters, filtered → resource editor (New)",
    origin: "/ui/e/default/data/search-parameters?q=name",
    state: async (page) => {
      await expect(page.locator("#page-body input[name=q]").first()).toHaveValue("name");
    },
    open: async (page) => {
      await page.locator("a[data-editor-link].ds-btn--primary").first().click();
    },
    opened: /\/editor\?/,
  },
];

for (const vp of [
  { name: "1440", viewport: { width: 1440, height: 900 }, hasTouch: false },
  { name: "390 phone", viewport: { width: 390, height: 844 }, hasTouch: true },
]) {
  test.describe(`navigation matrix at ${vp.name}`, () => {
    test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
    test.use({ viewport: vp.viewport, hasTouch: vp.hasTouch });
    test.setTimeout(240_000);

    test.beforeAll(async ({ browser }) => {
      const page = await browser.newPage();
      await signIn(page);
      await seed(page);
      await page.close();
    });

    test.beforeEach(async ({ page }) => {
      await signIn(page);
    });

    for (const row of ROWS) {
      test(`${row.name}: back link and browser Back return to the origin with its state`, async ({ page }) => {
        await page.goto(BASE + row.origin, { waitUntil: "networkidle" });
        const origin = url(page);
        if (row.state) await row.state(page);

        await row.open(page);
        await page.waitForURL(row.opened);
        await settle(page);
        // The opened page carries the origin, and its head says so.
        expect(new URL(page.url()).searchParams.get("return_to")).toBe(origin);
        const back = await backLink(page);
        await expect(back).toHaveCount(1);
        await expect(back).toHaveAttribute("href", origin);

        // (a) The back link returns to exactly the origin.
        await back.click();
        await page.waitForURL((u) => u.pathname + u.search + u.hash === origin);
        await settle(page);
        if (row.state) await row.state(page);

        // (b) Browser Back / (c) Forward walk the same two entries.
        // The opened page may settle its own address after load (the editor
        // records the document it loaded), so it is matched by its pattern;
        // the origin always exactly.
        await page.goBack();
        await page.waitForURL(row.opened);
        await page.goBack();
        await page.waitForURL((u) => u.pathname + u.search + u.hash === origin);
        await settle(page);
        if (row.state) await row.state(page);
        await page.goForward();
        await page.waitForURL(row.opened);
        expect(new URL(page.url()).searchParams.get("return_to")).toBe(origin);
      });
    }

    test("a route-tab switch adds a history entry; typing in a live filter replaces it", async ({ page }) => {
      await page.goto(BASE + "/ui/terminology/code-systems", { waitUntil: "networkidle" });
      const start = await page.evaluate(() => history.length);
      // Live filter: the address follows the filter, the entry count does not.
      const filter = page.locator("#hts-cs-filters input[name=name]");
      await filter.fill("Dep");
      await expect(page).toHaveURL(/[?&]name=Dep/);
      await filter.fill("Departments");
      await expect(page).toHaveURL(/[?&]name=Departments/);
      await settle(page);
      expect(await page.evaluate(() => history.length)).toBe(start);
      // A route tab is a new place: one more entry, and Back returns to the
      // filtered list.
      const tab = page.locator(".ds-route-tabs a[href='/ui/terminology/value-sets']");
      await tab.click();
      await page.waitForURL(/\/ui\/terminology\/value-sets/);
      await settle(page);
      expect(await page.evaluate(() => history.length)).toBe(start + 1);
      await page.goBack();
      await page.waitForURL(/\/ui\/terminology\/code-systems\?.*name=Departments/);
      await expect(filter).toHaveValue("Departments");
    });

    test("a hostile return_to never becomes a back link; the crumbs lead up", async ({ page }) => {
      for (const hostile of ["https://evil.example/ui", "//evil.example/ui", "/ui/../..", "javascript:alert(1)", "/ui\\evil"]) {
        await page.goto(`${BASE}/ui/sync?return_to=${encodeURIComponent(hostile)}`, { waitUntil: "networkidle" });
        await expect(await backLink(page), hostile).toHaveCount(0);
        const hrefs = await page.locator("a[href]").evaluateAll((as) => as.map((a) => a.getAttribute("href") || ""));
        expect(hrefs.filter((h) => h.includes("evil")), hostile).toEqual([]);
        await expect(page.locator("#page-head .ds-crumbs")).toHaveCount(1);
      }
    });
  });
}
