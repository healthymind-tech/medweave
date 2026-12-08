import { test, expect } from "@playwright/test";
import { BASE, ROUTES, routePath, seed, signIn } from "../pages/manager-routes";
import { WHITESPACE, measureWhitespace } from "../pages/whitespace";

// Whitespace guard (DESIGN.md § 4b "No sparse columns, no empty regions").
//
// On every console route, at 1440 and 1024 px wide, and on large monitors
// (1920 and 2560, DESIGN.md § 4c):
//   - a column that shares its row with another fills ≥ 40 % of the row
//     height with content (else it belongs in the head bar, a dropdown or a
//     collapsible panel);
//   - no empty rectangle ≥ 240 × 240 px inside main, from the page head to
//     the last content (the footer and deliberate empty states excluded).
//     The bound is a share of the content column (240 of the 1128 px column
//     at 1440): on a wider column it scales with it, so a fluid page is held
//     to the same proportions, not to a fixed pixel count.
//   - in a settings form grid of two or more columns, every row of fields
//     fills at least half the row (no lone field leaving two thirds empty).
// Content is measured, not boxes: a stretched card is not content.
//
// Runs against the manager leg (HFS_E2E_MANAGER_BASE_URL), like the
// page-template guard, so every route of the inventory exists.

// Justified exceptions: "<path>|<kind>" → why. Keep this list short.
const ALLOW: Record<string, string> = {
  "/ui/idp/main/clients|empty-region":
    "the new-app scope builder is a per-type table whose Scope column shows a dash until a permission is picked; the room is the column's, filled by interaction",
  "/ui/idp/main/settings|empty-region":
    "the SMART capability groups (five fieldsets of two to four checks) flow in balanced columns and a group never splits across columns, so on a fluid 1920 / 2560 settings page the shortest column ends early; the room belongs to the groups, not to the layout",
};

// Local iteration only: WS_ONLY=<regex> limits the sweep to matching paths.
const ONLY = process.env.WS_ONLY ? new RegExp(process.env.WS_ONLY) : null;

test.describe("whitespace guard", () => {
  test.describe.configure({ mode: "serial" });
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(1_800_000);

  test("no sparse columns and no large empty regions on any route", async ({ page }) => {
    await signIn(page);
    await seed(page);
    const problems: string[] = [];
    for (const width of [1440, 1024, 1920, 2560]) {
      await page.setViewportSize({ width, height: 900 });
      for (const [type, raw] of ROUTES) {
        if (type === "message" || type === "auth") continue;
        const path = routePath(raw);
        if (ONLY && !ONLY.test(path)) continue;
        await page.goto(BASE + path, { waitUntil: "networkidle" });
        // Client-hydrated panels (editor, workbenches) settle after load.
        await page.waitForTimeout(300);
        const column = await page.evaluate(() => {
          const m = document.querySelector("main#main") as HTMLElement;
          const cs = getComputedStyle(m);
          return m.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
        });
        const limits = { ...WHITESPACE, maxEmpty: Math.round(WHITESPACE.maxEmpty * Math.max(1, column / 1128)) };
        for (const f of await measureWhitespace(page, limits)) {
          if (ALLOW[`${raw}|${f.kind}`]) continue;
          problems.push(`${width} ${path} [${type}] ${f.kind}: ${f.detail}`);
        }
      }
    }
    expect(problems, `whitespace violations:\n${problems.join("\n")}`).toEqual([]);
  });
});
