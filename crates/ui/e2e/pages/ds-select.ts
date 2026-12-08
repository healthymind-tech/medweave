import type { Locator } from "@playwright/test";

/** The design-system select (crates/ui/assets/ds-select.js): the native
 * SELECT stays the form control (assert its value on it); people use the
 * button + listbox it is shown as. These helpers drive that visible control,
 * so tests exercise what ships. */

/** The control around a native SELECT. */
export function dsSelectRoot(native: Locator): Locator {
  return native.locator('xpath=ancestor::*[@data-combobox-mode="fixed"][1]');
}

/** The button that shows a native SELECT's value. */
export function dsSelectTrigger(native: Locator): Locator {
  return dsSelectRoot(native).locator("[data-combobox-trigger]");
}

/** The listbox of a native SELECT (in its popup). */
export function dsSelectListbox(native: Locator): Locator {
  return dsSelectRoot(native).locator('[role="listbox"]');
}

/** The options of a native SELECT as shown in its listbox. */
export function dsSelectOptions(native: Locator): Locator {
  return dsSelectListbox(native).locator('[role="option"]');
}

/** Chooses `value` (an option's value; `{ label }` for its text) the way a
 * person does: opens the popup and clicks the option. Replaces
 * `locator.selectOption(value)` on a console SELECT. */
export async function dsSelect(native: Locator, value: string | { label: string }): Promise<void> {
  const root = dsSelectRoot(native);
  const trigger = dsSelectTrigger(native);
  if ((await trigger.getAttribute("aria-expanded")) !== "true") await trigger.click();
  const option = typeof value === "string"
    ? root.locator(`[role="option"][data-value=${JSON.stringify(value)}]`)
    : root.locator('[role="option"]', { hasText: value.label });
  await option.first().click();
}
