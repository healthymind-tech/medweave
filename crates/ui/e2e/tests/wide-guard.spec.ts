import { test, expect, type Page } from "@playwright/test";
import { BASE, ROUTES, routePath, seed, signIn, type PageType } from "../pages/manager-routes";

// Wide-screen guard (DESIGN.md § 4c "Large monitors").
//
// At 1920 and 2560 px (3440 for the Resources workspace and the overview),
// on every route of the manager inventory:
//   fluid types    List / Detail / Dashboard / Settings / Wizard: main fills
//                  the viewport beside the sidebar (no cap, no centring) and
//                  the page head and body fill main's content box — a wide
//                  table never sits under a narrow head or next to blank
//                  margins, a form lays its fields out in columns instead of
//                  narrowing the page;
//   message        main is fluid too; the head and the one card are a
//                  centred column of --ds-dialog-md (720 px);
//   tables         no .ds-table-wrap scrolls sideways unless ALLOW says why;
//                  the Resources results table (rich Patients, the default
//                  _summary view) never may;
//   dialogs        an lg / xl dialog is wider than the md cap (720 px), md /
//                  sm keep theirs.
//
// Runs against the manager leg (HFS_E2E_MANAGER_BASE_URL), like the other
// route guards.

const FLUID: PageType[] = ["list", "detail", "dashboard", "settings", "wizard"];
const MESSAGE_W = 720;
const DIALOG_MD = 720;
const TOL = 1.5;

// Justified horizontal scrollers at ≥ 1920: "<route>|<scroller label>" → why.
// The Resources results table must never be listed here.
const ALLOW: Record<string, string> = {};

const RESOURCES = "/ui/e/default/data/resources?type=Patient";
const EXTRA_WIDE = new Set(["/ui", RESOURCES]);

async function measure(page: Page) {
  return page.evaluate(() => {
    const main = document.querySelector("main#main") as HTMLElement;
    const side = document.querySelector("aside.sidebar, #sidebar") as HTMLElement | null;
    const cs = getComputedStyle(main);
    const mr = main.getBoundingClientRect();
    const w = (sel: string) => {
      const el = main.querySelector(sel);
      return el ? el.getBoundingClientRect().width : NaN;
    };
    const x = (sel: string) => {
      const el = main.querySelector(sel);
      return el ? el.getBoundingClientRect().left : NaN;
    };
    const scrollers = Array.from(document.querySelectorAll(".ds-table-wrap"))
      .filter((el) => (el as HTMLElement).offsetParent && !el.closest("dialog"))
      .filter((el) => el.scrollWidth > el.clientWidth + 1)
      .map((el) => `${el.getAttribute("aria-label") || el.closest("[id]")?.id || "?"} (${el.scrollWidth} > ${el.clientWidth})`);
    return {
      type: main.getAttribute("data-page-type") || "",
      vw: document.documentElement.clientWidth,
      sideRight: side ? side.getBoundingClientRect().right : 0,
      main: {
        x: mr.left, w: mr.width,
        content: main.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight),
        contentX: mr.left + main.clientLeft + parseFloat(cs.paddingLeft),
      },
      headX: x(":scope > .ds-pg-head"),
      head: w(":scope > .ds-pg-head"),
      body: w(":scope > .ds-pg-body"),
      scrollers,
    };
  });
}

// Patients with the long, JSON-ish values the results table truncates.
async function richPatients(page: Page): Promise<string[]> {
  const ids: string[] = [];
  for (let i = 0; i < 3; i++) {
    const res = await page.request.post(BASE + "/Patient", {
      headers: { "Content-Type": "application/fhir+json" },
      data: JSON.stringify({
        resourceType: "Patient", active: true,
        identifier: [{ use: "official", type: { coding: [{ system: "http://terminology.hl7.org/CodeSystem/v2-0203", code: "NI" }] }, system: "http://www.moi.gov.tw", value: `W${123456780 + i}` }],
        name: [{ family: `Wide${i}`, given: ["Guard"] }],
        telecom: [{ system: "phone", value: `0912${345670 + i}`, use: "mobile" }, { system: "email", value: `wide${i}@example.org` }],
        gender: "female", birthDate: "1970-01-0" + (i + 1),
        address: [{ use: "home", type: "both", line: [`${i + 1} Meadow Street`, "Apt 3"], city: "Taipei", postalCode: "100", country: "TW" }],
        maritalStatus: { coding: [{ system: "http://terminology.hl7.org/CodeSystem/v3-MaritalStatus", code: "M" }] },
        communication: [{ language: { coding: [{ system: "urn:ietf:bcp:47", code: "zh-TW" }] }, preferred: true }],
      }),
    });
    const body = await res.json().catch(() => ({}));
    if (body.id) ids.push(body.id);
  }
  return ids;
}

test.describe("wide-screen guard", () => {
  test.describe.configure({ mode: "serial" });
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(900_000);

  test("console pages are fluid, a message is one centred card, tables fit", async ({ page }) => {
    await signIn(page);
    await seed(page);
    const created = await richPatients(page);
    const problems: string[] = [];
    try {
      for (const width of [1920, 2560, 3440]) {
        await page.setViewportSize({ width, height: 1000 });
        for (const [type, raw] of ROUTES) {
          if (width === 3440 && !EXTRA_WIDE.has(raw)) continue;
          const path = routePath(raw);
          await page.goto(BASE + path, { waitUntil: "networkidle" });
          if (raw === RESOURCES) {
            await page.locator("#query-results:not([hidden]) tbody tr").first().waitFor({ timeout: 20_000 });
          }
          await page.waitForTimeout(200);
          const at = (msg: string) => problems.push(`${width} ${path} [${type}]: ${msg}`);
          const m = await measure(page).catch(() => null);
          if (!m) { at("cannot measure"); continue; }
          if (m.type !== type) { at(`data-page-type="${m.type}"`); continue; }
          const room = m.vw - m.sideRight;
          if (FLUID.includes(type)) {
            if (m.main.w < room - TOL) at(`main ${m.main.w.toFixed(0)} px of ${room.toFixed(0)} beside the sidebar (capped?)`);
            if (Math.abs(m.head - m.main.content) > TOL) at(`head ${m.head.toFixed(0)} ≠ content ${m.main.content.toFixed(0)}`);
            if (Math.abs(m.body - m.main.content) > TOL) at(`body ${m.body.toFixed(0)} ≠ content ${m.main.content.toFixed(0)}`);
          } else if (type === "message") {
            if (m.main.w < room - TOL) at(`main ${m.main.w.toFixed(0)} px of ${room.toFixed(0)} beside the sidebar (capped?)`);
            const want = Math.min(MESSAGE_W, m.main.content);
            if (Math.abs(m.head - want) > TOL) at(`message head ${m.head.toFixed(0)} ≠ ${want}`);
            const left = m.headX - m.main.contentX;
            const right = m.main.content - left - m.head;
            if (Math.abs(left - right) > TOL) at(`message column not centred (${left.toFixed(0)} | ${right.toFixed(0)})`);
          }
          for (const s of m.scrollers) {
            const label = s.replace(/ \(.*$/, "");
            if (raw !== RESOURCES && ALLOW[`${raw}|${label}`]) continue;
            at(`table scrolls sideways: ${s}`);
          }
        }
      }
    } finally {
      for (const id of created) await page.request.delete(`${BASE}/Patient/${id}`).catch(() => {});
    }
    expect(problems, `wide-screen violations:\n${problems.join("\n")}`).toEqual([]);
  });

  test("dialogs are sized by content: lg / xl grow on a wide screen, sm / md stay compact", async ({ page }) => {
    await signIn(page);
    await page.setViewportSize({ width: 1920, height: 1000 });
    const widthOf = async (path: string, id: string) => {
      await page.goto(BASE + path, { waitUntil: "networkidle" });
      return page.evaluate((dialogId) => {
        const d = document.getElementById(dialogId) as HTMLDialogElement;
        d.showModal();
        const w = d.getBoundingClientRect().width;
        d.close();
        return { w, size: (d.className.match(/ds-dialog--(md|lg|xl)/) || [])[1] || "sm" };
      }, id);
    };
    const packages = "/ui/e/default/data/packages";
    const wizard = await widthOf(packages, "pkg-wizard");
    expect(wizard.size).toBe("xl");
    expect(wizard.w).toBeGreaterThan(DIALOG_MD + 200);
    const install = await widthOf(packages, "pkg-install-dialog");
    expect(install.size).toBe("lg");
    expect(install.w).toBeGreaterThan(DIALOG_MD);
    expect(wizard.w).toBeGreaterThan(install.w);
    const md = await widthOf("/ui/e/default/data/validation-scan", "vscan-start-dialog");
    expect(md.size).toBe("md");
    expect(md.w).toBeLessThanOrEqual(DIALOG_MD + TOL);
    // A short form stays at the sm width.
    const sm = await widthOf("/ui/tenants", "tenants-add-dialog");
    expect(sm.size).toBe("sm");
    expect(sm.w).toBeLessThanOrEqual(480 + TOL);
  });
});
