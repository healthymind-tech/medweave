import { test, expect } from "../pages/fixtures";

// Bulk Export's scope decides which subject fields show (C9 T2-5): the
// Patients picker belongs to a Patient-level export only, the Group id to a
// Group export only. The hide rule once lived in a cascade sublayer that lost
// to `.ds-field { display: flex }`, so a system-wide export showed the
// Patients picker. Pure CSS (`:has(:checked)`), so it holds without the
// combobox script having run.

test("only the chosen scope's subject field shows", async ({ page, bulkExport }) => {
  await bulkExport.goto();
  const patients = bulkExport.patientCombobox;
  const groupId = page.locator("#bulk-export-group-id");

  await bulkExport.scopeRadio("system").check({ force: true });
  await expect(patients).toBeHidden();
  await expect(groupId).toBeHidden();

  await bulkExport.scopeRadio("patient").check({ force: true });
  await expect(patients).toBeVisible();
  await expect(groupId).toBeHidden();

  await bulkExport.scopeRadio("group").check({ force: true });
  await expect(patients).toBeHidden();
  await expect(groupId).toBeVisible();

  await bulkExport.scopeRadio("system").check({ force: true });
  await expect(patients).toBeHidden();
});
