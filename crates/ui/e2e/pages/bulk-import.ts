// Bulk Import submission detail (/ui/bulk-import/{id}): the summary metadata
// (manifest URL included — one-shot submissions carry exactly one), the
// status fragment, and the submission log.
import type { APIRequestContext, Locator, Page } from "@playwright/test";

export class BulkImportPage {
  constructor(readonly page: Page) {}

  /** Creates a submission and returns its detail path, without navigating. */
  async seed(request: APIRequestContext, name = "e2e-bulk-import-detail"): Promise<string> {
    const response = await request.post("/ui/bulk-import", {
      form: {
        name,
        manifest_url: "https://example.test/manifest.json",
        auth: "none",
      },
      maxRedirects: 0,
    });
    const location = response.headers()["location"];
    if (!location || !location.startsWith("/ui/bulk-import/")) {
      throw new Error(
        `seeding a bulk-import submission did not redirect to detail (got ${response.status()} ${location ?? "no Location"})`,
      );
    }
    return location;
  }

  async seedAndGoto(request: APIRequestContext, name = "e2e-bulk-import-detail"): Promise<string> {
    const location = await this.seed(request, name);
    await this.page.goto(location, { waitUntil: "networkidle" });
    return location;
  }

  // --- Import workspace (/ui/bulk-import) -----------------------------------

  async goto(): Promise<void> {
    await this.page.goto("/ui/bulk-import", { waitUntil: "networkidle" });
  }

  /** The "New Submission" trigger (ds::dialog_trigger). */
  get newSubmission(): Locator {
    return this.page.locator('a.ds-dialog-trigger[data-ds-dialog-open="bulk-import-create-dialog"]');
  }

  /** The New Submission dialog — a native modal <dialog> (ds::dialog). */
  get createDialog(): Locator {
    return this.page.locator("dialog#bulk-import-create-dialog");
  }

  get submissionsTable(): Locator {
    // The list card (flush cards no longer carry .ds-table-card).
    return this.page.locator("#page-card table.ds-table");
  }

  /** A submissions-table row by the submission name in its first cell. */
  row(name: string): Locator {
    return this.submissionsTable.locator("tbody tr").filter({
      has: this.page.getByRole("link", { name, exact: true }),
    });
  }

  // --- Submission detail (/ui/bulk-import/{id}) ------------------------------

  get summary(): Locator {
    return this.page.locator("section.ds-card").filter({ has: this.page.locator(".ds-dl") }).first();
  }

  /** The summary card specifically — the status card shares the other classes. */
  get summaryCard(): Locator {
    return this.page.locator("section.ds-card").filter({ has: this.page.locator(".ds-dl") }).first();
  }

  /** The value of one summary field, addressed by its visible label. */
  summaryField(label: string): Locator {
    return this.summaryCard
      .locator(".ds-dl__row")
      .filter({ has: this.page.locator(`dt:text-is(${JSON.stringify(label)})`) })
      .locator("dd")
      .first();
  }

  get summaryGrid(): Locator {
    return this.summary.locator(".ds-dl");
  }

  get backLink(): Locator {
    return this.page.locator("a.ds-back[href='/ui/bulk-import']");
  }

  get deleteButton(): Locator {
    return this.page.locator(".ds-page-head__actions form[action$='/delete'] > button");
  }

  // The Submission Log card (partials/bulk_import_log.html), polled in place.
  get logCard(): Locator {
    return this.page.locator("#submission-log");
  }

  get logEmptyState(): Locator {
    return this.logCard.locator(".ds-empty");
  }

  get statusCard(): Locator {
    return this.page.locator("#bulk-status");
  }

  get statusCell(): Locator {
    return this.page.locator("#submission-status");
  }

  /** The log's entries, newest first, as the browser currently renders them. */
  async logLines(): Promise<string[]> {
    const entries = this.logCard.locator("pre.ds-detail__code");
    if ((await entries.count()) === 0) return [];
    return (await entries.innerText())
      .split("\n")
      .map((line) => line.trim())
      .filter(Boolean);
  }

  /** The progress bar, present only while the recipient reports in-progress. */
  get progressBar(): Locator {
    return this.statusCard.locator("[role='progressbar']");
  }

  /** The recipient's own progress sentence, e.g.
   * "Processing 42% - 1,300 Resources written". */
  get progressText(): Locator {
    return this.statusCard.locator("p.ds-field__hint").last();
  }

  /** The value of one status/result field, addressed by its visible label. */
  statusField(label: string): Locator {
    return this.statusCard
      .locator(".ds-detail__field")
      .filter({ has: this.page.locator(`span:text-is(${JSON.stringify(label)})`) })
      .locator("div")
      .last();
  }

  /** The resource counter the recipient reports, or `null` when it has not
   * reported one yet. This is the number #969 is about: it is a running total
   * over every run of the manifest, so it must never walk backwards. */
  async resourcesWritten(): Promise<number | null> {
    if ((await this.progressText.count()) === 0) return null;
    const text = await this.progressText.innerText();
    const match = /([\d,]+)\s+Resources written/.exec(text);
    return match ? Number(match[1].replace(/,/g, "")) : null;
  }
}
