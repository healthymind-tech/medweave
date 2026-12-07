import { test, expect, type Page, type Route } from "@playwright/test";
import { BASE, signIn } from "../pages/manager-routes";

// IG Packages, the package manager (DESIGN.md list template): the views as
// URLs (Installed / Marketplace / Jobs), the one "Install package" dialog
// with its three ways in, and the one install wizard every way leads into —
// plan (a preview: nothing installed) → options → explicit confirmation →
// live progress → result. A preview that was never installed says so and
// offers "Continue install". Upgrade, remove (with dependents), the
// marketplace facets / paging / detail panel and back navigation.
//
// Runs on the manager leg (package admin is on there) against an in-page
// fake of the admin API (`/admin/packages/**`), so every flow is
// deterministic and needs no registry.
test.skip(!process.env.HFS_E2E_MANAGER_BASE_URL, "needs HFS_E2E_MANAGER_BASE_URL (a manager-mode hfs)");

const EP = "/ui/e/default/data/packages";

type Pkg = {
  name: string;
  version: string;
  title: string;
  status: string;
  installedAt: string;
  resourceCount: number;
  dependents: string[];
  dependencies: Record<string, string>;
  resolved: Record<string, string>;
  explicit: boolean;
  fhirVersions: string[];
  canonical?: string;
};

type Job = Record<string, any>;

// The registry the fake knows: a guide with one dependency, the dependency,
// and a guide with an older and a newer version (for upgrade).
const CATALOG: Record<string, { title: string; versions: string[]; deps: Record<string, string>; country: string; category: string; authority: string; resources: number }> = {
  "example.guide": { title: "Example Guide", versions: ["1.0.0", "1.1.0"], deps: { "example.base": "1.0.0" }, country: "tw", category: "National Base", authority: "MOHW (TW)", resources: 12 },
  "example.base": { title: "Example Base", versions: ["1.0.0"], deps: {}, country: "tw", category: "National Base", authority: "MOHW (TW)", resources: 5 },
  "example.upload": { title: "Uploaded Guide", versions: ["0.1.0"], deps: {}, country: "uv", category: "Research", authority: "HL7", resources: 3 },
  "hl7.fhir.uv.subscriptions-backport.r4": { title: "Subscriptions R5 Backport", versions: ["1.1.0"], deps: {}, country: "uv", category: "Infrastructure", authority: "HL7", resources: 21 },
};
// Filler guides so the marketplace pages (25 a page).
for (let i = 1; i <= 34; i++) {
  const n = String(i).padStart(2, "0");
  CATALOG[`filler.guide${n}`] = { title: `Filler Guide ${n}`, versions: ["2.0.0"], deps: {}, country: i % 2 ? "us" : "tw", category: i % 3 ? "Clinical Documents" : "Financial", authority: i % 2 ? "HL7" : "NHIA (TW)", resources: 4 };
}

class FakeApi {
  // How the next install job ends: errors / warnings / status it reports
  // (the real server's explained JobError shape), applied when it finishes.
  nextOutcome: { status?: string; errors?: any[]; warnings?: any[] } | null = null;
  retried: string[] = [];
  installed: Pkg[] = [];
  jobs: Job[] = [];
  seq = 0;
  polls: Record<string, number> = {};
  listCalls = 0;

  summary(j: Job) {
    const { id, kind, package: p, tenant, status, phase, packagesTotal, packagesDone, resourcesTotal, resourcesDone, createdAt, finishedAt } = j;
    return { id, kind, package: p, tenant, status, phase, packagesTotal, packagesDone, resourcesTotal, resourcesDone, errors: (j.errors || []).length, createdAt, finishedAt };
  }

  // The plan of name#version: the package and its dependencies.
  plan(name: string, version: string | null, options: any) {
    const entry = CATALOG[name];
    const v = version || entry.versions[entry.versions.length - 1];
    const root = `${name}#${v}`;
    const nodes: any[] = [];
    const order: string[] = [];
    const packages: any[] = [];
    let hfs = 0;
    const visit = (n: string, ver: string, parent: string | null, range: string) => {
      const key = `${n}#${ver}`;
      const skipped = (options?.skip || []).includes(n);
      const have = this.installed.find((p) => p.name === n);
      let action: any = { kind: "install" };
      if (skipped) action = { kind: "skipped", reason: "skip" };
      else if (have && have.version === ver) action = parent ? { kind: "satisfied", by: key } : { kind: "reinstall" };
      else if (have) action = { kind: "upgrade", from: [have.version] };
      nodes.push({ name: n, version: ver, title: CATALOG[n].title, action, required: parent ? [{ parent, range }] : [], depth: parent ? 1 : 0, dependencies: Object.keys(CATALOG[n].deps) });
      if (["install", "upgrade", "reinstall"].includes(action.kind)) {
        order.push(key);
        packages.push({ package: key, counts: { hfs: { StructureDefinition: CATALOG[n].resources }, hts: {}, examplesSkipped: {} }, conflicts: { counts: {} } });
        hfs += CATALOG[n].resources;
      }
      if (options?.includeDependencies !== false) {
        for (const [d, r] of Object.entries(CATALOG[n].deps)) visit(d, r, key, r);
      }
    };
    visit(name, v, null, "");
    order.reverse();
    return { plan: { root, nodes, installOrder: order, warnings: [] }, packages, totals: { hfs, hts: 0, examplesSkipped: 0 }, options };
  }

  job(kind: string, pkg: string, extra: Job = {}): Job {
    const id = `job-${++this.seq}`;
    const j: Job = {
      id, kind, package: pkg, tenant: "default", status: "running", phase: "starting", packagesTotal: 0, packagesDone: 0,
      resourcesTotal: 0, resourcesDone: 0, counts: {}, errors: [], warnings: [], log: ["started"], createdAt: new Date(Date.now() + this.seq).toISOString(),
      ...extra,
    };
    this.jobs.unshift(j);
    return j;
  }

  advance(j: Job) {
    if (j.status !== "running") return;
    this.polls[j.id] = (this.polls[j.id] || 0) + 1;
    if (j.kind === "install") {
      const order: string[] = j.result?.plan?.installOrder || j._order;
      j.packagesTotal = order.length;
      j.resourcesTotal = order.reduce((a: number, k: string) => a + CATALOG[k.split("#")[0]].resources, 0);
      if (this.polls[j.id] < 2) {
        j.phase = "writing";
        j.current = order[0];
        j.resourcesDone = Math.floor(j.resourcesTotal / 2);
        j.counts = { [order[0]]: { StructureDefinition: { written: 3, failed: 0, skipped: 0 } } };
        return;
      }
      for (const k of order) {
        const [n, v] = k.split("#");
        this.installed = this.installed.filter((p) => p.name !== n);
        const deps = CATALOG[n].deps;
        this.installed.push({
          name: n, version: v, title: CATALOG[n].title, status: "installed", installedAt: new Date().toISOString(),
          resourceCount: CATALOG[n].resources, dependents: [], dependencies: deps,
          resolved: Object.fromEntries(Object.entries(deps).map(([d, r]) => [d, `${d}#${r}`])), explicit: k === j._root, fhirVersions: ["4.0.1"],
          canonical: `https://example.org/${n}`,
        });
      }
      this.recomputeDependents();
      Object.assign(j, { status: "succeeded", phase: "done", packagesDone: order.length, resourcesDone: j.resourcesTotal, finishedAt: new Date().toISOString(), fhirVersion: "R4", result: { plan: j._plan.plan, installed: order, failed: [], searchParameters: 0 } });
      if (j._outcome) {
        Object.assign(j, { status: j._outcome.status || "succeeded", errors: j._outcome.errors || [], warnings: j._outcome.warnings || [] });
        j.result.warnings = j.warnings;
      }
    } else if (j.kind === "uninstall") {
      const [n, v] = j.package.split("#");
      this.installed = this.installed.filter((p) => !(p.name === n && p.version === v));
      this.recomputeDependents();
      Object.assign(j, { status: "succeeded", phase: "done", finishedAt: new Date().toISOString(), result: { deleted: { StructureDefinition: 5 }, keptShared: 0, keptPreexisting: 0 } });
    }
  }

  recomputeDependents() {
    for (const p of this.installed) {
      p.dependents = this.installed.filter((q) => Object.keys(q.dependencies).includes(p.name)).map((q) => `${q.name}#${q.version}`);
    }
  }

  install(name: string, version: string, explicit = true) {
    this.installed.push({
      name, version, title: CATALOG[name].title, status: "installed", installedAt: new Date().toISOString(),
      resourceCount: CATALOG[name].resources, dependents: [], dependencies: CATALOG[name].deps,
      resolved: Object.fromEntries(Object.entries(CATALOG[name].deps).map(([d, r]) => [d, `${d}#${r}`])), explicit, fhirVersions: ["4.0.1"],
    });
    this.recomputeDependents();
  }

  market(url: URL) {
    const q = (url.searchParams.get("q") || "").toLowerCase();
    const country = url.searchParams.get("country");
    const category = url.searchParams.get("category");
    const authority = url.searchParams.get("authority");
    const all = Object.entries(CATALOG).map(([name, e]) => ({
      name, title: e.title, category: e.category, country: e.country, authority: e.authority, description: `${e.title} description`, canonical: `https://example.org/${name}`,
      editions: e.versions.map((v) => ({ name: `STU ${v}`, version: v, package: `${name}#${v}`, fhirVersions: ["4.0.1"] })),
      latest: e.versions[e.versions.length - 1], installed: this.installed.filter((p) => p.name === name).map((p) => p.version),
    }));
    const facets = { categories: {} as Record<string, number>, countries: {} as Record<string, number>, authorities: {} as Record<string, number> };
    for (const e of all) {
      facets.categories[e.category] = (facets.categories[e.category] || 0) + 1;
      facets.countries[e.country] = (facets.countries[e.country] || 0) + 1;
      facets.authorities[e.authority] = (facets.authorities[e.authority] || 0) + 1;
    }
    const hits = all.filter((e) => (!q || (e.name + e.title).toLowerCase().includes(q)) && (!country || e.country === country) && (!category || e.category === category) && (!authority || e.authority === authority));
    const offset = Number(url.searchParams.get("offset") || 0);
    const limit = Number(url.searchParams.get("limit") || 50);
    return { available: true, total: hits.length, offset, results: hits.slice(offset, offset + limit), facets };
  }

  handle = async (route: Route) => {
    const req = route.request();
    const url = new URL(req.url());
    const path = url.pathname.replace(/^.*\/admin\/packages/, "");
    const method = req.method();
    const json = (body: any, status = 200) => route.fulfill({ status, contentType: "application/json", body: JSON.stringify(body) });
    if (path === "/config") return json({ registry: "public", registrySources: [], terminologyServer: null, cacheDir: "/tmp/e2e-packages", fhirVersion: "R4" });
    if (path === "" && method === "GET") return json({ packages: this.installed });
    if (path === "/jobs") {
      // Each list poll moves running jobs on, like the server's workers.
      this.listCalls += 1;
      for (const j of this.jobs) this.advance(j);
      return json({ jobs: this.jobs.map((j) => this.summary(j)) });
    }
    let m = path.match(/^\/jobs\/([^/]+)\/retry$/);
    if (m && method === "POST") {
      const prev = this.jobs.find((x) => x.id === m![1]);
      if (!prev) return json({ issue: [{ diagnostics: "no job" }] }, 404);
      this.retried.push(prev.id);
      const plan = prev._plan;
      return json(this.job("install", prev.package, { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, request: prev.request, retryOf: prev.id }), 202);
    }
    m = path.match(/^\/jobs\/([^/]+)$/);
    if (m) {
      const j = this.jobs.find((x) => x.id === m![1]);
      if (!j) return json({ error: "no job" }, 404);
      if (method === "DELETE") {
        Object.assign(j, { status: "cancelled", finishedAt: new Date().toISOString() });
        return json({ cancelRequested: true, job: j }, 202);
      }
      this.advance(j);
      return json(j);
    }
    if (path === "/registry/marketplace") return json(this.market(url));
    if (path === "/registry/search") {
      const q = (url.searchParams.get("q") || "").toLowerCase();
      const results = Object.entries(CATALOG).filter(([n, e]) => (n + e.title).toLowerCase().includes(q)).map(([n, e]) => ({
        name: n, title: e.title, description: `${e.title} description`, version: e.versions[e.versions.length - 1], fhirVersion: "4.0.1",
        installed: this.installed.filter((p) => p.name === n).map((p) => p.version),
      }));
      return json({ results, total: results.length });
    }
    m = path.match(/^\/registry\/versions\/(.+)$/);
    if (m) {
      const e = CATALOG[decodeURIComponent(m[1])];
      if (!e) return json({ issue: [{ diagnostics: "not found" }] }, 404);
      const versions = e.versions.slice().reverse().map((v, i) => ({ version: v, fhirVersion: "4.0.1", date: `2026-0${9 - i}-01T00:00:00Z` }));
      return json({ name: m[1], latest: versions[0].version, versions, source: "registry" });
    }
    if (path === "" && method === "POST") {
      const type = req.headers()["content-type"] || "";
      if (type.includes("gzip")) {
        const plan = this.plan("example.upload", "0.1.0", {});
        return json(this.job("plan", "example.upload#0.1.0", { status: "succeeded", finishedAt: new Date().toISOString(), result: plan, request: {} }));
      }
      const body = req.postDataJSON();
      const [name, version] = String(body.package).split("#");
      const plan = this.plan(name, version || null, body.options || {});
      if (body.dryRun) {
        return json(this.job("plan", body.package, { status: "succeeded", finishedAt: new Date().toISOString(), packagesTotal: plan.plan.installOrder.length, packagesDone: plan.plan.installOrder.length, result: plan, request: body }), 202);
      }
      const outcome = this.nextOutcome;
      this.nextOutcome = null;
      return json(this.job("install", plan.plan.root, { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, request: body, _outcome: outcome }), 202);
    }
    m = path.match(/^\/([^/]+)\/([^/]+)$/);
    if (m) {
      const [n, v] = [decodeURIComponent(m[1]), decodeURIComponent(m[2])];
      const p = this.installed.find((x) => x.name === n && x.version === v);
      if (method === "DELETE") return json(this.job("uninstall", `${n}#${v}`), 202);
      if (!p) return json({ issue: [{ diagnostics: "not installed" }] }, 404);
      const ids = Array.from({ length: p.resourceCount }, (_, i) => ({ target: "hfs", id: `${n}-sd-${i}`, url: `https://example.org/${n}/sd/${i}`, version: v, preexisting: false, sharedWith: [] }));
      return json({ ...p, resources: { StructureDefinition: ids }, resourceSummary: { StructureDefinition: { hfs: p.resourceCount } }, source: "registry", sha1: "abc123" });
    }
    return json({ error: `unhandled ${method} ${path}` }, 500);
  };
}

async function open(page: Page, api: FakeApi, path = EP) {
  await page.route(/\/admin\/packages(\/.*)?(\?.*)?$/, api.handle);
  await signIn(page);
  await page.goto(BASE + path);
}

async function finishWizardToConfirm(page: Page) {
  const wizard = page.locator("#pkg-wizard");
  await expect(wizard.locator("#pkg-wz-tree tr")).not.toHaveCount(0);
  await expect(wizard.locator("#pkg-wz-plan .ds-alert")).toContainText("Preview (not installed)");
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard.locator("#pkg-wz-options")).toBeVisible();
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard.locator("#pkg-wz-confirm")).toBeVisible();
}

test("empty Installed view: the empty state's one action opens the install dialog", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api);
  const empty = page.locator("#pkg-installed-empty");
  await expect(empty).toBeVisible();
  // The Installed view has its own controls only.
  await expect(page.locator("#pkg-installed-q")).toBeVisible();
  await expect(page.locator("#pkg-market-q")).toHaveCount(0);
  await empty.getByRole("button", { name: "Install package" }).click();
  await expect(page.locator("#pkg-install-dialog")).toBeVisible();
  await expect(page.locator('[data-pkg-way="search"]')).toHaveAttribute("aria-selected", "true");
});

test("install by name + version: plan (preview) → options → confirm → progress → installed", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api);
  await page.locator("#pkg-install-trigger").click();
  await page.locator('[data-pkg-way="name"]').click();
  await page.locator("#pkg-byname-name").fill("example.guide");
  // Versions come from the registry (autocomplete).
  await expect(page.locator("#pkg-byname-versions option")).toHaveCount(2);
  await page.locator("#pkg-byname-version").fill("1.0.0");
  await page.locator("#pkg-install-submit").click();

  const wizard = page.locator("#pkg-wizard");
  await expect(wizard).toBeVisible();
  await expect(page.locator("#pkg-wizard-title")).toContainText("example.guide#1.0.0");
  await expect(wizard.locator("#pkg-wz-tree")).toContainText("example.base#1.0.0");
  await finishWizardToConfirm(page);
  // The confirmation names exactly what will be written.
  const install = wizard.locator("#pkg-wz-next");
  await expect(install).toHaveText("Install 2 packages (17 resources)");
  // Still a preview: nothing installed yet.
  expect(api.installed).toHaveLength(0);
  await install.click();
  await expect(wizard.locator("#pkg-wz-progress")).toBeVisible();
  await expect(wizard.locator("#pkg-wz-result")).toBeVisible({ timeout: 10_000 });
  await expect(wizard.locator("#pkg-wz-verdict .ds-alert--ok")).toBeVisible();
  await wizard.locator("#pkg-wz-next").click();
  const rows = page.locator("#pkg-installed-rows tr");
  await expect(rows).toHaveCount(2);
  await expect(page.locator("#pkg-installed-rows")).toContainText("example.guide");
  await expect(page.locator('#pkg-installed-rows .ds-badge[data-kind="dependency"]')).toHaveCount(1);
});

test("a preview that was never installed says so and offers Continue install", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api);
  // Registry search → choose → the wizard plans, then the user closes it.
  await page.locator("#pkg-install-trigger").click();
  await page.locator("#pkg-search-q").fill("example guide");
  await page.locator("#pkg-search-q").fill("example.guide");
  await page.locator("#pkg-search-rows tr").filter({ hasText: "example.guide" }).getByRole("button", { name: "Choose" }).click();
  const wizard = page.locator("#pkg-wizard");
  await expect(wizard.locator("#pkg-wz-tree tr")).not.toHaveCount(0);
  await wizard.locator("#pkg-wz-cancel").click();
  await expect(wizard).toBeHidden();

  const notice = page.locator("#pkg-preview-notice");
  await expect(notice).toBeVisible();
  await expect(notice).toContainText("example.guide");

  // The Jobs view labels the plan job "preview (not installed)" and offers the same.
  await page.locator('a.ds-segmented__item[href="?view=jobs"]').click();
  await expect(page).toHaveURL(/view=jobs/);
  const row = page.locator("#pkg-jobs-rows tr").first();
  await expect(row.locator('.ds-badge[data-kind="plan"]')).toHaveText("preview (not installed)");
  await row.getByRole("button", { name: "Continue install" }).click();
  // Continue lands on the confirmation with the plan's figures.
  await expect(wizard.locator("#pkg-wz-confirm")).toBeVisible();
  await expect(wizard.locator("#pkg-wz-next")).toHaveText("Install 2 packages (17 resources)");
});

test("upload a .tgz: the uploaded package's plan opens in the wizard", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api);
  await page.locator("#pkg-install-trigger").click();
  await page.locator('[data-pkg-way="upload"]').click();
  await expect(page.locator("#pkg-drop")).toBeVisible();
  await page.locator("#pkg-file").setInputFiles({ name: "example.upload-0.1.0.tgz", mimeType: "application/gzip", buffer: Buffer.from([0x1f, 0x8b, 0, 0]) });
  const wizard = page.locator("#pkg-wizard");
  await expect(wizard).toBeVisible();
  await expect(wizard.locator("#pkg-wz-tree")).toContainText("example.upload#0.1.0");
  await finishWizardToConfirm(page);
  await expect(wizard.locator("#pkg-wz-next")).toHaveText("Install 1 package (3 resources)");
});

test("upgrade and remove: newer versions offer Upgrade; removing a dependency names its dependents", async ({ page }) => {
  const api = new FakeApi();
  api.install("example.base", "1.0.0", false);
  api.install("example.guide", "1.0.0");
  await open(page, api);
  const guide = page.locator("#pkg-installed-rows tr").filter({ hasText: "example.guide" });
  await expect(guide.locator('.ds-badge[data-kind="update"]')).toContainText("1.1.0");
  // The status filter narrows to updates (and replaces the URL).
  await page.locator("#pkg-installed-status").selectOption("update");
  await expect(page).toHaveURL(/status=update/);
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
  await page.locator("#pkg-installed-status").selectOption("");

  // Removing the dependency is refused while the guide needs it.
  const base = page.locator("#pkg-installed-rows tr").filter({ hasText: "example.base" });
  await base.getByRole("button", { name: "Remove…" }).click();
  const dialog = page.locator("#pkg-remove-dialog");
  await expect(dialog).toBeVisible();
  await expect(dialog.locator("#pkg-remove-blocked")).toContainText("example.guide#1.0.0");
  await expect(dialog.locator("#pkg-remove-input")).toBeDisabled();
  await dialog.getByRole("button", { name: "Cancel" }).click();

  // Upgrade goes through the wizard with the newer version.
  await guide.getByRole("button", { name: "Upgrade to 1.1.0" }).click();
  const wizard = page.locator("#pkg-wizard");
  await expect(page.locator("#pkg-wizard-title")).toContainText("example.guide#1.1.0");
  await expect(wizard.locator('#pkg-wz-tree .ds-badge[data-kind="upgrade"]')).toBeVisible();
  await wizard.locator("#pkg-wz-cancel").click();

  // The guide itself removes after the typed confirmation.
  await page.locator("#pkg-installed-rows tr").filter({ hasText: "example.guide" }).getByRole("button", { name: "Remove…" }).click();
  await expect(dialog.locator("#pkg-remove-blocked")).toBeHidden();
  await dialog.locator("#pkg-remove-input").fill("example.guide");
  await dialog.locator("#pkg-remove-submit").click();
  await expect(dialog).toBeHidden({ timeout: 10_000 });
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
});

test("marketplace: facets with counts, paging as links, the guide's detail panel", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api, EP + "?view=market");
  const rows = page.locator("#pkg-market-rows tr");
  await expect(rows).toHaveCount(25);
  await expect(page.locator("#pkg-count")).toContainText("38");
  // Paging is a link (in-place navigation), not an endless wall.
  await page.locator(".ds-pg-foot a[rel=next]").click();
  await expect(page).toHaveURL(/page=2/);
  await expect(rows).toHaveCount(13);
  // A facet narrows and resets the page.
  const facet = page.locator("#pkg-facet-list a.ds-filter-rail__item").filter({ hasText: "Financial" });
  await expect(facet.locator(".count")).toHaveText("11");
  await facet.click();
  await expect(page).toHaveURL(/category=Financial/);
  await expect(page).not.toHaveURL(/page=2/);
  await expect(rows).toHaveCount(11);
  await expect(page.locator("#pkg-facet-list a[aria-current=true]").filter({ hasText: "Financial" })).toBeVisible();
  // Clearing the facet and searching in the toolbar.
  await page.locator("#pkg-facet-list a[aria-current=true]").filter({ hasText: "Financial" }).click();
  await page.locator("#pkg-market-q").fill("example guide");
  await page.locator("#pkg-market-q").fill("Example Guide");
  await expect(rows).toHaveCount(1);
  await expect(page).toHaveURL(/q=Example/);
  // The row opens the detail panel: versions with dates, install.
  await rows.first().locator("a.ds-row-link").click();
  const detail = page.locator("#pkg-market-detail");
  await expect(detail).toBeVisible();
  await expect(page.locator("#pkg-market-detail-title")).toHaveText("Example Guide");
  await expect(detail.locator("#pkg-md-versions tr")).toHaveCount(2);
  await detail.locator("#pkg-md-install").click();
  await expect(page.locator("#pkg-wizard")).toBeVisible();
  await expect(page.locator("#pkg-wizard-title")).toContainText("example.guide#1.1.0");
});

test("jobs view follows a running install to its end without a reload", async ({ page }) => {
  const api = new FakeApi();
  const plan = api.plan("example.base", "1.0.0", {});
  api.job("install", "example.base#1.0.0", { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root });
  await open(page, api, EP + "?view=jobs");
  const row = page.locator("#pkg-jobs-rows tr").first();
  await expect(row.locator('.ds-badge[data-kind="succeeded"]')).toBeVisible({ timeout: 8000 });
  await expect(row.locator("progress")).toHaveAttribute("value", "100");
  // Nothing left running: polling stops.
  const settled = api.listCalls;
  await page.waitForTimeout(4500);
  expect(api.listCalls).toBe(settled);
});

test("detail page: facts, resources by type, versions; back returns to the filtered list", async ({ page }) => {
  const api = new FakeApi();
  api.install("example.base", "1.0.0", false);
  api.install("example.guide", "1.0.0");
  await open(page, api, EP + "?q=guide");
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
  await page.locator("#pkg-installed-rows a.ds-row-link").first().click();
  await expect(page).toHaveURL(/\/example\.guide\/1\.0\.0/);
  await expect(page.locator("#pkg-meta")).toContainText("1.0.0");
  await expect(page.locator("#pkg-types tr").first()).toContainText("StructureDefinition");
  await expect(page.locator("#pkg-deps")).toContainText("example.base#1.0.0");
  await expect(page.locator("#pkg-versions tr")).toHaveCount(2);
  await expect(page.locator("#pkg-upgrade")).toHaveText("Upgrade to 1.1.0");
  // The resources of one type open the Resources browser filtered to them.
  await expect(page.locator("#pkg-types a.ds-btn").first()).toHaveAttribute("href", /_id%3Dexample\.guide-sd-0/);
  // Back goes to the list exactly as it was filtered.
  await page.locator("a[data-origin-back]").click();
  await expect(page).toHaveURL(/data\/packages\?q=guide/);
  await expect(page.locator("#pkg-installed-q")).toHaveValue("guide");
});

test("zh-Hant: a preview job reads 預覽（未安裝）", async ({ page, context }) => {
  const api = new FakeApi();
  const plan = api.plan("example.base", "1.0.0", {});
  api.job("plan", "example.base#1.0.0", { status: "succeeded", finishedAt: new Date().toISOString(), result: plan });
  await context.addCookies([{ name: "hfs_lang", value: "zh-Hant", url: BASE }]);
  await open(page, api, EP + "?view=jobs");
  await expect(page.locator('#pkg-jobs-rows .ds-badge[data-kind="plan"]')).toHaveText("預覽（未安裝）");
  await expect(page.locator("#pkg-jobs-rows")).toContainText("繼續安裝");
  await expect(page.locator("#pkg-preview-notice")).toContainText("安裝尚未完成");
});

// ---------------------------------------------------------------- explained failures

const BACKPORT = "hl7.fhir.uv.subscriptions-backport.r4#1.1.0";
// What the server reports for the owner's case: the R4B SubscriptionStatus
// example the .r4 edition ships, skipped on an R4 endpoint.
const SKIPPED_EXAMPLE = {
  package: BACKPORT,
  resource: "SubscriptionStatus/r4b-notification-status",
  message: "skipped example/SubscriptionStatus-r4b-notification-status.json: SubscriptionStatus is not a FHIR R4 resource type",
  code: "resource_type_not_in_version",
  details: {
    resourceType: "SubscriptionStatus", fhirVersion: "R4", availableIn: ["R4B", "R5", "R6"],
    path: "example/SubscriptionStatus-r4b-notification-status.json", example: true, id: "r4b-notification-status",
  },
};

async function installBackport(page: Page, api: FakeApi, outcome: FakeApi["nextOutcome"]) {
  api.nextOutcome = outcome;
  await open(page, api);
  await page.locator("#pkg-install-trigger").click();
  await page.locator('[data-pkg-way="name"]').click();
  await page.locator("#pkg-byname-name").fill("hl7.fhir.uv.subscriptions-backport.r4");
  await page.locator("#pkg-byname-version").fill("1.1.0");
  await page.locator("#pkg-install-submit").click();
  await finishWizardToConfirm(page);
  await page.locator("#pkg-wizard #pkg-wz-next").click();
  await expect(page.locator("#pkg-wz-result")).toBeVisible({ timeout: 10_000 });
}

test("an example of another FHIR release is a skipped item, explained — not an error", async ({ page }) => {
  const api = new FakeApi();
  await installBackport(page, api, { status: "succeeded", warnings: [SKIPPED_EXAMPLE] });
  const verdict = page.locator("#pkg-wz-verdict .ds-alert");
  await expect(verdict).toHaveClass(/ds-alert--warn/);
  await expect(verdict).toContainText("skipped: 1");
  await expect(verdict).not.toContainText("errors:");
  const group = page.locator('#pkg-wz-explain [data-explain="resource_type_not_in_version"]');
  await expect(group).toHaveCount(1);
  await expect(group).toHaveAttribute("data-explain-severity", "warning");
  await expect(group).toHaveClass(/ds-alert--warn/);
  await expect(group.locator(".ds-alert__title")).toHaveText("Examples for another FHIR release skipped (1)");
  await expect(group).toContainText("SubscriptionStatus is a resource type of R4B / R5 / R6; this endpoint is FHIR R4.");
  await expect(group).toContainText("the package's own definitions are not affected");
  await expect(group.locator("[data-explain-action]")).toHaveText(
    "What to do: To use it, install hl7.fhir.uv.subscriptions-backport.r4b into a FHIR R4B endpoint.",
  );
  // No retry for content: nothing to try again.
  await expect(group.getByRole("button")).toHaveCount(0);
  // The raw message stays one click away.
  const raw = group.locator("[data-explain-raw]");
  await expect(raw.locator("pre")).toBeHidden();
  await raw.locator("summary").click();
  await expect(raw.locator("pre")).toContainText("example/SubscriptionStatus-r4b-notification-status.json");
  await expect(raw.locator("pre")).toContainText("is not a FHIR R4 resource type");
});

test("zh-Hant: the skipped example reads in the owner's words", async ({ page, context }) => {
  const api = new FakeApi();
  api.nextOutcome = { status: "succeeded", warnings: [SKIPPED_EXAMPLE] };
  const plan = api.plan("hl7.fhir.uv.subscriptions-backport.r4", "1.1.0", {});
  const job = api.job("install", BACKPORT, { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, request: { package: BACKPORT }, _outcome: api.nextOutcome });
  api.advance(job);
  api.advance(job);
  await context.addCookies([{ name: "hfs_lang", value: "zh-Hant", url: BASE }]);
  await open(page, api, EP + "?view=jobs&job=" + job.id);
  const group = page.locator('#pkg-wz-explain [data-explain="resource_type_not_in_version"]');
  await expect(group.locator(".ds-alert__title")).toHaveText("跳過 1 個其他版本的範例");
  await expect(group).toContainText("SubscriptionStatus 是 R4B / R5 / R6 才有的資源類型，此端點是 R4。這是套件附帶的另一版本範例，不影響套件的定義。");
  await expect(group.locator("[data-explain-action]")).toHaveText("建議做法： 要使用它，請在 R4B 端點安裝 hl7.fhir.uv.subscriptions-backport.r4b。");
});

test("real failures group by cause; an outage offers Retry failed items, which runs a retry job", async ({ page }) => {
  const api = new FakeApi();
  await installBackport(page, api, {
    status: "completed-with-errors",
    errors: [
      { package: BACKPORT, resource: "1 CodeSystem (terminology server)", message: "terminology import HTTP 502: ", code: "terminology_unreachable", retryable: true,
        details: { resourceType: "CodeSystem", package: BACKPORT, count: 1, paths: ["CodeSystem-backport-content-code-system.json"] } },
      { package: BACKPORT, resource: "1 ValueSet (terminology server)", message: "terminology import HTTP 502: ", code: "terminology_unreachable", retryable: true,
        details: { resourceType: "ValueSet", package: BACKPORT, count: 1, paths: ["ValueSet-backport-content-value-set.json"] } },
      { package: BACKPORT, resource: "Basic/broken", message: "expected value at line 1 column 1", code: "invalid_json",
        details: { resourceType: "Basic", path: "Basic-broken.json", example: false } },
    ],
    warnings: [SKIPPED_EXAMPLE],
  });
  await expect(page.locator("#pkg-wz-verdict .ds-alert--warn")).toContainText("errors: 3");
  const groups = page.locator("#pkg-wz-explain [data-explain]");
  // Failures first (one group per cause), then the skipped items.
  await expect(groups).toHaveCount(3);
  await expect(groups.nth(0)).toHaveAttribute("data-explain", "terminology_unreachable");
  await expect(groups.nth(0).locator(".ds-alert__title")).toHaveText("Terminology not sent: terminology server unreachable (2)");
  await expect(groups.nth(0)).toHaveClass(/ds-alert--danger/);
  await expect(groups.nth(1)).toHaveAttribute("data-explain", "invalid_json");
  await expect(groups.nth(1).getByRole("button")).toHaveCount(0);
  await expect(groups.nth(2)).toHaveAttribute("data-explain-severity", "warning");

  const retry = groups.nth(0).getByRole("button", { name: "Retry failed items" });
  await expect(retry).toHaveCount(1);
  const first = api.jobs[0].id;
  await retry.click();
  await expect.poll(() => api.retried).toEqual([first]);
  await expect(page.locator("#pkg-wz-verdict .ds-alert--ok")).toBeVisible({ timeout: 10_000 });
  await expect(page.locator("#pkg-wz-notes")).toContainText(`Retry of ${first}`);
  await expect(page.locator("#pkg-wz-explain [data-explain]")).toHaveCount(0);
});
