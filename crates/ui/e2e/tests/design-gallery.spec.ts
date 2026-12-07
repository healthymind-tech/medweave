import path from "node:path";
import { test, expect } from "../pages/fixtures";

// Visual regression of the design-system gallery (/ui/_design, DESIGN.md).
// Each `[data-ds-section]` is screenshotted in light and dark at 1440 and 390
// px. Baselines are Linux PNGs generated in the CI container
// (mcr.microsoft.com/playwright, the image hm-ui.yml runs in) — never on a
// workstation, whose fonts differ. Regenerate them with the "HealthyMind UI"
// workflow's `update_snapshots` input, or locally with the same image:
// see docs/ops/ci.md § UI design checks.
//
// Determinism: fixed viewport and DPR 1, fonts awaited, CSS animations and
// transitions disabled, caret hidden, static sample data, English locale.

const SECTIONS = [
  "foundations",
  "buttons",
  "badges",
  "kpis",
  "cards",
  "tables",
  "tables-states",
  "tabs",
  "summary",
  "forms",
  "page-templates",
  "data-kit",
  "admin",
  "locales",
  "mobile",
] as const;

const THEMES = ["light", "dark"] as const;
const CHROME_CSS = path.join(__dirname, "screenshot-chrome.css");
const WIDTHS = [1440, 390] as const;

test.describe("design gallery", () => {
  test("renders every section and never scrolls the page sideways", async ({ page }) => {
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 900 });
      await page.goto("/ui/_design?lang=en", { waitUntil: "networkidle" });
      for (const section of SECTIONS) {
        await expect(page.locator(`[data-ds-section="${section}"]`)).toBeVisible();
      }
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
      );
      expect(overflow, `horizontal page scroll at ${width}px`).toBeLessThanOrEqual(0);
    }
  });

  // Audit X1: card content never touches the card border. Every visible
  // text inside a ds card sits at least 12px from the card's edges.
  test("text inside ds cards keeps a 12px inset from the border", async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto("/ui/_design?lang=en", { waitUntil: "networkidle" });
    const offenders = await page.evaluate(() => {
      const out: string[] = [];
      for (const card of Array.from(document.querySelectorAll<HTMLElement>(".ds-card, .ds-kpi, .ds-settings"))) {
        const c = card.getBoundingClientRect();
        const walker = document.createTreeWalker(card, NodeFilter.SHOW_TEXT);
        for (let n = walker.nextNode(); n; n = walker.nextNode()) {
          if (!n.textContent || !n.textContent.trim()) continue;
          const el = n.parentElement;
          if (!el || el.closest(".ds-visually-hidden") || el.offsetParent === null) continue;
          const range = document.createRange();
          range.selectNodeContents(n);
          // Text scrolled out of view inside a clipping box (a segmented
          // track that scrolls sideways in German) is not on screen: measure
          // only the part the nearest clipping ancestor shows.
          let clip: DOMRect | null = null;
          for (let p = el; p && p !== card; p = p.parentElement) {
            const ox = getComputedStyle(p).overflowX;
            if (ox === "auto" || ox === "scroll" || ox === "hidden") { clip = p.getBoundingClientRect(); break; }
          }
          for (const raw of Array.from(range.getClientRects())) {
            const r = clip
              ? new DOMRect(Math.max(raw.left, clip.left), raw.top, Math.max(0, Math.min(raw.right, clip.right) - Math.max(raw.left, clip.left)), raw.height)
              : raw;
            if (r.width === 0 || r.right <= c.left || r.left >= c.right) continue;
            const gaps = [r.left - c.left, c.right - r.right, r.top - c.top, c.bottom - r.bottom];
            if (Math.min(...gaps) < 12) {
              out.push(`${card.id || card.className}: “${n.textContent.trim().slice(0, 30)}” ${gaps.map((g) => g.toFixed(0)).join("/")}`);
            }
          }
        }
      }
      return out;
    });
    expect(offenders, offenders.join("\n")).toEqual([]);
  });

  test("renders all four locales side by side", async ({ page }) => {
    await page.goto("/ui/_design?lang=en", { waitUntil: "networkidle" });
    const langs = await page
      .locator('[data-ds-section="locales"] [lang]')
      .evaluateAll((nodes) => nodes.map((n) => n.getAttribute("lang")));
    expect(langs).toEqual(["en", "es", "de", "zh-Hant"]);
  });

  for (const theme of THEMES) {
    for (const width of WIDTHS) {
      test(`visual baseline — ${theme} ${width}px`, async ({ page, chrome }) => {
        test.setTimeout(180_000);
        await chrome.seedTheme(theme);
        await page.setViewportSize({ width, height: 900 });
        await page.goto("/ui/_design?lang=en", { waitUntil: "networkidle" });
        await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
        await page.evaluate(() => document.fonts.ready);
        for (const section of SECTIONS) {
          const target = page.locator(`[data-ds-section="${section}"]`);
          await target.scrollIntoViewIfNeeded();
          await expect(target).toHaveScreenshot(`${section}-${theme}-${width}.png`, {
            animations: "disabled",
            caret: "hide",
            scale: "css",
            // Fixed chrome (sticky topbar) never paints over a section.
            stylePath: CHROME_CSS,
            // Sub-pixel anti-aliasing noise only; a real change moves far more.
            maxDiffPixelRatio: 0.001,
          });
        }
      });
    }
  }
});
