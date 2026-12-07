// Tenant maintenance (/ui/tenants): the search filter (htmx), the add-tenant
// slide-over + create form, the table, and per-row delete.
import { expect, type Page, type Locator } from "@playwright/test";

export class TenantsPage {
  constructor(readonly page: Page) {}

  // The page renders the registry at once and loads resource counts in the
  // background (#1851): while they are on their way the table polls itself,
  // so "networkidle" is the wrong signal. Wait for the page itself, and for
  // the counts through their explicit marker when a test needs them.
  async goto(): Promise<void> {
    await this.page.goto("/ui/tenants");
    await this.available.or(this.unavailableNotice).first().waitFor();
  }

  // The count status line's state (data-counts-state): "pending" and
  // "refreshing" are still moving; "ready", "partial", "stale",
  // "unavailable" and "unsupported" are settled, and nothing polls then.
  get countsState(): Locator {
    return this.page.locator("#tenant-counts-status [data-counts-state]");
  }

  // Waits until the counts settle. The page's own poller does the work
  // (2, 5, 15, then 30 s), so this only watches the marker.
  async waitCountsSettled(timeout = 120_000): Promise<void> {
    await expect(this.countsState).not.toHaveAttribute(
      "data-counts-state",
      /^(pending|refreshing)$/,
      { timeout },
    );
  }

  get available(): Locator {
    // Present only when a tenant store is wired; otherwise an empty state shows.
    return this.page.locator("#tenants-card");
  }
  get unavailableNotice(): Locator {
    return this.page.locator(".ds-empty");
  }
  get search(): Locator {
    return this.page.locator("#tenants-q");
  }
  get addToggle(): Locator {
    return this.page.locator('a.ds-dialog-trigger[data-ds-dialog-open="tenants-add-dialog"]');
  }
  get addForm(): Locator {
    return this.page.locator("form[hx-post='/ui/tenants']");
  }
  get rows(): Locator {
    return this.page.locator("#tenant-rows tr");
  }
  row(id: string): Locator {
    return this.page.locator("#tenant-rows tr", { hasText: id });
  }
  // A settled row's trash button: the trigger of its typed-id deregister
  // dialog (ds::dialog_trigger). A failed row's dismiss button carries
  // data-tenant-delete itself. tenants.js issues the DELETE from an element
  // outside the rows (#1851).
  deleteButton(id: string): Locator {
    return this.row(id).locator("[data-ds-dialog-open], button[data-tenant-delete]");
  }
  // Answers the open deregister dialog: types the tenant id (the form only
  // submits once it matches) and submits it.
  async confirmDelete(id: string): Promise<void> {
    const form = this.page.locator(`form[data-tenant-delete="/ui/tenants/${id}"]`);
    await form.locator("input").first().fill(id);
    await form.locator("button[type=submit]").click();
  }
  // How many requests wait in the table card's htmx sync queue (#1851).
  // htmx keeps it in the element's internal data; tests read it only to
  // prove a request really was queued behind one they are holding.
  async queuedRequests(): Promise<number> {
    return this.page.evaluate(() => {
      const card = document.querySelector("#tenants-card") as
        | (Element & { "htmx-internal-data"?: { queuedRequests?: unknown[] } })
        | null;
      return card?.["htmx-internal-data"]?.queuedRequests?.length ?? 0;
    });
  }

  async addTenant(id: string, displayName?: string): Promise<void> {
    await this.addToggle.click();
    await this.addForm.locator("input[name=id]").fill(id);
    if (displayName) await this.addForm.locator("input[name=display_name]").fill(displayName);
    await this.addForm.locator("button[type=submit]").click();
    // Provisioning runs in the background (#581): the POST returns as soon as
    // the id is accepted, and the row shows a spinner until `register_tenant`
    // + the conformance seed finish (~90s measured on CI's backend; NTFS dev
    // machines have been seen to exceed 150s — #553). Wait for the row to
    // settle into its deletable, spinner-free state rather than just
    // appearing; the wait is event-driven, so fast disks pay nothing extra.
    await this.deleteButton(id).waitFor({ timeout: 300_000 });
    // Finishing provisioning makes the counts recount the new tenant's
    // seeded data; let that settle too, so the table stops polling before
    // the caller acts on the row.
    await this.waitCountsSettled();
    // Collapse the slide-over so its panel stops overlaying the table below.
    // The server already closes it on acceptance (well before settlement),
    // so this is normally a no-op — kept for callers/backends where it isn't.
    if (await this.addToggle.evaluate((s) => (s.parentElement as HTMLDetailsElement).open)) {
      await this.addToggle.click();
    }
  }
}
