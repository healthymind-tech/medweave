import { test, expect, type Page } from "@playwright/test";
import { BASE, ROUTES, routePath, seed, signIn } from "../pages/manager-routes";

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
//   settings    every section is a header row over full-width fields, all
//               sections' titles on one x
//   dashboard   KPI tiles ≤ 96 px tall, one row
// plus "no route without a page type": every route listed here and every
// sidebar / route-tab link reachable from them declares one.
//
// Runs against the manager leg: HFS_E2E_MANAGER=1 node boot.mjs (see
// .github/workflows/hm-ui.yml), base URL HFS_E2E_MANAGER_BASE_URL.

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
    // Settings sections: header row (.ds-settings__intro) over the body,
    // both spanning the section card.
    const sections = Array.from(main.querySelectorAll(".ds-pg-sections .ds-settings")).filter(vis).map((sec) => {
      const r = sec.getBoundingClientRect();
      const head = sec.querySelector(":scope > .ds-settings__intro")?.getBoundingClientRect();
      const body = sec.querySelector(":scope > .ds-settings__body")?.getBoundingClientRect();
      const title = sec.querySelector(":scope > .ds-settings__intro > .ds-settings__title")?.getBoundingClientRect();
      // The card's padding box: header row and body sit inside its border.
      return {
        x: r.left + sec.clientLeft, w: sec.clientWidth,
        head: head ? { x: head.left, w: head.width, bottom: head.bottom } : null,
        body: body ? { x: body.left, w: body.width, top: body.top } : null,
        titleX: title ? title.left : NaN,
      };
    });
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
      sections,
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

    const problems: string[] = [];
    const near = (a: number, b: number) => Math.abs(a - b) <= G.tol;
    for (const [want, raw] of ROUTES) {
      const path = routePath(raw);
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
      // One content width for every type; a message centres its head and
      // card in it at --ds-dialog-md (DESIGN.md § 4c).
      const inner = m.main.w - m.main.padL - m.main.padR;
      const width = want === "message" ? Math.min(720, inner) : inner;
      const left = m.main.x + m.main.padL + (inner - width) / 2;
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
        if (!m.sections.length) at("no settings sections");
        for (const sec of m.sections) {
          if (!sec.head || !sec.body) { at("settings section without header row / body"); continue; }
          if (!near(sec.head.x, sec.x) || !near(sec.head.w, sec.w)) at(`settings header row not spanning its card (x ${sec.head.x}, w ${sec.head.w})`);
          if (!near(sec.body.x, sec.x) || !near(sec.body.w, sec.w)) at(`settings fields not spanning the card width (x ${sec.body.x}, w ${sec.body.w})`);
          if (sec.body.top < sec.head.bottom - G.tol) at("settings fields beside the header instead of below it");
        }
        const titleXs = [...new Set(m.sections.map((sec) => Math.round(sec.titleX)))];
        if (titleXs.length > 1) at(`settings titles at ${titleXs}`);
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
