import { test, expect } from "@playwright/test";
import { MANAGER_BASE, MANAGER_ROUTES, fill, seed, signIn } from "../pages/manager";

// Geometry guard (DESIGN.md § 3 and § 4a). On every console route, at 1440,
// 768 and 390 px:
//   - no clipped text: a text box that hides its overflow (overflow hidden /
//     clip) must not be wider or taller than its box unless it says so
//     (text-overflow: ellipsis, or a line clamp);
//   - composite controls keep their children centred: segmented and route-tab
//     items on their track's vertical centre, a badge's or a button's icon on
//     the label's centre, a progress meter fully inside its box;
//   - rows of a table with a visible header render as table rows.
// Runs against the manager leg (hm-ui.yml), must pass.

const WIDTHS = [1440, 768, 390];
const TOL = 1.5;

test.describe("geometry guard", () => {
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.setTimeout(900_000);

  test("no clipped text and centred composite children on every route", async ({ page }) => {
    await signIn(page);
    const vars = await seed(page);
    const problems: string[] = [];
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      for (const raw of MANAGER_ROUTES) {
        const path = fill(raw, vars);
        await page.goto(MANAGER_BASE + path, { waitUntil: "networkidle" });
        const found = await page.evaluate((TOL) => {
          const out: string[] = [];
          const vis = (el: Element) => {
            const r = el.getBoundingClientRect();
            const cs = getComputedStyle(el);
            // checkVisibility: also false inside a closed <details> (content-visibility).
            return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none" && !el.closest("[hidden], dialog:not([open])")
              && el.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true });
          };
          const name = (el: Element) =>
            `${el.tagName.toLowerCase()}${el.id ? "#" + el.id : ""}.${Array.from(el.classList).slice(0, 2).join(".")} “${(el.textContent || "").trim().replace(/\s+/g, " ").slice(0, 30)}”`;
          const mid = (r: DOMRect) => r.top + r.height / 2;
          // Clipped text: elements that own text and hide overflow.
          document.querySelectorAll("main *, header.topbar *").forEach((el) => {
            const own = Array.from(el.childNodes).some((n) => n.nodeType === 3 && (n.textContent || "").trim());
            if (!own || !vis(el)) return;
            if (el.closest(".visually-hidden, .ds-visually-hidden, .skip-link")) return;
            if (el.closest(".cm-editor, pre, .ds-table-wrap, .ds-table-wrap, [data-ds-overflow], .ds-segmented, .ds-route-tabs, .ds-scroll-x")) return;
            const cs = getComputedStyle(el);
            const h = el as HTMLElement;
            // A 1 × 1 clipped box is the visually-hidden pattern (screen-reader text).
            if (h.clientWidth <= 1 && h.clientHeight <= 1) return;
            if ((cs.overflowX === "hidden" || cs.overflowX === "clip") && h.scrollWidth > h.clientWidth + 1 && cs.textOverflow !== "ellipsis") {
              out.push(`clipped (x ${h.scrollWidth}>${h.clientWidth}): ${name(el)}`);
            }
            const clamp = cs.getPropertyValue("-webkit-line-clamp");
            if ((cs.overflowY === "hidden" || cs.overflowY === "clip") && h.scrollHeight > h.clientHeight + 2 && (!clamp || clamp === "none")) {
              out.push(`clipped (y ${h.scrollHeight}>${h.clientHeight}): ${name(el)}`);
            }
          });
          // Table rows stay table rows: a row class carrying a list-era layout
          // (display: flex/grid on a <tr>) pulls its cells out of the header's
          // columns (IG Packages recent jobs, 2026-12-07). Stacked phone tables
          // hide their header and may lay rows out as blocks.
          document.querySelectorAll("main table").forEach((t) => {
            const head = t.querySelector("thead");
            if (!head || !vis(head) || !vis(t)) return;
            // A stacked table on a phone hides its header visually (clipped
            // to 1 px, still in the accessibility tree) and its rows become cards.
            const hr = head.getBoundingClientRect();
            if (t.classList.contains("ds-table--stack") && (hr.height <= 2 || hr.width <= 2)) return;
            t.querySelectorAll(":scope > tbody > tr").forEach((tr) => {
              if (!vis(tr)) return;
              const d = getComputedStyle(tr).display;
              if (d !== "table-row") out.push(`table row not a table-row (display: ${d}): ${name(tr)}`);
            });
          });
          // Segmented and route-tab items centred on their track.
          document.querySelectorAll(".ds-segmented, .ds-route-tabs").forEach((track) => {
            if (!vis(track)) return;
            const tr = track.getBoundingClientRect();
            const cs = getComputedStyle(track);
            const inner = { top: tr.top + parseFloat(cs.paddingTop) + parseFloat(cs.borderTopWidth), bottom: tr.bottom - parseFloat(cs.paddingBottom) - parseFloat(cs.borderBottomWidth) };
            track.querySelectorAll(":scope > a, :scope > button").forEach((item) => {
              if (!vis(item)) return;
              const r = item.getBoundingClientRect();
              if (track.classList.contains("ds-segmented") && Math.abs(r.top - inner.top - (inner.bottom - r.bottom)) > TOL) {
                out.push(`segment off-centre (${(r.top - inner.top).toFixed(1)} vs ${(inner.bottom - r.bottom).toFixed(1)}): ${name(item)}`);
              }
              // The item's label sits on the item's centre.
              const label = Array.from(item.childNodes).find((n) => n.nodeType === 3 && (n.textContent || "").trim());
              if (label) {
                const range = document.createRange();
                range.selectNodeContents(label);
                const lr = range.getBoundingClientRect();
                if (lr.height && Math.abs(mid(lr) - mid(r)) > TOL) out.push(`label off-centre in ${name(item)}`);
              }
            });
          });
          // Icons centred in badges and buttons.
          document.querySelectorAll("main .ds-badge svg, main .ds-btn svg, main .ds-btn svg").forEach((svg) => {
            const host = svg.closest(".ds-badge, .ds-btn, .ds-btn")!;
            if (!vis(svg) || !vis(host)) return;
            const a = svg.getBoundingClientRect();
            const b = host.getBoundingClientRect();
            if (Math.abs(mid(a) - mid(b)) > TOL) out.push(`icon off-centre (${(mid(a) - mid(b)).toFixed(1)}px): ${name(host)}`);
          });
          // Progress meters fully inside their box.
          document.querySelectorAll("main progress").forEach((p) => {
            if (!vis(p)) return;
            const r = p.getBoundingClientRect();
            let anc = p.parentElement;
            while (anc && anc !== document.body) {
              const cs = getComputedStyle(anc);
              if (cs.overflow !== "visible" || cs.overflowY !== "visible") {
                const ar = anc.getBoundingClientRect();
                if (r.top < ar.top - TOL || r.bottom > ar.bottom + TOL) { out.push(`progress clipped by ${name(anc)}`); break; }
              }
              anc = anc.parentElement;
            }
            if (r.height < 4) out.push(`progress ${r.height}px tall`);
          });
          return out;
        }, TOL);
        for (const f of found) problems.push(`${width} ${path}: ${f}`);
      }
    }
    expect(problems, problems.join("\n")).toEqual([]);
  });
});
