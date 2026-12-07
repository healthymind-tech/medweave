import { test, expect } from "@playwright/test";
import { MANAGER_BASE, MANAGER_ROUTES, fill, seed, signIn } from "../pages/manager";

// The 360 px guard (DESIGN.md § 4a "Mobile & touch"). On a 360 × 780 phone
// with a coarse pointer (isMobile + hasTouch: `@media (pointer: coarse)`
// matches), every console route of the manager leg must have:
//   - no horizontal page scroll;
//   - 16 px text in every text input, select and textarea (iOS never zooms);
//   - interactive targets at least 40 px tall and wide (inline links inside a
//     sentence are exempt, as in WCAG 2.5.8; a checkbox / radio counts its
//     label as the hit area);
//   - no text below 12 px.
// Runs against the manager leg (hm-ui.yml), must pass.

const MIN_TARGET = 40;
const MIN_INPUT_FONT = 16;
const MIN_TEXT = 12;
const TOL = 0.5;

test.describe("mobile guard (360 px, coarse pointer)", () => {
  test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");
  test.use({ viewport: { width: 360, height: 780 }, isMobile: true, hasTouch: true });
  test.setTimeout(600_000);

  test("every route fits a 360 px phone and is usable by touch", async ({ page }) => {
    await signIn(page);
    const vars = await seed(page);
    const problems: string[] = [];
    for (const raw of MANAGER_ROUTES) {
      const path = fill(raw, vars);
      await page.goto(MANAGER_BASE + path, { waitUntil: "networkidle" });
      const found = await page.evaluate(
        ({ MIN_TARGET, MIN_INPUT_FONT, MIN_TEXT, TOL }) => {
          const out: string[] = [];
          const vis = (el: Element) => {
            const r = el.getBoundingClientRect();
            const cs = getComputedStyle(el);
            // checkVisibility: also false inside a closed <details> (content-visibility).
            return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none" && !el.closest("[hidden], [inert], dialog:not([open])")
              && el.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true });
          };
          const name = (el: Element) => {
            const t = (el.getAttribute("aria-label") || el.textContent || (el as HTMLInputElement).name || el.id || "").trim().replace(/\s+/g, " ");
            return `${el.tagName.toLowerCase()}${el.id ? "#" + el.id : ""}${el.classList.length ? "." + Array.from(el.classList).slice(0, 2).join(".") : ""} “${t.slice(0, 30)}”`;
          };
          const sw = document.documentElement.scrollWidth - document.documentElement.clientWidth;
          if (sw > 0) out.push(`horizontal scroll ${sw}px`);
          // Inputs: 16 px text.
          document.querySelectorAll("input, select, textarea").forEach((el) => {
            const t = (el as HTMLInputElement).type;
            if (["checkbox", "radio", "hidden", "file", "range", "color", "submit", "button", "reset", "image"].includes(t)) return;
            if (!vis(el)) return;
            const fs = parseFloat(getComputedStyle(el).fontSize);
            if (fs + TOL < MIN_INPUT_FONT) out.push(`input text ${fs}px: ${name(el)}`);
          });
          // Targets: 40 × 40 (inline links in running text exempt).
          const inlineInText = (el: Element) => {
            if (el.tagName !== "A") return false;
            if (getComputedStyle(el).display !== "inline") return false;
            const p = el.parentElement;
            if (!p) return false;
            return Array.from(p.childNodes).some((n) => n.nodeType === 3 && (n.textContent || "").trim().length > 0);
          };
          const seen = new Set<Element>();
          document.querySelectorAll("a[href], button, summary, select, [role=button], [role=tab], input[type=checkbox], input[type=radio]").forEach((el0) => {
            let el: Element = el0;
            if ((el0 as HTMLInputElement).type === "checkbox" || (el0 as HTMLInputElement).type === "radio") {
              // The row (checkbox + its label) is the hit area.
              el = el0.closest(".ds-check, .mcheck, label") || (el0.id && document.querySelector(`label[for="${CSS.escape(el0.id)}"]`)) || el0;
            }
            if (seen.has(el) || !vis(el) || inlineInText(el)) return;
            seen.add(el);
            if (el.closest(".skip-link, .visually-hidden, .ds-visually-hidden, .cm-editor")) return;
            // A chart line is the same focus link as its legend entry (a 40 px
            // target): WCAG 2.5.8's "equivalent" exemption. A flat series is
            // a few px tall whatever its hit-area twin does.
            if (el.closest("svg") && el.getAttribute("href") && document.querySelector(`.ds-chart-legend a[href="${CSS.escape(el.getAttribute("href") || "")}"]`)) return;
            const r = el.getBoundingClientRect();
            if (r.height + TOL < MIN_TARGET || r.width + TOL < MIN_TARGET) out.push(`target ${Math.round(r.width)}×${Math.round(r.height)}: ${name(el)}`);
          });
          // Text: 12 px floor.
          const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
          const small = new Set<Element>();
          while (walker.nextNode()) {
            const n = walker.currentNode;
            if (!(n.textContent || "").trim()) continue;
            const el = n.parentElement;
            if (!el || small.has(el) || !vis(el) || el.closest("script, style, noscript, svg, .visually-hidden, .ds-visually-hidden")) continue;
            const fs = parseFloat(getComputedStyle(el).fontSize);
            // font-size 0 is the icon-only collapse of a labelled button (the
            // label stays its accessible name), not small text.
            if (fs > 0 && fs + TOL < MIN_TEXT) { small.add(el); out.push(`text ${fs}px: ${name(el)}`); }
          }
          return out;
        },
        { MIN_TARGET, MIN_INPUT_FONT, MIN_TEXT, TOL },
      );
      for (const f of found) problems.push(`${path}: ${f}`);
    }
    expect(problems, problems.join("\n")).toEqual([]);
  });
});
