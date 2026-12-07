import { test, expect } from "../pages/fixtures";

// The Subscriptions operator page (#580), read-only. The e2e server enables
// the engine with nothing registered, so this drives the advertised-but-empty
// state: the four cards at zero, the empty table, and the link-based sort.
// The populated table (rows, chips, streaks, ordering) is covered in Rust
// with an injected provider (crates/ui/tests/subscriptions_http.rs).
//
// CI builds hfs with the `subscriptions` feature; a local binary built with
// plain defaults compiles the engine out, so the live-state tests skip on the
// unavailable state rather than failing the local run. The nav entry and the
// explained off state are engine-independent (#767) and never skip.
test.beforeEach(async ({ page }) => {
  await page.goto("/ui/subscriptions", { waitUntil: "networkidle" });
});

test("the sidebar always links the page, engine or no engine", async ({ chrome }) => {
  await chrome.sidebar.hover();
  const link = chrome.navLink("/ui/subscriptions");
  await expect(link).toBeVisible();
  await expect(link).toHaveAttribute("aria-current", "page");
});

test("with the engine off, the page names the switch and build feature", async ({ page }) => {
  const unavailable = await page.locator(".ds-alert", { hasText: "HFS_SUBSCRIPTIONS_ENABLED" }).count();
  test.skip(unavailable === 0, "engine enabled on this server");
  await expect(page.locator(".ds-alert", { hasText: "HFS_SUBSCRIPTIONS_ENABLED" })).toContainText("HFS_SUBSCRIPTIONS_ENABLED=true");
  await expect(page.locator(".ds-alert", { hasText: "HFS_SUBSCRIPTIONS_ENABLED" })).toContainText("--features subscriptions");
});

test("the page renders its cards and empty table when the engine is on", async ({ page }) => {
  const unavailable = await page.locator(".ds-alert", { hasText: "HFS_SUBSCRIPTIONS_ENABLED" }).count();
  test.skip(unavailable > 0, "hfs built without the subscriptions feature");
  await expect(page.locator("h1.ds-page-head__title")).toHaveText(/subscriptions/i);
  await expect(page.locator(".ds-kpi")).toHaveCount(4);
  await expect(page.locator(".ds-kpi .ds-kpi__value").first()).toHaveText("0");
  await expect(page.locator(".ds-table__empty")).toBeVisible();
});

test("the sort control works as plain links", async ({ page }) => {
  const unavailable = await page.locator(".ds-alert", { hasText: "HFS_SUBSCRIPTIONS_ENABLED" }).count();
  test.skip(unavailable > 0, "hfs built without the subscriptions feature");
  await page.locator(".ds-subs-sort summary").click();
  await page.locator('.ds-subs-sort a[href*="sort=sent"]').click();
  await expect(page).toHaveURL(/sort=sent/);
  await expect(page.locator(".ds-subs-sort summary")).toContainText(/most sent/i);
});
