import { test, expect, type Page } from "@playwright/test";
import { BASE, seed, signIn, vars } from "../pages/manager-routes";

// Navigation-state guard (DESIGN.md § 4c, § 6a; crates/ui/assets/shell.js).
//
// The shell swaps #main in place, and Back / Forward restore a page from
// htmx's history snapshot. Whatever describes a page — its type and width
// (data-page-type, ds-pg--<type> on <main>), the active sidebar entry, the
// title, the body classes, the sidebar's endpoint — must be what a fresh
// load of the same address shows, after every in-place step, after Back /
// Forward (popstate) and after a back/forward-cache restore. The defect this
// holds down: overview → New endpoint → Back left the overview in the
// wizard's narrow column until a reload.
//
// Each step is compared to a full load of the same URL (in a second tab of
// the same session, same viewport): main's left edge and width, its content
// width, the page head's and body's boxes, data-page-type, main's classes,
// the active sidebar entry, document.title, body classes, the nav key and
// the endpoint switcher's label. A step that should stay in the document
// (a click, Back / Forward within the shell) must not reload it.
//
// Runs against the manager leg (HFS_E2E_MANAGER_BASE_URL).

type Snap = Record<string, string | number>;

const WIDTHS = [1440, 1920, 2560];

// One representative route per page type (the pair matrix below).
const BY_TYPE: [string, string][] = [
  ["dashboard", "/ui/e/default"],
  ["list", "/ui/e/default/audit"],
  ["detail", "/ui/about"],
  ["settings", "/ui/e/twcore/config"],
  ["wizard", "/ui/endpoints/new"],
  // Not an unscoped path such as /ui/nope: a full load redirects those to
  // the referring endpoint's address and an in-place one scopes them
  // without moving the address (manager/scope.rs), by design.
  ["message", "/ui/e/nope"],
];

async function snap(page: Page): Promise<Snap> {
  return ev(page, () => {
    const main = document.getElementById("main") as HTMLElement;
    const box = (el: Element | null) => {
      if (!el) return "-";
      const b = el.getBoundingClientRect();
      return `x${Math.round(b.left)} w${Math.round(b.width)}`;
    };
    const cs = getComputedStyle(main);
    const head = main.querySelector(":scope > .ds-pg-head, :scope > .ds-page-head, :scope > .page-head");
    const body = main.querySelector(":scope > .ds-pg-body, :scope > .ds-pg-sections");
    const transient = new Set(["page-enter", "is-navigating"]);
    const switcher = document.querySelector("#sidebar .selector__label, #sidebar [data-endpoint-switcher] summary");
    return {
      type: main.getAttribute("data-page-type") || "",
      mainClass: Array.from(main.classList).filter((c) => !transient.has(c)).sort().join(" "),
      main: box(main),
      content: Math.round(main.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight)),
      head: box(head),
      body: box(body),
      active: Array.from(document.querySelectorAll('#sidebar a.nav-item[aria-current="page"]'))
        .map((a) => a.getAttribute("href"))
        .join(","),
      title: document.title,
      bodyClass: Array.from(document.body.classList).filter((c) => c !== "nav-open").sort().join(" "),
      navKey: document.body.getAttribute("data-nav-key") || "",
      endpoint: switcher ? (switcher.textContent || "").replace(/\s+/g, " ").trim() : "",
    };
  });
}

// Not cached: what a fresh load shows depends on the session (the overview's
// sidebar follows the endpoint last worked on), so it is loaded at each step.
let freshTab: Page | null = null;

async function fresh(page: Page, width: number, path: string): Promise<Snap> {
  if (!freshTab) freshTab = await page.context().newPage();
  await freshTab.setViewportSize({ width, height: 1000 });
  await freshTab.goto(BASE + path, { waitUntil: "networkidle" });
  return settled(freshTab);
}

/** The snapshot once the entrance motion is done: two reads 150 ms apart
 *  agree (and match `want`), or four in a row agree on something else. */
async function settled(page: Page, want?: Snap): Promise<Snap> {
  let prev = "";
  let same = 0;
  let last: Snap = {};
  for (let i = 0; i < 30; i++) {
    await page.waitForTimeout(150);
    last = await snap(page);
    const cur = JSON.stringify(last);
    same = cur === prev ? same + 1 : 0;
    prev = cur;
    if (same >= 1 && (!want || cur === JSON.stringify(want))) return last;
    if (same >= 3) return last;
  }
  return last;
}

const here = async (page: Page) => {
  const u = new URL(page.url());
  return u.pathname + u.search;
};
const pathname = async (page: Page) => new URL(page.url()).pathname;

/** page.evaluate that survives a step reloading the document under it. */
async function ev<R, A>(page: Page, fn: (arg: A) => R, arg?: A): Promise<R> {
  for (let i = 0; ; i++) {
    try {
      return await page.evaluate(fn, arg as A);
    } catch (e) {
      if (i >= 5 || !/context was destroyed|navigat/i.test(String(e))) throw e;
      await page.waitForLoadState("load");
    }
  }
}

async function mark(page: Page) {
  await ev(page, () => { (window as unknown as { __navGuard: number }).__navGuard = 1; });
}
async function marked(page: Page): Promise<boolean> {
  return ev(page, () => (window as unknown as { __navGuard?: number }).__navGuard === 1);
}

/** At `path` (a link may add its origin on the way: `return_to`, § 6a). */
async function waitAt(page: Page, path: string) {
  const want = new URL(path, BASE).pathname;
  await expect.poll(() => pathname(page), { timeout: 20_000 }).toBe(want);
  await page.waitForLoadState("networkidle");
}

/** Follow a link the way a user does: a boosted <a> in the shell. */
async function follow(page: Page, path: string) {
  const before = await here(page);
  if (before === path) return;
  // A click that lands while the page's own live refresh is in flight can
  // be dropped by htmx's request sync: click again, as a user would.
  for (let attempt = 0; attempt < 3; attempt++) {
    await page.waitForLoadState("networkidle");
    await page.evaluate((h) => {
      const a = document.createElement("a");
      a.href = h;
      a.hidden = true;
      document.body.appendChild(a);
      (window as unknown as { htmx?: { process(e: Element): void } }).htmx?.process(a);
      a.click();
    }, path);
    const moved = await expect
      .poll(() => here(page), { timeout: 7_000 })
      .not.toBe(before)
      .then(() => true, () => false);
    if (moved) break;
  }
  await expect.poll(() => here(page), { timeout: 1_000 }).not.toBe(before);
  await page.waitForLoadState("networkidle");
}

async function clickTo(page: Page, selector: string): Promise<string> {
  const link = page.locator(selector).first();
  await expect(link, `link ${selector}`).toBeVisible({ timeout: 10_000 });
  const href = new URL((await link.getAttribute("href")) || "", BASE);
  await link.click();
  await waitAt(page, href.pathname);
  return here(page);
}

class Tour {
  problems: string[] = [];
  constructor(private page: Page, private width: number, private name: string) {}

  async start(path: string) {
    await this.page.setViewportSize({ width: this.width, height: 1000 });
    await this.page.goto(BASE + path, { waitUntil: "networkidle" });
    await mark(this.page);
    await this.check(`load ${path}`, false);
  }

  /** Compare the current page with a fresh load of its URL. */
  async check(step: string, inPlace = true) {
    const path = await here(this.page);
    const want = await fresh(this.page, this.width, path);
    const got = await settled(this.page, want);
    const at = `${this.width} ${this.name} — ${step} (${path})`;
    if (inPlace && !(await marked(this.page))) this.problems.push(`${at}: reloaded the document (not in place)`);
    // #2930: no page snapshot (patient data) in localStorage, ever.
    if (await ev(this.page, () => localStorage.getItem("htmx-history-cache") !== null)) {
      this.problems.push(`${at}: htmx-history-cache is in localStorage`);
    }
    for (const k of Object.keys(want)) {
      if (got[k] !== want[k]) this.problems.push(`${at}: ${k} = ${JSON.stringify(got[k])}, fresh load ${JSON.stringify(want[k])}`);
    }
    await mark(this.page);
  }

  async follow(path: string) {
    if ((await here(this.page)) === path) return;
    await follow(this.page, path);
    await this.check(`→ ${path}`);
  }

  async click(selector: string, label: string) {
    const path = await clickTo(this.page, selector);
    await this.check(`click ${label} → ${path}`);
  }

  async back(inPlace = true) {
    const before = await here(this.page);
    await this.page.goBack();
    await expect.poll(() => here(this.page), { timeout: 20_000 }).not.toBe(before);
    await this.page.waitForLoadState("networkidle");
    await this.check("Back", inPlace);
  }

  async forward(inPlace = true) {
    const before = await here(this.page);
    await this.page.goForward();
    await expect.poll(() => here(this.page), { timeout: 20_000 }).not.toBe(before);
    await this.page.waitForLoadState("networkidle");
    await this.check("Forward", inPlace);
  }
}

test.describe("navigation state guard", () => {
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(900_000);

  test.beforeAll(async ({ browser }) => {
    const page = await browser.newPage();
    await signIn(page);
    await seed(page);
    await page.close();
  });

  test.beforeEach(async ({ page }) => {
    freshTab = null;
    await signIn(page);
  });

  test("named sequences: wizard, settings, list → detail → settings, breadcrumb, packages", async ({ page }) => {
    const problems: string[] = [];
    for (const width of WIDTHS) {
      // Overview → New endpoint (the page's own button) → Back → Forward.
      let t = new Tour(page, width, "overview → new endpoint");
      await t.start("/ui");
      await t.click('main a[href="/ui/endpoints/new"]', "New endpoint");
      await t.back();
      await t.forward();
      await t.back();
      problems.push(...t.problems);

      // Overview → endpoint settings → Back → Forward.
      t = new Tour(page, width, "overview → endpoint settings");
      await t.start("/ui");
      await t.follow("/ui/e/twcore/config");
      // The overview's snapshot has the previous endpoint's sidebar: Back
      // reloads it (shell.js), and must still show the fresh page.
      await t.back(false);
      await t.forward();
      problems.push(...t.problems);

      // List → detail → settings through the sidebar.
      t = new Tour(page, width, "list → detail → settings");
      await t.start("/ui/e/default/data/search-parameters");
      await t.follow(`/ui/e/default/data/editor?type=Patient&id=${vars.patient}`);
      await t.click('#sidebar a.nav-item[href="/ui/e/default/config"]', "sidebar Settings");
      await t.back();
      await t.back();
      await t.forward();
      problems.push(...t.problems);

      // Resources workspace → endpoint home through the breadcrumb.
      t = new Tour(page, width, "resources → breadcrumb");
      await t.start("/ui/e/default/data/resources?type=Patient");
      await t.click('main .ds-crumbs a[href="/ui/e/default"], main nav[aria-label] a[href="/ui/e/default"]', "breadcrumb");
      await t.back();
      await t.forward();
      problems.push(...t.problems);

      // IG Packages views (one page, three views) and a wizard next to them.
      t = new Tour(page, width, "packages views");
      await t.start("/ui/packages");
      await t.follow("/ui/packages?view=market");
      await t.follow("/ui/packages?view=jobs");
      await t.follow("/ui/endpoints/new");
      await t.back();
      await t.back();
      await t.back();
      await t.forward();
      problems.push(...t.problems);
    }
    expect(problems, `stale navigation state:\n${problems.join("\n")}`).toEqual([]);
  });

  test("every pair of page types: A → B, Back to A, Forward to B", async ({ page }) => {
    const problems: string[] = [];
    // The wide widths, where the types' widths differed; 1440 is covered by
    // the named sequences.
    for (const width of [1920, 2560]) {
      const t = new Tour(page, width, "pairs");
      await t.start("/ui");
      for (let i = 0; i < BY_TYPE.length; i++) {
        for (let j = i + 1; j < BY_TYPE.length; j++) {
          // Alternate the direction so both A → B and B → A are walked.
          const [a, b] = (i + j) % 2 ? [BY_TYPE[i][1], BY_TYPE[j][1]] : [BY_TYPE[j][1], BY_TYPE[i][1]];
          await t.follow(a);
          await t.follow(b);
          // Back across sidebars (endpoint ↔ console) may reload the
          // document; it must still show the fresh page.
          await t.back(false);
          await t.forward(false);
        }
      }
      problems.push(...t.problems);
    }
    expect(problems, `stale navigation state:\n${problems.join("\n")}`).toEqual([]);
  });

  test("Back / Forward restore every page type in place, with no htmx snapshot", async ({ page }) => {
    // htmx keeps no history cache (#2930), so each step below is a history
    // miss the shell fetches and swaps in place (shell.js restoreFromServer):
    // the document must survive every Back and Forward (the window marker),
    // across sidebars too, and localStorage must hold no snapshot.
    const problems: string[] = [];
    const t = new Tour(page, 1440, "history miss");
    await t.start("/ui");
    const steps = BY_TYPE.map(([, path]) => path);
    for (const path of steps) await t.follow(path);
    for (let i = 0; i < steps.length; i++) await t.back();
    for (let i = 0; i < steps.length; i++) await t.forward();
    const documents = await ev(page, () => performance.getEntriesByType("navigation").length);
    if (documents !== 1) problems.push(`history miss: ${documents} document navigations (want 1)`);
    problems.push(...t.problems);
    expect(problems, `stale navigation state:\n${problems.join("\n")}`).toEqual([]);
  });

  test("back/forward cache: an in-place page left by a full load comes back as itself", async ({ page }) => {
    await page.addInitScript(() => {
      window.addEventListener("pageshow", (e) => {
        (window as unknown as { __persisted: boolean }).__persisted = e.persisted;
      });
    });
    const problems: string[] = [];
    let restored = 0;
    for (const width of WIDTHS) {
      const t = new Tour(page, width, "bfcache");
      await t.start("/ui");
      await t.click('main a[href="/ui/endpoints/new"]', "New endpoint");
      // Leave with a full document load, then come back.
      await page.goto(BASE + "/ui/about", { waitUntil: "networkidle" });
      await mark(page);
      await page.goBack();
      await waitAt(page, "/ui/endpoints/new");
      if (await ev(page, () => (window as unknown as { __persisted?: boolean }).__persisted === true)) restored++;
      await t.check("Back from a full load", false);
      // And Back once more: the overview, restored in place.
      await t.back(false);
      await t.forward(false);
      problems.push(...t.problems);
    }
    expect(problems, `stale navigation state:\n${problems.join("\n")}`).toEqual([]);
    test.info().annotations.push({ type: "bfcache", description: `${restored} of ${WIDTHS.length} Back steps came from the back/forward cache` });
  });
});
