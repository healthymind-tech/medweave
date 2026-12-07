import { expect, type Page } from "@playwright/test";

/**
 * Assert the labelled-value spacing contract on every visible detail field:
 * the field owns exactly 4px (--s1) between label and value, while its direct parent
 * owns a larger flex/grid row gap between sibling fields.
 */
export async function expectDetailFieldSpacing(page: Page, surface: string): Promise<void> {
  const result = await page.$$eval(".ds-detail__field", (nodes) => {
    const visible = nodes.filter(
      (node): node is HTMLElement => node instanceof HTMLElement && node.offsetParent !== null,
    );
    const offenders = visible.flatMap((field) => {
      const label =
        field.querySelector(":scope > span")?.textContent?.trim().slice(0, 40) ||
        field.textContent?.trim().slice(0, 40) ||
        "unnamed field";
      const fieldStyle = getComputedStyle(field);
      const issues: string[] = [];
      // The label/value gap is the 4px token step (--s1) everywhere.
      const expectedGap = "4px";
      if (fieldStyle.rowGap !== expectedGap) {
        issues.push(`field row-gap=${fieldStyle.rowGap}`);
      }

      const parent = field.parentElement;
      if (!parent) {
        issues.push("no parent");
      } else {
        const parentStyle = getComputedStyle(parent);
        const parentGap = Number.parseFloat(parentStyle.rowGap);
        if (
          (parentStyle.display !== "flex" && parentStyle.display !== "grid") ||
          !(parentGap > 5)
        ) {
          const parentName = `${parent.tagName.toLowerCase()}.${Array.from(parent.classList).join(".")}`;
          issues.push(
            `parent ${parentName} display=${parentStyle.display} row-gap=${parentStyle.rowGap}`,
          );
        }
      }

      return issues.length ? [`${label}: ${issues.join("; ")}`] : [];
    });
    return { count: visible.length, offenders };
  });

  // Phase B moves pages to ds::summary / ds-facts; a page that no longer
  // renders the legacy `.ds-detail__field` vocabulary has nothing to check here.
  if (result.count === 0) return;
  expect(
    result.offenders,
    `${surface} detail spacing violations:\n${result.offenders.join("\n")}`,
  ).toEqual([]);
}
