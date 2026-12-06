import { test, expect, type Page } from "@playwright/test";

// The list-and-editor workspace on the page templates (workspace.js,
// DESIGN.md § 6): the rail in the template's rail slot collapses to a strip
// and back (remembered: localStorage hfs-ws-rail), and the SQL on FHIR
// editor / guided-form pairing has a draggable split (hfs-ws-split, the
// editor's share in %) that survives a reload. Runs against the manager leg
// (HFS_E2E_MANAGER_BASE_URL, see page-templates.spec.ts).

const BASE = process.env.HFS_E2E_MANAGER_BASE_URL || "http://127.0.0.1:8090";
const PASSWORD = process.env.HFS_E2E_ADMIN_PASSWORD || "e2e-breakglass-local-1";

async function signIn(page: Page) {
  const res = await page.request.post(BASE + "/ui/login/local", {
    form: { username: "admin", password: PASSWORD, next: "/ui" },
    headers: { Origin: BASE },
    maxRedirects: 0,
  });
  expect([302, 303]).toContain(res.status());
}

const width = (page: Page, sel: string) =>
  page.locator(sel).first().evaluate((el) => Math.round(el.getBoundingClientRect().width));

test.describe("workspace rail and split", () => {
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");

  test("the Compartments rail collapses to a strip, expands, and remembers it", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await signIn(page);
    await page.goto(BASE + "/ui/e/default/data/compartments", { waitUntil: "networkidle" });
    await expect(page.locator(".ds-pg-list[data-ws].ds-ws-ready")).toHaveCount(1);
    const rail = ".ds-pg-list[data-ws] > .ds-pg-list__rail";
    const open = await width(page, rail);
    expect(open).toBeGreaterThan(200);
    const cardOpen = await width(page, ".ds-pg-list__card");
    await page.locator(`${rail} [data-rail-toggle]`).click();
    await expect.poll(() => width(page, rail)).toBeLessThan(60);
    expect(await page.evaluate(() => localStorage.getItem("hfs-ws-rail"))).toBe("collapsed");
    // The list card takes the room the rail gave up.
    expect(await width(page, ".ds-pg-list__card")).toBeGreaterThan(cardOpen + open - 80);
    await page.reload({ waitUntil: "networkidle" });
    await expect.poll(() => width(page, rail)).toBeLessThan(60);
    await page.locator(`${rail} [data-rail-toggle]`).click();
    await expect.poll(() => width(page, rail)).toBeGreaterThan(200);
    await page.reload({ waitUntil: "networkidle" });
    await expect.poll(() => width(page, rail)).toBeGreaterThan(200);
  });

  test("the SQL on FHIR editor / form split drags and survives a reload", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await signIn(page);
    await page.goto(BASE + "/ui/e/default/data/sql/view-definitions?vd=new", { waitUntil: "networkidle" });
    // The artifact rail sits in the template's rail slot, at the List rail's x.
    const railBox = await page.locator(".ds-pg-list[data-ws] > .ds-pg-list__rail").boundingBox();
    expect(railBox).not.toBeNull();
    expect(Math.round(railBox!.x)).toBe(280);
    const handle = page.locator("#vd-editor-grid > .ds-ws-split");
    await expect(handle).toBeVisible();
    const editor = "#vd-editor-grid > .ds-card:not(.ds-editor-form)";
    const before = await width(page, editor);
    const box = (await handle.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + 40);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + 160, box.y + 40, { steps: 8 });
    await page.mouse.up();
    await expect.poll(() => width(page, editor)).toBeGreaterThan(before + 100);
    const stored = Number(await page.evaluate(() => localStorage.getItem("hfs-ws-split")));
    expect(stored).toBeGreaterThan(50);
    const after = await width(page, editor);
    await page.reload({ waitUntil: "networkidle" });
    await expect.poll(async () => Math.abs((await width(page, editor)) - after)).toBeLessThan(12);
    // Keyboard: the separator moves with the arrow keys too.
    await handle.focus();
    await page.keyboard.press("ArrowLeft");
    await page.keyboard.press("ArrowLeft");
    await expect.poll(() => width(page, editor)).toBeLessThan(after);
  });
});
