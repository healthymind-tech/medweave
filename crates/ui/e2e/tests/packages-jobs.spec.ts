import { test, expect } from "@playwright/test";
import { BASE, signIn } from "../pages/manager-routes";

// C9: the Recent jobs list on IG Packages followed a job only while it was
// opened from the install wizard; a plan or install that was running when the
// page loaded stayed "running" until a reload. The list now polls while any
// listed job is queued or running. Manager leg: package admin is on there.
test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");

test("the Recent jobs list follows a running job to its end without a reload", async ({ page }) => {
  let calls = 0;
  const job = (status: string) => ({
    id: "job-1",
    kind: "plan",
    package: "example.fhir.package#1.0.0",
    status,
    createdAt: new Date().toISOString(),
    resourcesDone: 0,
    resourcesTotal: 0,
    errors: 0,
  });
  await page.route(/\/admin\/packages\/jobs(\?.*)?$/, (route) => {
    calls += 1;
    return route.fulfill({
      status: 200,
      contentType: "application/json",
      body: JSON.stringify({ jobs: [job(calls === 1 ? "running" : "succeeded")] }),
    });
  });
  await signIn(page);
  await page.goto(BASE + "/ui/packages");
  const row = page.locator("#pkg-jobs tr.ds-pkg-job").first();
  await expect(row.locator('.ds-badge[data-kind="in-progress"]')).toBeVisible();
  // No reload: the next poll shows the finished job.
  await expect(row.locator('.ds-badge[data-kind="complete"]')).toBeVisible({ timeout: 8000 });
  expect(calls).toBeGreaterThan(1);
  // Nothing left running: polling stops.
  const settled = calls;
  await page.waitForTimeout(4500);
  expect(calls).toBe(settled);
});
