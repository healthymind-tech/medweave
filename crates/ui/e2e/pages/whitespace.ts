import type { Page } from "@playwright/test";

// Whitespace measurement for the whitespace guard (DESIGN.md § 4b).
//
// Two findings, both measured on CONTENT, not on boxes: a stretched card is
// as tall as its row whether or not anything is in it, so card and panel
// backgrounds never count as content. Content is text (line boxes, via
// Range rects), replaced and form elements, icons, editors, charts, and the
// deliberate empty states (ds-empty / ds::empty_state), which count as
// filled in full.
//
//   sparse column  a container whose visible children sit side by side
//                  (≥ 2 columns) and that is ≥ minColumnRow tall: every
//                  column must fill ≥ minFill of the row height with content.
//   empty region   the largest axis-aligned rectangle inside main (from the
//                  page head down to the last content, footer excluded) that
//                  holds no content must stay below maxEmpty × maxEmpty.

export type WhitespaceLimits = {
  minFill: number;
  minColumnRow: number;
  maxEmpty: number;
  cell: number;
};

export const WHITESPACE: WhitespaceLimits = { minFill: 0.4, minColumnRow: 360, maxEmpty: 240, cell: 8 };

export type WhitespaceFinding = { kind: "sparse-column" | "empty-region" | "orphan-row"; detail: string };

export async function measureWhitespace(page: Page, limits: WhitespaceLimits = WHITESPACE): Promise<WhitespaceFinding[]> {
  return page.evaluate((L) => {
    const main = document.querySelector("main#main") as HTMLElement | null;
    if (!main) return [{ kind: "empty-region" as const, detail: "no main#main" }];
    const sx = window.scrollX;
    const sy = window.scrollY;
    type R = { l: number; t: number; r: number; b: number };
    const abs = (r: DOMRect): R => ({ l: r.left + sx, t: r.top + sy, r: r.right + sx, b: r.bottom + sy });
    // Fixed elements (a floating save bar, a toast) sit over the viewport,
    // not in the page: they are neither content nor part of the layout.
    const inFixed = (el: Element): boolean => {
      for (let e: Element | null = el; e && e !== main; e = e.parentElement) {
        if (getComputedStyle(e).position === "fixed") return true;
      }
      return false;
    };
    const visible = (el: Element): boolean => {
      // checkVisibility walks the ancestors too (an opacity-0 bar hides its text).
      const ev = el as Element & { checkVisibility?: (o: object) => boolean };
      if (ev.checkVisibility && !ev.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
      const cs = getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden" || cs.visibility === "collapse") return false;
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0 && !inFixed(el);
    };
    const describe = (el: Element | null): string => {
      if (!el) return "?";
      const id = el.id ? `#${el.id}` : "";
      const cls = Array.from(el.classList).slice(0, 3).map((c) => `.${c}`).join("");
      return `${el.tagName.toLowerCase()}${id}${cls}`;
    };

    // ---- content rectangles
    // Clipped to every overflow-clipping ancestor inside main: text scrolled
    // out of view in a rail or a table wrapper is not on the page.
    const clipCache = new Map<Element, R | null>();
    const clipOf = (el: Element): R | null => {
      if (clipCache.has(el)) return clipCache.get(el)!;
      let box: R | null = null;
      for (let a: Element | null = el; a && a !== main; a = a.parentElement) {
        const cs = getComputedStyle(a);
        if (cs.overflowX === "visible" && cs.overflowY === "visible") continue;
        const r = abs(a.getBoundingClientRect());
        box = box ? { l: Math.max(box.l, r.l), t: Math.max(box.t, r.t), r: Math.min(box.r, r.r), b: Math.min(box.b, r.b) } : r;
      }
      clipCache.set(el, box);
      return box;
    };
    const clipped = (rect: R, el: Element): R | null => {
      const box = clipOf(el);
      if (!box) return rect;
      const c = { l: Math.max(rect.l, box.l), t: Math.max(rect.t, box.t), r: Math.min(rect.r, box.r), b: Math.min(rect.b, box.b) };
      return c.r > c.l && c.b > c.t ? c : null;
    };
    const footer = main.querySelector(":scope > .site-footer");
    const inFooter = (n: Node) => !!footer && footer.contains(n);
    const content: R[] = [];
    // Horizontal bands — the page head, route tabs, card heads / feet,
    // toolbars, alerts, table and list rows — count in full: the room to the right
    // of a short heading or row label is the band's own (actions, badges,
    // a column), not a region the page wastes. They only ever cover their
    // own box, so a sparse column or an empty area beside a rail still shows.
    const BANDS =
      ".ds-pg-head, .ds-route-tabs, .ds-card__head, .ds-card__foot, .ds-settings__intro, .ds-pg-toolbar, .ds-toolbar, .ds-alert, " +
      "tr, li, [role=listitem], [role=option], .ds-dl__row, summary";
    const WHOLE =
      "img, svg, canvas, video, iframe, input:not([type=hidden]), select, textarea, button, progress, meter, hr, " +
      ".cm-editor, [contenteditable=true], .ds-empty, .ds-empty-state, .ds-chart, .ds-spinner, [data-ws-content], " +
      BANDS;
    for (const el of Array.from(main.querySelectorAll(WHOLE))) {
      if (inFooter(el) || !visible(el)) continue;
      // An icon inside a button is already covered by the button.
      if (el.parentElement?.closest("button, .cm-editor, .ds-empty, .ds-empty-state, .ds-chart")) continue;
      const c = clipped(abs(el.getBoundingClientRect()), el.parentElement || el);
      if (c) content.push(c);
    }
    // A sticky side rail follows the scroll through its whole sticky range
    // (its parent's box), so that range is never an empty region beside it.
    // Only narrow stickies (rails): a sticky title row spanning a column
    // must not mask that column.
    const mainWidth = main.getBoundingClientRect().width;
    for (const el of Array.from(main.querySelectorAll("*"))) {
      if (inFooter(el) || getComputedStyle(el).position !== "sticky" || !visible(el)) continue;
      const parent = el.parentElement;
      if (!parent || parent === main) continue;
      const own = abs(el.getBoundingClientRect());
      if (own.r - own.l > mainWidth * 0.4) continue;
      const span = abs(parent.getBoundingClientRect());
      content.push({ l: own.l, t: own.t, r: own.r, b: Math.max(own.b, span.b) });
    }
    const walker = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if (!n.textContent || !n.textContent.trim() || inFooter(n)) continue;
      const parent = n.parentElement;
      if (!parent || !visible(parent)) continue;
      if (parent.closest("script, style, template, [hidden], .cm-editor, svg")) continue;
      range.selectNodeContents(n);
      for (const r of Array.from(range.getClientRects())) {
        if (r.width <= 0 || r.height <= 0) continue;
        const c = clipped(abs(r), parent);
        if (c) content.push(c);
      }
    }
    const findings: { kind: "sparse-column" | "empty-region" | "orphan-row"; detail: string }[] = [];
    if (!content.length) return findings;

    // ---- the area to search: main's content box, from the head to the last content
    const mr = abs(main.getBoundingClientRect());
    const ms = getComputedStyle(main);
    const head = main.querySelector(".ds-pg-head");
    const top = head ? abs(head.getBoundingClientRect()).t : mr.t + Number.parseFloat(ms.paddingTop);
    const left = mr.l + Number.parseFloat(ms.paddingLeft);
    const right = mr.r - Number.parseFloat(ms.paddingRight);
    const bottom = Math.max(...content.map((c) => c.b));

    // ---- sparse columns
    const contentBottomIn = (box: R): number => {
      let b = box.t;
      for (const c of content) {
        if (c.l >= box.l - 1 && c.r <= box.r + 1 && c.t >= box.t - 1 && c.b <= box.b + 1) b = Math.max(b, c.b);
      }
      return b;
    };
    const containers = Array.from(main.querySelectorAll("*")).filter((el) => {
      if (inFooter(el) || !visible(el)) return false;
      // Inside an element that counts as content in full (an editor, a chart,
      // an empty state) there are no layout columns to judge.
      if (el.closest(WHOLE)) return false;
      const d = getComputedStyle(el).display;
      return d === "grid" || d === "inline-grid" || d === "flex" || d === "inline-flex";
    });
    const reported = new Set<Element>();
    for (const el of containers) {
      const kids = Array.from(el.children).filter(visible);
      if (kids.length < 2) continue;
      const boxes = kids.map((k) => abs(k.getBoundingClientRect()));
      const row = abs(el.getBoundingClientRect());
      if (row.b - row.t < L.minColumnRow) continue;
      // Columns: children whose vertical spans overlap a sibling's and sit at a different x.
      const sideBySide = boxes.some((a, i) =>
        boxes.some((b, j) => i !== j && a.l < b.l - 1 && Math.min(a.b, b.b) - Math.max(a.t, b.t) > 40),
      );
      if (!sideBySide) continue;
      kids.forEach((kid, i) => {
        const box = boxes[i];
        const h = box.b - box.t;
        if (h < L.minColumnRow || reported.has(kid)) return;
        // Only columns that share the row with a sibling.
        const shares = boxes.some((b, j) => j !== i && Math.min(box.b, b.b) - Math.max(box.t, b.t) > h * 0.5);
        if (!shares) return;
        const filled = contentBottomIn(box) - box.t;
        const fill = filled / h;
        if (fill < L.minFill && h - filled > L.maxEmpty) {
          reported.add(kid);
          findings.push({
            kind: "sparse-column",
            detail: `${describe(kid)} in ${describe(el)}: content fills ${Math.round(fill * 100)}% of ${Math.round(h)} px`,
          });
        }
      });
    }

    // ---- orphan rows: in a form grid of two or more columns (a settings
    // section body or its fieldset), a row of fields must fill at least half
    // the grid's width; a lone field leaving most of its row empty does not.
    for (const grid of Array.from(main.querySelectorAll(".ds-settings__body, .ds-settings__body > .ds-fieldset"))) {
      if (inFooter(grid) || !visible(grid)) continue;
      const gs = getComputedStyle(grid);
      if (gs.display !== "grid") continue;
      const gb = grid.getBoundingClientRect();
      const width = gb.width - Number.parseFloat(gs.paddingLeft) - Number.parseFloat(gs.paddingRight);
      // Grid items, looking through display: contents wrappers (a ds::grid
      // of fields joins the section's grid).
      const items: Element[] = [];
      const collect = (el: Element) => {
        for (const c of Array.from(el.children)) {
          if (getComputedStyle(c).display === "contents") collect(c);
          else if (visible(c)) items.push(c);
        }
      };
      collect(grid);
      const boxes = items.map((el) => ({ el, r: el.getBoundingClientRect() }));
      // Two or more columns: some row holds two items side by side.
      const multi = boxes.some((a) => boxes.some((b) => a !== b && Math.abs(a.r.top - b.r.top) < 4 && a.r.left < b.r.left));
      if (!multi) continue;
      const rows = new Map<number, typeof boxes>();
      for (const b of boxes) {
        const key = Array.from(rows.keys()).find((k) => Math.abs(k - b.r.top) < 4) ?? b.r.top;
        rows.set(key, [...(rows.get(key) || []), b]);
      }
      for (const row of rows.values()) {
        // Only rows of fields: a row that is just a hint line is text.
        if (!row.some((b) => b.el.matches(".ds-field, .ds-check, fieldset, .ds-settings__pair"))) continue;
        const used = row.reduce((sum, b) => sum + b.r.width, 0);
        // Half a two-column row less its gap (~49 %) is not an orphan.
        if (used / width < 0.45) {
          findings.push({
            kind: "orphan-row",
            detail: `${row.map((b) => describe(b.el)).join(" + ")} fills ${Math.round((used / width) * 100)}% of its row in ${describe(grid)}`,
          });
        }
      }
    }

    // ---- largest empty rectangle (histogram method on a coarse grid)
    const cell = L.cell;
    const cols = Math.max(0, Math.floor((right - left) / cell));
    const rows = Math.max(0, Math.floor((bottom - top) / cell));
    if (cols && rows) {
      const filled = new Uint8Array(cols * rows);
      for (const c of content) {
        const c0 = Math.max(0, Math.floor((c.l - left) / cell));
        const c1 = Math.min(cols - 1, Math.ceil((c.r - left) / cell) - 1);
        const r0 = Math.max(0, Math.floor((c.t - top) / cell));
        const r1 = Math.min(rows - 1, Math.ceil((c.b - top) / cell) - 1);
        for (let r = r0; r <= r1; r++) for (let k = c0; k <= c1; k++) filled[r * cols + k] = 1;
      }
      const heights = new Array<number>(cols).fill(0);
      let best = { area: 0, w: 0, h: 0, c: 0, r: 0 };
      for (let r = 0; r < rows; r++) {
        for (let k = 0; k < cols; k++) heights[k] = filled[r * cols + k] ? 0 : heights[k] + 1;
        const stack: number[] = [];
        for (let k = 0; k <= cols; k++) {
          const hk = k === cols ? 0 : heights[k];
          while (stack.length && heights[stack[stack.length - 1]] >= hk) {
            const hh = heights[stack.pop()!];
            const start = stack.length ? stack[stack.length - 1] + 1 : 0;
            const w = k - start;
            // Only rectangles at least maxEmpty in BOTH directions matter.
            if (w * cell >= L.maxEmpty && hh * cell >= L.maxEmpty && w * hh > best.area) {
              best = { area: w * hh, w, h: hh, c: start, r: r - hh + 1 };
            }
          }
          stack.push(k);
        }
      }
      if (best.area) {
        const x = left + best.c * cell;
        const y = top + best.r * cell;
        const w = best.w * cell;
        const h = best.h * cell;
        // The deepest visible element under the rectangle's centre (it may be
        // below the fold, where elementFromPoint sees nothing).
        const cx = x + w / 2;
        const cy = y + h / 2;
        let at: Element | null = null;
        for (const el of Array.from(main.querySelectorAll("*"))) {
          if (inFooter(el) || !visible(el)) continue;
          const b = abs(el.getBoundingClientRect());
          if (b.l <= cx && cx <= b.r && b.t <= cy && cy <= b.b) at = el;
        }
        findings.push({
          kind: "empty-region",
          detail: `${Math.round(w)}×${Math.round(h)} px empty at x ${Math.round(x)}, y ${Math.round(y)} (centre in ${describe(at)})`,
        });
      }
    }
    return findings;
  }, limits);
}
