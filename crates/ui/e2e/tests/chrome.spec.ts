import { test, expect } from "../pages/fixtures";
import {
  assertLanguageRoundTrip,
  assertMenuShape,
  type MenuContext,
} from "../pages/user-menu";

// The persistent chrome: the sidebar. Expanded by default from 1280 px,
// a fixed 64 px icon rail below (or when the reader collapses it with the
// sidebar toggle, Ctrl B; the choice persists). The rail never expands on
// hover or focus.

test("the collapsed sidebar is a 64 px rail that never moves on hover", async ({ page, chrome }) => {
  // Below 1280 px the sidebar starts collapsed (theme-boot sets
  // data-sb="collapsed" with data-sb-auto). The collapsed rail is a fixed
  // 64 px strip: hovering it changes no geometry (the layout_css test
  // collapsed_sidebar_is_a_64px_rail_that_never_moves_on_hover pins the
  // CSS); the sidebar toggle (Ctrl B) is how it expands.
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto("/ui", { waitUntil: "networkidle" });
  await page.mouse.move(800, 400);
  await expect(page.locator("html")).toHaveAttribute("data-sb", "collapsed");
  await expect.poll(async () => (await chrome.sidebar.boundingBox())?.width).toBeLessThan(100);

  await chrome.sidebar.hover();
  await page.waitForTimeout(400);
  expect((await chrome.sidebar.boundingBox())?.width).toBeLessThan(100);
  const main = await page.locator(".pane").boundingBox();
  expect(main && main.x).toBeGreaterThan(60);
  expect(main && main.x).toBeLessThan(120);
});

test("keyboard focus inside the collapsed rail does not reflow it", async ({ page, chrome }) => {
  await page.setViewportSize({ width: 1024, height: 768 });
  await page.goto("/ui", { waitUntil: "networkidle" });
  await page.mouse.move(800, 400);
  await chrome.navLink("/ui/resources").focus();
  await expect(chrome.navLink("/ui/resources")).toBeFocused();
  await page.waitForTimeout(400);
  expect((await chrome.sidebar.boundingBox())?.width).toBeLessThan(100);
});

test("the retired [data-toggle-nav] hook is gone (the sidebar toggle is the Ctrl B control)", async ({ page }) => {
  await page.goto("/ui", { waitUntil: "networkidle" });
  await expect(page.locator("[data-toggle-nav]")).toHaveCount(0);
});

test("the Batch & Data section lists Import and Export", async ({ page, chrome }) => {
  await page.goto("/ui", { waitUntil: "networkidle" });
  await chrome.sidebar.hover();
  await expect(chrome.navLink("/ui/bulk-import")).toBeVisible();
  await expect(chrome.navLink("/ui/bulk-export")).toBeVisible();
});

test("SQL on FHIR is its own section with four navigable children", async ({
  page,
  chrome,
}) => {
  // #649: the former coming-soon placeholder inside Batch & Data became a
  // top-level section whose every child is a real route. The job-id lookup
  // form that used to round the section out to five is retired (#835): its
  // nav entry is gone and `/ui/sql/files` now just redirects to the list.
  await page.goto("/ui", { waitUntil: "networkidle" });
  await chrome.sidebar.hover();
  for (const href of [
    "/ui/sql/view-definitions",
    "/ui/sql/queries",
    "/ui/sql/views",
    "/ui/sql/export",
  ]) {
    await expect(chrome.navLink(href)).toBeVisible();
  }
  await expect(page.locator(".nav-item--soon")).toHaveCount(0);
  await expect(chrome.navLink("/ui/sql/files")).toHaveCount(0);
});

// The account menu (#725). Until #799 it had NO coverage in this project at
// all — only the `nojs` ring touched it — so a JS-enabled regression (a stray
// script closing the disclosure, a panel that never paints) went unnoticed.
// The assertions live in `pages/user-menu.ts` and are shared byte-for-byte
// with the HTS suite, because both products render one shared template.
const HFS_MENU: MenuContext = {
  langCookie: "hfs_lang",
  home: "/ui",
  favicon: "/ui/assets/brand/favicon.ico",
};

test("the topbar account menu carries the identity card and the language segment", async ({
  page,
}) => {
  await page.goto("/ui", { waitUntil: "networkidle" });
  await assertMenuShape(page, expect, HFS_MENU);
});

test("the account menu switches language and persists it in the hfs_lang cookie", async ({
  page,
}) => {
  await assertLanguageRoundTrip(page, expect, HFS_MENU);
});

// #1560: the bearer-only notice belongs to the auth legs; with authentication
// off the shell carries no such notice.
test("no sign-in notice when authentication is off", async ({ page }) => {
  await page.goto("/ui", { waitUntil: "networkidle" });
  await expect(page.locator("#auth-bearer-only")).toHaveCount(0);
});

// #1676: on a 1366x768 laptop every entry of the resting rail is on screen,
// none clipped at the bottom edge, so the rail does not hide pages below
// the fold.
test("every rail entry fits a 768 px high screen", async ({ page }) => {
  await page.setViewportSize({ width: 1366, height: 768 });
  await page.goto("/ui", { waitUntil: "networkidle" });
  await page.mouse.move(800, 400);
  const items = page.locator(".sidebar .nav-item");
  const count = await items.count();
  expect(count).toBeGreaterThan(10);
  for (let i = 0; i < count; i++) {
    const box = await items.nth(i).boundingBox();
    expect(box, `rail entry ${i} has a box`).not.toBeNull();
    expect(box!.y + box!.height, `rail entry ${i} ends inside the viewport`).toBeLessThanOrEqual(768);
  }
  const rail = await page.locator(".sidebar").evaluate((s) => s.scrollHeight - s.clientHeight);
  expect(rail).toBeLessThanOrEqual(0);
});
