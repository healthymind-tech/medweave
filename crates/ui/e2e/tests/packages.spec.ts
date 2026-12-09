import { gzipSync } from "node:zlib";
import { test, expect, type Page, type Route } from "@playwright/test";
import { dsSelect, dsSelectTrigger } from "../pages/ds-select";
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

// One $reindex job of the fake: per-type totals advance in order; a cancel
// stops it on the type it is on.
type RxType = { type: string; total: number; processed: number; status: string };
type RxJob = {
  id: string; status: string; total: number; processed: number; startedAt: string; completedAt?: string;
  mode?: string; scope?: string[]; startedBy?: string; cancelledBy?: string; interrupted?: boolean;
  types?: RxType[]; cleared?: string[]; errors?: { type: string; id: string; message: string; retryable: boolean }[];
};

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
  // SearchParameters the next install reports (offers $reindex).
  searchParameters = 0;
  // The endpoint's search index rebuilds ($reindex fake): each status poll
  // moves the running one on by `reindexStep` unless `reindexHold`.
  reindexJobs: RxJob[] = [];
  reindexCancels: string[] = [];
  reindexHold = false;
  reindexStep = 40;
  reindexStarts = 0;
  reindexBodies: any[] = [];
  // What the endpoint's index misses (GET $reindex-status `pending`): the
  // types with their resource counts, and why. A clean rebuild clears it.
  pending: { type: string; resources: number }[] = [];
  pendingReasons: { package?: string; kind: string; codes: string[] }[] = [];

  summary(j: Job) {
    const { id, kind, package: p, tenant, status, phase, packagesTotal, packagesDone, resourcesTotal, resourcesDone, createdAt, finishedAt } = j;
    return { id, kind, package: p, tenant, status, phase, packagesTotal, packagesDone, resourcesTotal, resourcesDone, errors: (j.errors || []).length, createdAt, finishedAt, discardedAt: j.discardedAt,
      planJob: j.planJob, consumedBy: j.consumedBy, consumedAt: j.consumedAt, supersededBy: j.supersededBy, supersededAt: j.supersededAt };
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
    if (j.status !== "running" || j._hold) return;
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
      Object.assign(j, { status: "succeeded", phase: "done", packagesDone: order.length, resourcesDone: j.resourcesTotal, finishedAt: new Date().toISOString(), fhirVersion: "R4", result: { plan: j._plan.plan, installed: order, failed: [], searchParameters: this.searchParameters } });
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
    const coded = (status: number, code: string, diagnostics: string, details: Record<string, string> = {}) => route.fulfill({
      status, contentType: "application/fhir+json",
      body: JSON.stringify({ resourceType: "OperationOutcome", issue: [{ severity: "error", code: "conflict", diagnostics,
        details: { coding: [{ system: "https://medweave.healthymind.tech/fhir/CodeSystem/error-code", code }] },
        extension: [{ url: "https://medweave.healthymind.tech/fhir/StructureDefinition/error-detail", extension: Object.entries(details).map(([url, v]) => ({ url, valueString: v })) }] }] }),
    });
    if (path === "/jobs/discard-previews" && method === "POST") {
      const open = this.jobs.filter((j) => j.kind === "plan" && j.status !== "running" && !j.discardedAt && !j.consumedAt && !j.supersededAt);
      for (const j of open) j.discardedAt = new Date().toISOString();
      return json({ discarded: open.length, jobs: open.map((j) => j.id) });
    }
    let m = path.match(/^\/jobs\/([^/]+)\/discard$/);
    if (m && method === "POST") {
      const j = this.jobs.find((x) => x.id === m![1]);
      if (!j) return json({ issue: [{ diagnostics: "no job" }] }, 404);
      if (j.kind !== "plan") return json({ resourceType: "OperationOutcome", issue: [{ severity: "error", code: "conflict", diagnostics: "only a preview (plan job) can be discarded" }] }, 409);
      j.discardedAt = j.discardedAt || new Date().toISOString();
      return json(j);
    }
    m = path.match(/^\/jobs\/([^/]+)\/retry$/);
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
        if (j.status !== "running") return json({ cancelRequested: false, job: j }, 409);
        // Like the server: what was written stays, reported per package and
        // explained (install_cancelled).
        const written = j.kind === "install" ? 3 : 0;
        const key = j._order ? j._order[0] : j.package;
        Object.assign(j, {
          status: "cancelled", phase: "cancelled", finishedAt: new Date().toISOString(),
          counts: written ? { [key]: { StructureDefinition: { written, failed: 0, skipped: 0 } } } : {},
          warnings: written ? [{ package: key, resource: "package", message: `stopped on request after writing ${written} resources of ${key}`, code: "install_cancelled", details: { package: key, written } }] : [],
          result: { installed: [], failed: [], cancelled: { written, packages: written ? [{ package: key, written }] : [] } },
        });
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
      const from = body.planJob && this.jobs.find((x) => x.id === body.planJob);
      if (!body.dryRun && from && from.discardedAt) {
        return coded(409, "preview_discarded", `the preview of ${from.package} (job ${from.id}) was discarded`, { package: from.package });
      }
      if (!body.dryRun && from && (from.consumedAt || from.supersededAt)) {
        const code = from.consumedAt ? "preview_consumed" : "preview_superseded";
        return coded(409, code, `the preview of ${from.package} (job ${from.id}) is over`, { package: from.package });
      }
      const [name, version] = String(body.package).split("#");
      const plan = this.plan(name, version || null, body.options || {});
      const now = new Date().toISOString();
      if (body.dryRun) {
        const j = this.job("plan", body.package, { status: "succeeded", finishedAt: now, packagesTotal: plan.plan.installOrder.length, packagesDone: plan.plan.installOrder.length, result: plan, request: body, planJob: body.planJob });
        // Like the server: a re-plan supersedes the preview it names.
        if (from && from.kind === "plan" && !from.discardedAt && !from.consumedAt && !from.supersededAt) Object.assign(from, { supersededBy: j.id, supersededAt: now });
        return json(j, 202);
      }
      const outcome = this.nextOutcome;
      this.nextOutcome = null;
      const j = this.job("install", plan.plan.root, { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, request: body, _outcome: outcome, planJob: body.planJob });
      // …and an install consumes the preview it continues.
      if (from && from.kind === "plan") Object.assign(from, { consumedBy: j.id, consumedAt: now });
      return json(j, 202);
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

  // The endpoint's $reindex / $reindex-status (FHIR Parameters), with the
  // server's `pending` parameter while something is pending.
  pendingParam() {
    if (!this.pending.length) return [];
    return [{ name: "pending", part: [
      { name: "resources", valueInteger: this.pending.reduce((a, t) => a + t.resources, 0) },
      { name: "since", valueInstant: "2026-12-09T08:00:00Z" },
      ...this.pending.map((t) => ({ name: "type", part: [{ name: "resourceType", valueCode: t.type }, { name: "resources", valueInteger: t.resources }] })),
      ...this.pendingReasons.map((r) => ({ name: "reason", part: [
        ...(r.package ? [{ name: "package", valueString: r.package }] : []),
        { name: "kind", valueCode: r.kind }, { name: "count", valueInteger: r.codes.length },
        ...r.codes.map((c) => ({ name: "code", valueCode: c })),
      ] })),
    ] }];
  }

  // Spreads a job's processed count over its types, in order.
  syncTypes(r: RxJob, stop?: string) {
    let left = r.processed;
    for (const t of r.types || []) {
      t.processed = Math.min(t.total, left);
      left -= t.processed;
      t.status = t.processed >= t.total ? "completed" : t.processed > 0 ? (stop || "running") : stop ? "cancelled" : "pending";
    }
  }

  // A finished rebuild already in the history.
  pastRebuild(extra: Partial<RxJob>): RxJob {
    const n = this.reindexJobs.length + 1;
    const r: RxJob = { id: `rx-past-${n}`, status: "completed", total: 0, processed: 0, mode: "pending", startedBy: "Ada Admin",
      startedAt: new Date(Date.now() - 3_600_000 * (10 - n)).toISOString(), ...extra };
    r.completedAt = r.completedAt || new Date(Date.parse(r.startedAt) + 42_000).toISOString();
    this.reindexJobs.push(r);
    return r;
  }

  reindex = async (route: Route) => {
    const req = route.request();
    const url = new URL(req.url());
    const jobStatus = (r: RxJob) => ({ inprogress: "running", queued: "queued", completed: r.errors?.length ? "completed-with-errors" : "succeeded", failed: "failed", cancelled: "cancelled" } as any)[r.status];
    const params = (r: RxJob) => ({ resourceType: "Parameters", parameter: [
      { name: "jobId", valueString: r.id }, { name: "status", valueCode: r.status }, { name: "total", valueInteger: r.total },
      { name: "processed", valueInteger: r.processed }, { name: "entriesCreated", valueInteger: r.processed * 3 }, { name: "errorCount", valueInteger: (r.errors || []).length }, { name: "startedAt", valueDateTime: r.startedAt },
      ...(r.completedAt ? [{ name: "completedAt", valueDateTime: r.completedAt }] : []),
      ...(r.interrupted ? [{ name: "errorMessage", valueString: "The server stopped while this rebuild was running." }] : []),
      ...(r.errors || []).map((e) => ({ name: "error", part: [
        { name: "resourceType", valueCode: e.type }, { name: "resourceId", valueId: e.id }, { name: "message", valueString: e.message },
        { name: "retryable", valueBoolean: e.retryable }, { name: "code", valueCode: e.retryable ? "storage_error" : "reindex_resource_rejected" },
      ] })),
      { name: "jobStatus", valueCode: jobStatus(r) }, { name: "createdAt", valueDateTime: r.startedAt },
      ...(r.startedBy ? [{ name: "startedBy", valueString: r.startedBy }] : []),
      { name: "mode", valueCode: r.mode || "pending" },
      ...(r.scope || []).map((t) => ({ name: "scopeType", valueCode: t })),
      ...(r.cancelledBy ? [{ name: "cancelledBy", valueString: r.cancelledBy }] : []),
      ...(r.interrupted ? [{ name: "interrupted", valueBoolean: true }, { name: "errorCode", valueCode: "reindex_interrupted" }] : []),
      ...(r.types || []).map((t) => ({ name: "type", part: [
        { name: "resourceType", valueCode: t.type }, { name: "status", valueCode: t.status }, { name: "total", valueInteger: t.total },
        { name: "processed", valueInteger: t.processed }, { name: "entries", valueInteger: t.processed * 3 },
        { name: "errorCount", valueInteger: (r.errors || []).filter((e) => e.type === t.type).length }, { name: "retryableErrors", valueInteger: 0 },
        ...(t.status !== "pending" ? [{ name: "startedAt", valueDateTime: r.startedAt }] : []),
        ...(["completed", "cancelled", "failed"].includes(t.status) && t.processed ? [{ name: "completedAt", valueDateTime: r.completedAt || r.startedAt }] : []),
      ] })),
      ...(r.cleared && r.cleared.length ? [{ name: "cleared", part: r.cleared.map((t) => ({ name: "resourceType", valueCode: t })) }] : []),
    ] });
    const json = (body: any, status = 200) => route.fulfill({ status, contentType: "application/fhir+json", body: JSON.stringify(body) });
    const running = this.reindexJobs.find((r) => r.status === "inprogress");
    if (/\/\$reindex$/.test(url.pathname) && req.method() === "POST") {
      if (running) {
        return json({ resourceType: "OperationOutcome", issue: [{ severity: "error", code: "conflict", diagnostics: "already running",
          details: { coding: [{ system: "https://medweave.healthymind.tech/fhir/CodeSystem/error-code", code: "reindex_running" }] },
          extension: [{ url: "https://medweave.healthymind.tech/fhir/StructureDefinition/error-detail", extension: [{ url: "jobId", valueString: running.id }] }] }] }, 409);
      }
      this.reindexBodies.push(req.postDataJSON());
      if (!this.pending.length) return json({ resourceType: "Parameters", parameter: [{ name: "status", valueString: "nothing-pending" }] });
      this.reindexStarts += 1;
      const total = this.pending.reduce((a, t) => a + t.resources, 0);
      const r: RxJob = { id: `rx-${this.reindexStarts}`, status: "inprogress", total, processed: 0, startedAt: new Date().toISOString(),
        mode: "pending", scope: this.pending.map((t) => t.type), startedBy: "Ada Admin",
        types: this.pending.map((t) => ({ type: t.type, total: t.resources, processed: 0, status: "pending" })) };
      this.reindexJobs.push(r);
      return json({ resourceType: "Parameters", parameter: [{ name: "jobId", valueString: r.id }, { name: "status", valueString: "queued" }] }, 202);
    }
    const m = url.pathname.match(/\/\$reindex-status(?:\/([^/]+))?$/);
    if (m && !m[1] && url.searchParams.get("_history") === "true") {
      const light = (r: RxJob) => params(r).parameter.filter((p: any) => p.name !== "type" && p.name !== "error");
      const list = [...this.reindexJobs].sort((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt));
      return json({ resourceType: "Parameters", parameter: list.map((r) => ({ name: "job", part: light(r) })) });
    }
    if (m && m[1] && req.method() === "DELETE") {
      const r = this.reindexJobs.find((x) => x.id === m[1]);
      if (!r) return json({ resourceType: "OperationOutcome", issue: [] }, 404);
      this.reindexCancels.push(r.id);
      if (r.status === "inprogress") {
        Object.assign(r, { status: "cancelled", completedAt: new Date(Date.parse(r.startedAt) + 5000).toISOString(), cancelledBy: "Ada Admin" });
        this.syncTypes(r, "cancelled");
        r.cleared = (r.types || []).filter((t) => t.status === "completed").map((t) => t.type);
        this.pending = this.pending.filter((t) => !(r.cleared || []).includes(t.type));
      }
      return route.fulfill({ status: 202, body: "" });
    }
    if (m) {
      const r = m[1] ? this.reindexJobs.find((x) => x.id === m[1]) : running || this.reindexJobs[this.reindexJobs.length - 1];
      if (!r) return m[1] ? json({ resourceType: "OperationOutcome", issue: [] }, 404) : json({ resourceType: "Parameters", parameter: this.pendingParam() });
      if (m[1] && r.status === "inprogress" && !this.reindexHold) {
        r.processed = Math.min(r.total, r.processed + this.reindexStep);
        this.syncTypes(r);
        if (r.processed >= r.total) {
          Object.assign(r, { status: "completed", completedAt: new Date(Date.parse(r.startedAt) + 3000).toISOString(), cleared: r.scope });
          this.pending = [];
          this.pendingReasons = [];
        }
      }
      const body = params(r);
      if (!m[1]) body.parameter.push(...(this.pendingParam() as any[]));
      return json(body);
    }
    return route.fallback();
  };
}

async function open(page: Page, api: FakeApi, path = EP) {
  await page.route(/\/admin\/packages(\/.*)?(\?.*)?$/, api.handle);
  await page.route(/\/\$reindex(-status(\/[^/?]+)?)?(\?.*)?$/, api.reindex);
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
  await expect(page.locator("#pkg-q")).toBeVisible();
  await expect(dsSelectTrigger(page.locator("#pkg-installed-status"))).toBeVisible();
  await expect(page.locator("#pkg-market-filters")).toBeHidden();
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
  await dsSelect(page.locator("#pkg-installed-status"), "update");
  await expect(page).toHaveURL(/status=update/);
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
  await dsSelect(page.locator("#pkg-installed-status"), "");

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

test("marketplace: a facet rail with counts inside the card, paging in place, the guide's detail panel", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api, EP + "?view=market");
  const rows = page.locator("#pkg-market-rows tr");
  await expect(rows).toHaveCount(25);
  await expect(page.locator("#pkg-count")).toContainText("38");
  // Paging stays on the page (pushState), not an endless wall.
  await page.locator(".ds-pg-foot").getByRole("button", { name: /Next/ }).click();
  await expect(page).toHaveURL(/page=2/);
  await expect(rows).toHaveCount(13);
  // The rail sits inside the card, left of the table, below the toolbar.
  const rail = page.locator("#pkg-facets");
  await expect(rail).toBeVisible();
  const [railBox, tableBox, toolbarBox] = await Promise.all([rail.boundingBox(), page.locator("#pkg-market-rows").boundingBox(), page.locator("#page-card .ds-pg-toolbar").boundingBox()]);
  expect(railBox!.x + railBox!.width).toBeLessThanOrEqual(tableBox!.x + 1);
  expect(railBox!.y).toBeGreaterThanOrEqual(toolbarBox!.y + toolbarBox!.height - 1);
  // A facet narrows and resets the page; its count is right-aligned.
  const financial = rail.locator('[data-facet="category"][data-value="Financial"]');
  await expect(financial.locator(".count")).toHaveText("11");
  await financial.click();
  await expect(page).toHaveURL(/category=Financial/);
  await expect(page).not.toHaveURL(/page=2/);
  await expect(rows).toHaveCount(11);
  await expect(rail.locator('[data-facet="category"][data-value="Financial"]')).toHaveAttribute("aria-current", "true");
  // A second facet; both in the address.
  await rail.locator('[data-facet="country"][data-value="tw"]').click();
  await expect(page).toHaveURL(/country=tw/);
  await expect(page).toHaveURL(/category=Financial/);
  // A group folds.
  const countryHead = rail.locator('[data-facet-group="country"] .ds-facets__head');
  await countryHead.click();
  await expect(countryHead).toHaveAttribute("aria-expanded", "false");
  await expect(rail.locator('[data-facet="country"]').first()).toBeHidden();
  await countryHead.click();
  // Clearing the filters and searching in the toolbar.
  await page.locator("#pkg-market-clear").click();
  await expect(page).not.toHaveURL(/category=/);
  await expect(page).not.toHaveURL(/country=/);
  await expect(page.locator("#pkg-market-clear")).toHaveCount(0);
  await page.locator("#pkg-q").fill("example guide");
  await page.locator("#pkg-q").fill("Example Guide");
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
  await expect(page.locator("#pkg-q")).toHaveValue("guide");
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

// ---------------------------------------------------------------- discard a preview, cancel an install

function planJob(api: FakeApi, name = "example.base", version = "1.0.0") {
  const plan = api.plan(name, version, {});
  return api.job("plan", `${name}#${version}`, { status: "succeeded", finishedAt: new Date().toISOString(), result: plan, request: { package: `${name}#${version}`, dryRun: true, options: {} } });
}

test("a preview is discarded from its Jobs row: it leaves the list and the notice, the filter still shows it", async ({ page }) => {
  const api = new FakeApi();
  const job = planJob(api);
  await open(page, api, EP + "?view=jobs");
  await expect(page.locator("#pkg-preview-notice")).toBeVisible();
  const row = page.locator("#pkg-jobs-rows tr").first();
  await expect(row.getByRole("button", { name: "Continue install" })).toBeVisible();
  await row.getByRole("button", { name: "Discard preview" }).click();
  await expect.poll(() => job.discardedAt).toBeTruthy();
  await expect(page.locator(".ds-toast")).toContainText("Preview of example.base#1.0.0 discarded. Nothing was installed.");
  await expect(page.locator("#pkg-jobs-rows")).toContainText("No package jobs");
  await expect(page.locator("#pkg-preview-notice")).toBeHidden();
  // The "Discarded previews" filter shows it, muted, with no way to continue.
  await dsSelect(page.locator("#pkg-jobs-kind"), "discarded");
  const kept = page.locator("#pkg-jobs-rows tr").first();
  await expect(kept.locator('.ds-badge[data-kind="discarded"]')).toHaveText("discarded");
  await expect(kept.locator('.ds-badge[data-kind="discarded"]')).toHaveClass(/ds-badge--muted/);
  await expect(kept.getByRole("button", { name: "Continue install" })).toHaveCount(0);
  await expect(kept.getByRole("button", { name: "Discard preview" })).toHaveCount(0);
  // Viewing it explains why it cannot be installed, and offers a new preview.
  await kept.getByRole("button", { name: "View" }).click();
  const why = page.locator('#pkg-wz-plan-error [data-explain="preview_discarded"]');
  await expect(why).toContainText("Preview discarded");
  await expect(page.locator("#pkg-wz-next")).toBeDisabled();
  await expect(page.locator("#pkg-wz-discard")).toBeHidden();
  await expect(why.getByRole("button", { name: "Preview again" })).toBeVisible();
});

test("the notice's Discard preview is server state: gone after a reload", async ({ page }) => {
  const api = new FakeApi();
  planJob(api);
  await open(page, api);
  const notice = page.locator("#pkg-preview-notice");
  await expect(notice).toBeVisible();
  await expect(notice).toContainText("Discarding cannot be undone");
  await notice.getByRole("button", { name: "Discard preview" }).click();
  await expect(notice).toBeHidden();
  expect(api.jobs[0].discardedAt).toBeTruthy();
  await page.reload();
  await expect(page.locator("#pkg-installed-empty")).toBeVisible();
  await expect(notice).toBeHidden();
});

test("a resumed preview can be discarded from the wizard; continuing one discarded elsewhere is explained", async ({ page }) => {
  const api = new FakeApi();
  const first = planJob(api, "example.base");
  await open(page, api, EP + "?view=jobs");
  const wizard = page.locator("#pkg-wizard");
  await page.locator("#pkg-jobs-rows tr").first().getByRole("button", { name: "Continue install" }).click();
  await expect(wizard.locator("#pkg-wz-confirm")).toBeVisible();
  await wizard.locator("#pkg-wz-discard").click();
  await expect(wizard).toBeHidden();
  expect(first.discardedAt).toBeTruthy();

  // Another preview, discarded by someone else while it is open here.
  const second = planJob(api, "example.guide", "1.1.0");
  await page.reload();
  await page.locator("#pkg-jobs-rows tr").first().getByRole("button", { name: "Continue install" }).click();
  await expect(wizard.locator("#pkg-wz-confirm")).toBeVisible();
  second.discardedAt = new Date().toISOString();
  await wizard.locator("#pkg-wz-next").click();
  const why = wizard.locator('#pkg-wz-plan-error [data-explain="preview_discarded"]');
  await expect(why).toContainText("Preview discarded");
  await expect(why).toContainText("example.guide#1.1.0");
  await expect(wizard.locator("#pkg-wz-next")).toBeDisabled();
  expect(api.jobs.filter((j) => j.kind === "install")).toHaveLength(0);
  // Preview again: a new plan, which can be installed.
  await why.getByRole("button", { name: "Preview again" }).click();
  await expect(wizard.locator("#pkg-wz-next")).toBeEnabled();
  expect(api.jobs.filter((j) => j.kind === "plan")).toHaveLength(3);
});

test("several finished previews: Clear finished previews discards them all", async ({ page }) => {
  const api = new FakeApi();
  planJob(api, "example.base");
  planJob(api, "example.guide", "1.1.0");
  planJob(api, "example.upload", "0.1.0");
  await open(page, api, EP + "?view=jobs");
  const all = page.locator("#pkg-jobs-discard-all");
  await expect(all).toHaveText("Clear finished previews (3)");
  await all.click();
  await expect(page.locator(".ds-toast")).toContainText("Discarded 3 previews");
  await expect(page.locator("#pkg-jobs-rows")).toContainText("No package jobs");
  await expect(all).toBeHidden();
  expect(api.jobs.every((j) => j.discardedAt)).toBe(true);
});

test("a running install is cancelled from its row; the result explains what was already written", async ({ page }) => {
  const api = new FakeApi();
  const plan = api.plan("example.guide", "1.1.0", {});
  api.job("install", "example.guide#1.1.0", { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, _hold: true, phase: "writing" });
  await open(page, api, EP + "?view=jobs");
  const row = page.locator("#pkg-jobs-rows tr").first();
  await expect(row.locator('.ds-badge[data-kind="running"]')).toBeVisible();
  await row.getByRole("button", { name: "Cancel install" }).click();
  await expect(row.locator('.ds-badge[data-kind="cancelled"]')).toBeVisible();
  await expect(row.getByRole("button", { name: "Cancel install" })).toHaveCount(0);
  await row.getByRole("button", { name: "View" }).click();
  await expect(page.locator("#pkg-wz-verdict .ds-alert--warn")).toContainText("Stopped.");
  const kept = page.locator('#pkg-wz-explain [data-explain="install_cancelled"]');
  await expect(kept.locator(".ds-alert__title")).toHaveText("Install cancelled: 3 resources already written");
  await expect(kept).toContainText("Remove the package");
});

test("the wizard's progress step cancels the install it follows", async ({ page }) => {
  const api = new FakeApi();
  const plan = api.plan("example.base", "1.0.0", {});
  const job = api.job("install", "example.base#1.0.0", { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root, _hold: true });
  await open(page, api, EP + `?view=jobs&job=${job.id}`);
  const stop = page.locator("#pkg-wz-stop");
  await expect(stop).toHaveText("Cancel install");
  await stop.click();
  await expect(page.locator("#pkg-wz-result")).toBeVisible({ timeout: 8000 });
  expect(job.status).toBe("cancelled");
  await expect(page.locator('#pkg-wz-explain [data-explain="install_cancelled"]')).toBeVisible();
});

// ---------------------------------------------------------------- $reindex after SearchParameters

async function installWithSearchParameters(page: Page, api: FakeApi) {
  api.searchParameters = 2;
  const plan = api.plan("example.base", "1.0.0", {});
  const job = api.job("install", "example.base#1.0.0", { _plan: plan, _order: plan.plan.installOrder, _root: plan.plan.root });
  api.advance(job);
  api.advance(job);
  await open(page, api, EP + `?view=jobs&job=${job.id}`);
  await expect(page.locator("#pkg-wz-result")).toBeVisible();
  return job;
}

function pendingTypes(api: FakeApi) {
  api.pending = [{ type: "Observation", resources: 60 }, { type: "Condition", resources: 30 }, { type: "Encounter", resources: 10 }];
  api.pendingReasons = [{ package: "example.base#1.0.0", kind: "added", codes: ["obs-flag", "cond-stage"] }, { kind: "changed", codes: ["enc-class"] }];
}

test("nothing pending: the page head has no Rebuild index", async ({ page }) => {
  const api = new FakeApi();
  const status = page.waitForResponse((r) => /\$reindex-status$/.test(new URL(r.url()).pathname));
  await open(page, api);
  await status;
  await expect(page.locator("#pkg-install-trigger")).toBeVisible();
  await expect(page.locator("#pkg-reindex")).toBeHidden();
  await expect(page.getByRole("button", { name: /Rebuild index/ })).toHaveCount(0);
});

test("pending types: Rebuild index (N types) beside Install package; the info popover says what and why", async ({ page }) => {
  const api = new FakeApi();
  pendingTypes(api);
  await open(page, api);
  const head = page.locator(".ds-pg-head__actions");
  const start = head.getByRole("button", { name: "Rebuild index (3 types)" });
  await expect(start).toBeVisible();
  // Beside "Install package", before it, on the title's row.
  const [a, b] = await Promise.all([start.boundingBox(), page.locator("#pkg-install-trigger").boundingBox()]);
  expect(a!.x + a!.width).toBeLessThanOrEqual(b!.x);
  expect(Math.abs(a!.y + a!.height / 2 - (b!.y + b!.height / 2))).toBeLessThan(4);
  await head.getByRole("button", { name: "Why the search index needs a rebuild" }).click();
  const pop = page.locator("#pkg-reindex-pop");
  await expect(pop).toBeVisible();
  await expect(pop).toContainText("100 resources need a search index rebuild");
  await expect(pop.locator("[data-reindex-types] .ds-dl__row")).toHaveCount(3);
  await expect(pop.locator("[data-reindex-types]")).toContainText("Observation");
  await expect(pop.locator("[data-reindex-types]")).toContainText("60 resources");
  await expect(pop.locator("[data-reindex-reasons]")).toContainText("example.base#1.0.0: 2 SearchParameters added (obs-flag, cond-stage)");
  await expect(pop.locator("[data-reindex-reasons]")).toContainText("Written directly: 1 SearchParameters changed (enc-class)");
  await page.keyboard.press("Escape");
  await expect(pop).toBeHidden();
  expect(api.reindexStarts).toBe(0);
});

test("Rebuild index turns into its progress in the head, then a notice, and the button is gone", async ({ page }) => {
  const api = new FakeApi();
  pendingTypes(api);
  api.reindexStep = 25;
  await open(page, api);
  const start = page.getByRole("button", { name: "Rebuild index (3 types)" });
  await start.click();
  const meter = page.locator(".ds-pg-head__actions #pkg-reindex-progress");
  await expect(meter).toBeVisible();
  await expect(start).toBeHidden();
  await expect(meter).toContainText("Rebuilding index");
  await expect(meter).toContainText("/ 100");
  await expect(page.locator(".ds-toast")).toContainText("Search index rebuilt: 100 resources (3 s)", { timeout: 10_000 });
  await expect(page.locator("#pkg-reindex")).toBeHidden();
  expect(api.reindexStarts).toBe(1);
  // Exactly the pending types: the server is asked to rebuild what is pending.
  expect(api.reindexBodies[0]).toEqual({ resourceType: "Parameters", parameter: [{ name: "pending", valueBoolean: true }] });
});

test("a running rebuild survives a reload: progress in the head, never a second start", async ({ page }) => {
  const api = new FakeApi();
  pendingTypes(api);
  api.reindexHold = true;
  await open(page, api);
  await page.getByRole("button", { name: "Rebuild index (3 types)" }).click();
  await expect(page.locator("#pkg-reindex-progress")).toBeVisible();
  api.reindexJobs[0].processed = 40;
  await page.reload();
  const meter = page.locator(".ds-pg-head__actions #pkg-reindex-progress");
  await expect(meter).toContainText("40 / 100");
  await expect(page.locator("#pkg-reindex-start")).toBeHidden();
  api.reindexHold = false;
  await expect(page.locator("#pkg-reindex")).toBeHidden({ timeout: 10_000 });
  expect(api.reindexStarts).toBe(1);
});

test("the install result names the new SearchParameters and points at the head — no rebuild in the dialog", async ({ page }) => {
  const api = new FakeApi();
  pendingTypes(api);
  await installWithSearchParameters(page, api);
  const notice = page.locator("#pkg-wz-notes [data-reindex-notice]");
  await expect(notice).toBeVisible();
  await expect(notice).toContainText("This install added 2 SearchParameters. Existing data needs a search index rebuild");
  await expect(page.locator("#pkg-wizard").getByRole("button", { name: /Rebuild index \(|Start \$reindex/ })).toHaveCount(0);
  await notice.getByRole("button", { name: "Go to “Rebuild index”" }).click();
  await expect(page.locator("#pkg-wizard")).toBeHidden();
  await expect(page.locator("#pkg-reindex-start")).toBeFocused();
  expect(api.reindexStarts).toBe(0);
});

test("the install result says nothing about a rebuild when nothing is pending (no existing data)", async ({ page }) => {
  const api = new FakeApi();
  await installWithSearchParameters(page, api);
  await expect(page.locator("#pkg-wz-result")).toBeVisible();
  await page.waitForTimeout(300);
  await expect(page.locator("#pkg-wz-notes [data-reindex-notice]")).toBeHidden();
});

test("zh-Hant: the head reads 重建索引（3 種類型） and the install notice uses the owner's words", async ({ page, context }) => {
  const api = new FakeApi();
  pendingTypes(api);
  await context.addCookies([{ name: "hfs_lang", value: "zh-Hant", url: BASE }]);
  await installWithSearchParameters(page, api);
  await expect(page.getByRole("button", { name: "重建索引（3 種類型）" })).toBeVisible();
  await expect(page.locator("#pkg-wz-notes [data-reindex-notice]")).toContainText(
    "此安裝新增了 2 個 SearchParameter，既有資料需重建索引後才能以這些參數搜尋 — 使用頁首的「重建索引」",
  );
});

// ---------------------------------------------------------------- rebuilds are jobs

function rebuildHistory(api: FakeApi) {
  api.pastRebuild({ mode: "whole", total: 1200, processed: 1200, cleared: [],
    types: [{ type: "Patient", total: 700, processed: 700, status: "completed" }, { type: "Observation", total: 500, processed: 500, status: "completed" }] });
  api.pastRebuild({ id: "rx-errors", mode: "types", scope: ["Observation", "Patient", "Condition", "Encounter", "Procedure"], total: 300, processed: 300,
    types: [{ type: "Observation", total: 200, processed: 200, status: "completed" }, { type: "Patient", total: 100, processed: 100, status: "completed" }],
    cleared: ["Patient"],
    errors: [
      { type: "Observation", id: "obs-17", message: "document has more than 10000 nested objects", retryable: false },
      { type: "Observation", id: "obs-18", message: "document has more than 10000 nested objects", retryable: false },
    ] });
  api.pastRebuild({ id: "rx-stopped", status: "failed", mode: "pending", scope: ["Encounter"], total: 80, processed: 30, interrupted: true,
    types: [{ type: "Encounter", total: 80, processed: 30, status: "failed" }] });
}

test("Jobs: a running rebuild sits beside package jobs with its kind, scope, progress and actions; the kind filter keeps only rebuilds", async ({ page }) => {
  const api = new FakeApi();
  rebuildHistory(api);
  api.pending = [{ type: "Observation", resources: 60 }, { type: "Patient", resources: 40 }, { type: "Condition", resources: 20 }];
  api.reindexHold = true;
  const install = api.job("install", "example.guide#1.1.0", { _hold: true, packagesTotal: 2, packagesDone: 0, resourcesTotal: 17, resourcesDone: 6 });
  await open(page, api);
  await page.getByRole("button", { name: "Rebuild index (3 types)" }).click();
  await expect(page.locator("#pkg-reindex-progress")).toBeVisible();
  api.reindexJobs[api.reindexJobs.length - 1].processed = 70;
  api.syncTypes(api.reindexJobs[api.reindexJobs.length - 1]);
  await page.locator(".ds-segmented").getByRole("link", { name: "Jobs" }).click();
  const rows = page.locator("#pkg-jobs-rows");
  const rebuilds = rows.locator('tr[data-kind="reindex"]');
  await expect(rebuilds).toHaveCount(4);
  const live = rebuilds.first();
  await expect(live).toContainText("Observation, Patient …(+1)");
  await expect(live).toContainText("Started by Ada Admin");
  await expect(live.locator('.ds-badge[data-kind="reindex"]')).toHaveText("Index rebuild");
  await expect(live.locator('.ds-badge[data-kind="running"]')).toBeVisible();
  await expect(live.locator("progress")).toHaveAttribute("value", "58");
  await expect(live).toContainText("70 / 120");
  await expect(live.getByRole("button", { name: "Cancel" })).toBeVisible();
  // The package install is in the same list.
  await expect(rows.locator("tr", { hasText: install.package })).toHaveCount(1);
  // Finished ones: whole endpoint, with errors, interrupted.
  await expect(rebuilds.filter({ hasText: "Whole endpoint" })).toHaveCount(1);
  await expect(rebuilds.filter({ hasText: "Observation, Patient …(+3)" }).locator('.ds-badge[data-kind="errors"]')).toHaveText("2");
  await expect(rebuilds.filter({ hasText: "Encounter" }).locator('.ds-badge[data-kind="interrupted"]')).toBeVisible();
  for (const r of await rebuilds.all()) await expect(r.locator('.ds-badge[data-kind="cancelled"]')).toHaveCount(0);

  // Kind filter: only rebuilds.
  await dsSelect(page.locator("#pkg-jobs-kind"), "reindex");
  await expect(page).toHaveURL(/kind=reindex/);
  await expect(rows.locator("tr")).toHaveCount(4);
  await expect(rows.locator("tr", { hasText: install.package })).toHaveCount(0);

  // Cancel from the row: it stops on the type it is on.
  await live.getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator(".ds-toast", { hasText: "Cancelling the search index rebuild" })).toBeVisible();
  expect(api.reindexCancels).toHaveLength(1);
  await expect(rebuilds.first().locator('.ds-badge[data-kind="cancelled"]')).toBeVisible();
  await expect(rebuilds.first().getByRole("button", { name: "Cancel" })).toHaveCount(0);
});

test("a rebuild's record: per-type table, what it cleared, errors explained, cancel while it runs", async ({ page }) => {
  const api = new FakeApi();
  rebuildHistory(api);
  await open(page, api, EP + "?view=jobs");
  const rows = page.locator('#pkg-jobs-rows tr[data-kind="reindex"]');
  await rows.filter({ hasText: "Observation, Patient …(+3)" }).getByRole("button", { name: "View" }).click();
  const dlg = page.locator("#pkg-reindex-job");
  await expect(dlg).toBeVisible();
  await expect(page).toHaveURL(/reindex=rx-errors/);
  await expect(dlg.locator("#pkg-rj-badges")).toContainText("Index rebuild");
  await expect(dlg.locator('#pkg-rj-badges .ds-badge[data-kind="completed-with-errors"]')).toBeVisible();
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("Observation, Patient, Condition, Encounter, Procedure");
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("Named types");
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("Ada Admin");
  await expect(dlg.locator("#pkg-rj-types tr")).toHaveCount(2);
  await expect(dlg.locator('#pkg-rj-types tr[data-type="Observation"]')).toContainText("200 / 200");
  await expect(dlg.locator('#pkg-rj-types tr[data-type="Observation"] .ds-badge[data-kind="errors"]')).toHaveText("2");
  await expect(dlg.locator("[data-reindex-cleared]")).toHaveText("No longer pending: Patient");
  const explained = dlg.locator('#pkg-rj-explain [data-explain="reindex_resource_rejected"]');
  await expect(explained).toHaveCount(1);
  await expect(explained).toContainText("Resources the search index could not take (2)");
  await expect(explained).toContainText("Observation");
  await expect(dlg.locator("#pkg-rj-cancel")).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(dlg).toBeHidden();
  await expect(page).not.toHaveURL(/reindex=/);

  // Interrupted: explained, nothing cleared.
  await rows.filter({ hasText: "Encounter" }).first().getByRole("button", { name: "View" }).click();
  await expect(dlg.locator('#pkg-rj-problem [data-explain="reindex_interrupted"]')).toContainText("The server stopped during the rebuild");
  await expect(dlg.locator("[data-reindex-cleared]")).toContainText("Nothing was marked up to date");
  await page.keyboard.press("Escape");

  // A running one, opened by its address, cancelled from the dialog.
  api.pending = [{ type: "Observation", resources: 60 }, { type: "Patient", resources: 40 }];
  api.reindexHold = true;
  const live: RxJob = { id: "rx-live", status: "inprogress", total: 100, processed: 60, startedAt: new Date().toISOString(), mode: "pending",
    scope: ["Observation", "Patient"], startedBy: "Ada Admin",
    types: [{ type: "Observation", total: 60, processed: 0, status: "pending" }, { type: "Patient", total: 40, processed: 0, status: "pending" }] };
  api.reindexJobs.push(live);
  api.syncTypes(live);
  await page.goto(BASE + EP + `?view=jobs&reindex=${live.id}`);
  await expect(dlg).toBeVisible();
  await expect(dlg.locator("#pkg-rj-meter")).toBeVisible();
  await expect(dlg.locator('#pkg-rj-types tr[data-type="Observation"] .ds-badge[data-kind="completed"]')).toBeVisible();
  await expect(dlg.locator("[data-reindex-cleared]")).toHaveText("Types are marked up to date when the rebuild ends.");
  await dlg.locator("#pkg-rj-cancel").click();
  await expect(dlg.locator('#pkg-rj-badges .ds-badge[data-kind="cancelled"]')).toBeVisible();
  await expect(dlg.locator('#pkg-rj-types tr[data-type="Patient"] .ds-badge[data-kind="cancelled"]')).toBeVisible();
  await expect(dlg.locator("[data-reindex-cleared]")).toHaveText("No longer pending: Observation");
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("Cancelled by");
  await expect(dlg.locator("#pkg-rj-cancel")).toBeHidden();
  // What it did not finish is still pending: the head offers it again.
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Rebuild index (1 type)" })).toBeVisible();
});

test("the head's progress links to its job", async ({ page }) => {
  const api = new FakeApi();
  pendingTypes(api);
  api.reindexHold = true;
  await open(page, api);
  await page.getByRole("button", { name: "Rebuild index (3 types)" }).click();
  const view = page.locator(".ds-pg-head__actions #pkg-reindex-view");
  await expect(view).toBeVisible();
  await expect(view).toHaveText("View job");
  await view.click();
  const dlg = page.locator("#pkg-reindex-job");
  await expect(dlg).toBeVisible();
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("rx-1");
  await expect(dlg.locator("#pkg-rj-facts")).toContainText("Pending types (Rebuild index)");
  await expect(dlg.locator("#pkg-rj-types tr")).toHaveCount(3);
});

test("zh-Hant: rebuild rows read 重建索引 and 整個端點", async ({ page, context }) => {
  const api = new FakeApi();
  rebuildHistory(api);
  await context.addCookies([{ name: "hfs_lang", value: "zh-Hant", url: BASE }]);
  await open(page, api, EP + "?view=jobs");
  const rows = page.locator('#pkg-jobs-rows tr[data-kind="reindex"]');
  await expect(rows).toHaveCount(3);
  await expect(rows.first().locator('.ds-badge[data-kind="reindex"]')).toHaveText("重建索引");
  await expect(rows.filter({ hasText: "整個端點" })).toHaveCount(1);
  await expect(rows.filter({ hasText: "已中斷" })).toHaveCount(1);
});

// ---------------------------------------------------------------- the real server: install onto data, rebuild

// A minimal ustar archive + gzip: a package the server's .tgz upload takes.
function tgz(files: Record<string, string>): Buffer {
  const blocks: Buffer[] = [];
  for (const [name, text] of Object.entries(files)) {
    const body = Buffer.from(text, "utf8");
    const header = Buffer.alloc(512);
    header.write(name, 0);
    header.write("0000644\0", 100);
    header.write("0000000\0", 108);
    header.write("0000000\0", 116);
    header.write(body.length.toString(8).padStart(11, "0") + "\0", 124);
    header.write("00000000000\0", 136);
    header.write("0", 156);
    header.write("ustar\0", 257);
    header.write("00", 263);
    header.write("        ", 148);
    let sum = 0;
    for (const byte of header) sum += byte;
    header.write(sum.toString(8).padStart(6, "0") + "\0 ", 148);
    blocks.push(header, body, Buffer.alloc((512 - (body.length % 512)) % 512));
  }
  blocks.push(Buffer.alloc(1024));
  return gzipSync(Buffer.concat(blocks));
}

test("on the real endpoint: a package with SearchParameters over existing data offers Rebuild index; it rebuilds and leaves", async ({ page }) => {
  test.setTimeout(120_000);
  await signIn(page);
  const req = page.request;
  const name = `e2e.reindex${Date.now()}`;
  const sp = {
    resourceType: "SearchParameter", id: "e2e-basic-flag", url: `http://e2e.example.org/${name}/SearchParameter/basic-flag`,
    name: "flag", status: "active", code: "e2eflag", base: ["Basic"], type: "token", expression: "Basic.code", description: "e2e",
  };
  const pkg = tgz({
    "package/package.json": JSON.stringify({ name, version: "1.0.0", fhirVersions: ["4.0.1"], title: "E2E reindex", canonical: "http://e2e.example.org", dependencies: {} }),
    "package/SearchParameter-e2e-basic-flag.json": JSON.stringify(sp),
  });
  // Existing data of the parameter's base type.
  for (let i = 0; i < 3; i++) {
    const r = await req.post(BASE + "/Basic", { headers: { "Content-Type": "application/fhir+json" }, data: JSON.stringify({ resourceType: "Basic", code: { coding: [{ system: "http://e2e.example.org/flag", code: "flag" }], text: `e2e ${i}` } }) });
    expect(r.ok(), await r.text()).toBeTruthy();
  }
  const statusBody = async () => (await (await req.get(BASE + "/$reindex-status", { headers: { Accept: "application/fhir+json" } })).json());
  const pendingOf = (body: any) => (body.parameter || []).find((p: any) => p.name === "pending");
  const rebuildPending = async () => {
    await req.post(BASE + "/$reindex", { headers: { "Content-Type": "application/fhir+json", Prefer: "respond-async" }, data: JSON.stringify({ resourceType: "Parameters", parameter: [{ name: "pending", valueBoolean: true }] }) });
    await expect.poll(async () => !!pendingOf(await statusBody()), { timeout: 30_000 }).toBe(false);
  };
  // Start from a fresh index (another test may have left something).
  if (pendingOf(await statusBody())) await rebuildPending();

  // The package admin API takes the console session from the page (the
  // page's fetch carries the origin and CSRF token).
  await page.goto(BASE + EP);
  const admin = (method: string, path: string, body?: { b64?: string; json?: any }) =>
    page.evaluate(async ({ method, path, body }) => {
      const headers: Record<string, string> = { Accept: "application/json" };
      let data: BodyInit | undefined;
      if (body?.b64) {
        headers["Content-Type"] = "application/gzip";
        data = Uint8Array.from(atob(body.b64), (c) => c.charCodeAt(0));
      } else if (body?.json) {
        headers["Content-Type"] = "application/json";
        data = JSON.stringify(body.json);
      }
      const r = await fetch(path, { method, headers, body: data, credentials: "same-origin" });
      return { ok: r.ok, text: await r.text() };
    }, { method, path, body });
  let r = await admin("POST", "/admin/packages?wait=30", { b64: pkg.toString("base64") });
  expect(r.ok, r.text).toBeTruthy();
  r = await admin("POST", "/admin/packages?wait=30", { json: { package: `${name}#1.0.0` } });
  expect(r.ok, r.text).toBeTruthy();
  expect(JSON.parse(r.text).status).toBe("succeeded");
  try {
    await page.goto(BASE + EP);
    const start = page.getByRole("button", { name: "Rebuild index (1 type)" });
    await expect(start).toBeVisible();
    await page.locator("#pkg-reindex-why").click();
    await expect(page.locator("#pkg-reindex-pop [data-reindex-types]")).toContainText("Basic");
    await expect(page.locator("#pkg-reindex-pop [data-reindex-reasons]")).toContainText(`${name}#1.0.0: 1 SearchParameters added (e2eflag)`);
    await page.keyboard.press("Escape");
    await start.click();
    await expect(page.locator(".ds-toast")).toContainText("Search index rebuilt", { timeout: 30_000 });
    await expect(page.locator("#pkg-reindex")).toBeHidden();
    expect(pendingOf(await statusBody())).toBeFalsy();
    // The new parameter finds the data stored before it.
    const found = await (await req.get(BASE + "/Basic?e2eflag=http://e2e.example.org/flag|flag&_count=1&_total=accurate", { headers: { Accept: "application/fhir+json" } })).json();
    expect(found.total).toBeGreaterThanOrEqual(3);
  } finally {
    // Leave the endpoint as found: uninstall (a removal is pending again), rebuild.
    await admin("DELETE", `/admin/packages/${encodeURIComponent(name)}/1.0.0?wait=30`);
    if (pendingOf(await statusBody())) await rebuildPending();
  }
});

test("on the real server: the activity chip counts a running rebuild and a package install and links to the endpoint's Jobs", async ({ page }) => {
  test.setTimeout(180_000);
  await signIn(page);
  const req = page.request;
  const chip = async () => {
    const r = await req.get(BASE + "/ui/activity", { headers: { "HX-Request": "true" } });
    return r.text();
  };
  const rebuild = async () => {
    const r = await req.post(BASE + "/$reindex", {
      headers: { "Content-Type": "application/fhir+json", Prefer: "respond-async" },
      data: JSON.stringify({ resourceType: "Parameters", parameter: [{ name: "batchSize", valueInteger: 1 }] }),
    });
    const body = await r.json();
    if (r.status() === 409) return body.issue[0].extension[0].extension.find((e: any) => e.url === "jobId").valueString as string;
    expect(r.status(), JSON.stringify(body)).toBe(202);
    return body.parameter.find((p: any) => p.name === "jobId").valueString as string;
  };
  // A whole-endpoint rebuild a resource at a time: long enough to watch.
  const id = await rebuild();
  try {
    await expect.poll(chip, { timeout: 15_000 }).toMatch(/data-reindex="1"/);
    const html = await chip();
    expect(html).toContain('href="/ui/e/default/data/packages?view=jobs"');
    expect(html).toMatch(/Rebuilding the search index|jobs running/);
    // The page's chip shows it and takes you to the endpoint's Jobs.
    await page.goto(BASE + "/ui");
    const pageChip = page.locator("#activity-chip");
    await expect(pageChip).toHaveClass(/activity-chip--busy/, { timeout: 35_000 });
    await pageChip.click();
    await expect(page).toHaveURL(/\/ui\/e\/default\/data\/packages\?view=jobs/);
    const row = page.locator(`#pkg-jobs-rows tr[data-kind="reindex"]`).first();
    await expect(row).toContainText("Whole endpoint");
    await expect(row.locator('.ds-badge[data-kind="running"]')).toBeVisible();

    // A package install counts too.
    const name = `e2e.chip${Date.now()}`;
    const files: Record<string, string> = {
      "package/package.json": JSON.stringify({ name, version: "1.0.0", fhirVersions: ["4.0.1"], title: "E2E chip", canonical: "http://e2e.example.org", dependencies: {} }),
    };
    for (let i = 0; i < 400; i++) files[`package/Basic-chip-${i}.json`] = JSON.stringify({ resourceType: "Basic", id: `chip-${i}`, code: { text: `chip ${i}` } });
    const admin = (method: string, path: string, body?: { b64?: string; json?: any }) =>
      page.evaluate(async ({ method, path, body }) => {
        const headers: Record<string, string> = { Accept: "application/json" };
        let data: BodyInit | undefined;
        if (body?.b64) {
          headers["Content-Type"] = "application/gzip";
          data = Uint8Array.from(atob(body.b64), (c) => c.charCodeAt(0));
        } else if (body?.json) {
          headers["Content-Type"] = "application/json";
          data = JSON.stringify(body.json);
        }
        const r = await fetch(path, { method, headers, body: data, credentials: "same-origin" });
        return { ok: r.ok, text: await r.text() };
      }, { method, path, body });
    let r = await admin("POST", "/admin/packages?wait=30", { b64: tgz(files).toString("base64") });
    expect(r.ok, r.text).toBeTruthy();
    r = await admin("POST", "/admin/packages", { json: { package: `${name}#1.0.0`, options: { includeExamples: true } } });
    expect(r.ok, r.text).toBeTruthy();
    const job = JSON.parse(r.text);
    try {
      await expect.poll(chip, { timeout: 15_000, intervals: [100] }).toMatch(/data-packages="1"/);
    } finally {
      await expect.poll(async () => JSON.parse((await admin("GET", `/admin/packages/jobs/${job.id}?wait=30`)).text).status, { timeout: 60_000 }).not.toMatch(/queued|running/);
      await admin("DELETE", `/admin/packages/${encodeURIComponent(name)}/1.0.0?wait=30`);
    }
  } finally {
    await req.delete(BASE + `/$reindex-status/${id}`);
  }
  // Cancelled: the chip goes idle again and the job is recorded as cancelled.
  await expect.poll(chip, { timeout: 30_000 }).not.toMatch(/data-reindex=/);
  const job = await (await req.get(BASE + `/$reindex-status/${id}`, { headers: { Accept: "application/fhir+json" } })).json();
  expect(job.parameter.find((p: any) => p.name === "jobStatus").valueCode).toBe("cancelled");
});

test("zh-Hant: discard and rebuild read in the owner's words", async ({ page, context }) => {
  const api = new FakeApi();
  planJob(api);
  await context.addCookies([{ name: "hfs_lang", value: "zh-Hant", url: BASE }]);
  await open(page, api, EP + "?view=jobs");
  await expect(page.locator("#pkg-jobs-rows").getByRole("button", { name: "捨棄預覽" })).toBeVisible();
  await expect(page.locator("#pkg-preview-notice").getByRole("button", { name: "捨棄預覽" })).toBeVisible();
  await page.locator("#pkg-preview-notice").getByRole("button", { name: "捨棄預覽" }).click();
  await expect(page.locator(".ds-toast")).toContainText("已捨棄 example.base#1.0.0 的預覽");
});

// ---------------------------------------------------------------- one card, views switched in place

async function boxes(page: Page) {
  return page.evaluate(() => {
    const r = (el: Element | null) => {
      if (!el) return null;
      const b = el.getBoundingClientRect();
      return { x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.width), h: Math.round(b.height) };
    };
    const card = r(document.querySelector("#page-card"));
    const search = Array.from(document.querySelectorAll("#pkg-toolbar .ds-search")).find((el) => (el as HTMLElement).offsetParent !== null) || null;
    return {
      toolbar: (() => { const t = r(document.querySelector("#page-card .ds-pg-toolbar")); return t && { x: t.x, y: t.y, w: t.w }; })(),
      segmented: r(document.querySelector("#pkg-toolbar .ds-segmented")),
      search: r(search),
      card: card && { x: card.x, y: card.y, w: card.w },
      rail: (document.querySelector(".ds-pg-list__rail") as HTMLElement | null)?.offsetWidth || 0,
    };
  });
}

for (const width of [1440, 1920, 390]) {
  test(`views switch in place at ${width}px: no navigation, nothing moves`, async ({ page }) => {
    const api = new FakeApi();
    api.install("example.base", "1.0.0");
    planJob(api, "example.guide", "1.1.0");
    await page.setViewportSize({ width, height: 900 });
    await open(page, api);
    await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
    await page.evaluate(() => { (window as any).__pkgMarker = "kept"; });
    const navigations: string[] = [];
    page.on("request", (r) => { if (r.isNavigationRequest()) navigations.push(r.url()); });
    const seen: Record<string, any> = { installed: await boxes(page) };
    expect(seen.installed.rail).toBe(0);
    const seg = page.locator("#pkg-toolbar .ds-segmented");
    for (const [view, label, ready] of [
      ["market", "Marketplace", "#pkg-market-rows tr >> nth=24"],
      ["jobs", "Jobs", "#pkg-jobs-rows tr"],
      ["installed", "Installed", "#pkg-installed-rows tr"],
    ] as const) {
      await seg.getByRole("link", { name: label }).click();
      await expect(page).toHaveURL(new RegExp(view === "installed" ? "packages(\\?|$)" : `view=${view}`));
      await expect(page.locator(ready).first()).toBeVisible();
      await expect(seg.getByRole("link", { name: label })).toHaveAttribute("aria-current", "true");
      await expect(seg.getByRole("link", { name: label })).toBeFocused();
      seen[view] = await boxes(page);
    }
    // The market's facet rail is inside the card — no rail beside it.
    for (const v of ["market", "jobs", "installed"]) {
      expect(seen[v].toolbar, v).toEqual(seen.installed.toolbar);
      expect(seen[v].segmented, v).toEqual(seen.installed.segmented);
      expect(seen[v].search, v).toEqual(seen.installed.search);
      expect(seen[v].card, v).toEqual(seen.installed.card);
      expect(seen[v].rail, v).toBe(0);
    }
    expect(navigations).toEqual([]);
    expect(await page.evaluate(() => (window as any).__pkgMarker)).toBe("kept");
  });
}

test("each view keeps its own filters in the address; Back / Forward restore view and filters in place", async ({ page }) => {
  const api = new FakeApi();
  api.install("example.base", "1.0.0");
  api.install("example.guide", "1.0.0");
  await open(page, api);
  await page.evaluate(() => { (window as any).__pkgMarker = "kept"; });
  await page.locator("#pkg-q").fill("guide");
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
  await expect(page).toHaveURL(/q=guide/);

  const seg = page.locator("#pkg-toolbar .ds-segmented");
  await seg.getByRole("link", { name: "Marketplace" }).click();
  await expect(page).toHaveURL(/view=market/);
  await expect(page).not.toHaveURL(/q=guide/);
  await expect(page.locator("#pkg-q")).toHaveValue("");
  // Paging stays in place (it pushes an entry).
  await page.locator(".ds-pg-foot").getByRole("button", { name: /Next/ }).click();
  await expect(page).toHaveURL(/page=2/);
  // A facet replaces that entry and resets the page.
  const country = page.locator('#pkg-facet-list [data-facet="country"][data-value="tw"]');
  await country.click();
  await expect(page).toHaveURL(/country=tw/);
  await expect(page).not.toHaveURL(/page=2/);
  await expect(page.locator("#pkg-count")).toContainText(/Guides: \d+/);
  await expect(page.locator("#pkg-market-clear")).toBeVisible();

  await seg.getByRole("link", { name: "Jobs" }).click();
  await expect(page).toHaveURL(/view=jobs/);

  await page.goBack();
  await expect(page).toHaveURL(/country=tw/);
  await expect(seg.getByRole("link", { name: "Marketplace" })).toHaveAttribute("aria-current", "true");
  await expect(page.locator('#pkg-facet-list [data-facet="country"][data-value="tw"]')).toHaveAttribute("aria-current", "true");
  await page.goBack();
  await expect(page).toHaveURL(/view=market$/);
  await page.goBack();
  await expect(seg.getByRole("link", { name: "Installed" })).toHaveAttribute("aria-current", "true");
  await expect(page.locator("#pkg-q")).toHaveValue("guide");
  await expect(page.locator("#pkg-installed-rows tr")).toHaveCount(1);
  await page.goForward();
  await page.goForward();
  await expect(page.locator('#pkg-facet-list [data-facet="country"][data-value="tw"]')).toHaveAttribute("aria-current", "true");
  expect(await page.evaluate(() => (window as any).__pkgMarker)).toBe("kept");

  // A deep link opens the view with its filters.
  await page.goto(BASE + EP + "?view=market&country=tw");
  await expect(page.locator('#pkg-facet-list [data-facet="country"][data-value="tw"]')).toHaveAttribute("aria-current", "true");
  await expect(seg.getByRole("link", { name: "Marketplace" })).toHaveAttribute("aria-current", "true");
});

test("one wizard run leaves one job: a re-plan supersedes, the install consumes its preview; the install shows its plan step", async ({ page }) => {
  const api = new FakeApi();
  await open(page, api);
  await page.locator("#pkg-install-trigger").click();
  await page.locator('[data-pkg-way="name"]').click();
  await page.locator("#pkg-byname-name").fill("example.guide");
  await page.locator("#pkg-byname-version").fill("1.0.0");
  await page.locator("#pkg-install-submit").click();
  const wizard = page.locator("#pkg-wizard");
  await expect(wizard.locator("#pkg-wz-tree tr")).not.toHaveCount(0);
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard.locator("#pkg-wz-options")).toBeVisible();
  // An options change: the confirm step plans again.
  await wizard.locator("#pkg-opt-examples").check();
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard.locator("#pkg-wz-confirm")).toBeVisible();
  await expect(wizard.locator("#pkg-wz-next")).toHaveText(/Install 2 packages/);
  await expect.poll(() => api.jobs.filter((j) => j.kind === "plan").length).toBe(2);
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard.locator("#pkg-wz-result")).toBeVisible({ timeout: 10_000 });
  // The install's detail starts with the preview it came from.
  const planStep = wizard.locator("#pkg-wz-planstep");
  await expect(planStep).toBeVisible();
  await expect(planStep.locator("summary")).toContainText("Step 1");
  await planStep.locator("summary").click();
  await expect(planStep.locator("li")).toHaveCount(2);
  await wizard.locator("#pkg-wz-next").click();
  await expect(wizard).toBeHidden();

  const plans = api.jobs.filter((j) => j.kind === "plan");
  const install = api.jobs.find((j) => j.kind === "install")!;
  expect(install.planJob).toBe(plans[0].id);
  expect(plans[0].consumedBy).toBe(install.id);
  expect(plans[1].supersededBy).toBe(plans[0].id);

  await page.locator('a.ds-segmented__item[href="?view=jobs"]').click();
  await expect(page).toHaveURL(/view=jobs/);
  await expect(page.locator("#pkg-jobs-rows tr")).toHaveCount(1);
  await expect(page.locator('#pkg-jobs-rows .ds-badge[data-kind="install"]')).toHaveCount(1);
  await expect(page.locator("#pkg-preview-notice")).toBeHidden();
  // The ended previews are one filter away, each saying how it ended.
  await dsSelect(page.locator("#pkg-jobs-kind"), "discarded");
  await expect(page.locator("#pkg-jobs-rows tr")).toHaveCount(2);
  await expect(page.locator('#pkg-jobs-rows .ds-badge[data-kind="consumed"]')).toHaveCount(1);
  await expect(page.locator('#pkg-jobs-rows .ds-badge[data-kind="superseded"]')).toHaveCount(1);
  // The install row opens on the result with its plan step.
  await dsSelect(page.locator("#pkg-jobs-kind"), "");
  await page.locator("#pkg-jobs-rows tr").first().locator("a.ds-row-link").click();
  await expect(wizard.locator("#pkg-wz-planstep")).toBeVisible();
});

test("marketplace on a phone: the facets fold into a Filters (n) button that opens them as a sheet", async ({ page }) => {
  const api = new FakeApi();
  await page.setViewportSize({ width: 390, height: 844 });
  await open(page, api, EP + "?view=market&category=Financial");
  await expect(page.locator("#pkg-market-rows tr")).toHaveCount(11);
  await expect(page.locator("#pkg-facets")).toBeHidden();
  const button = page.locator("#pkg-market-filters");
  await expect(button).toBeVisible();
  await expect(button).toContainText("(1)");
  await button.click();
  const sheet = page.locator("#pkg-facet-sheet");
  await expect(sheet).toBeVisible();
  await sheet.locator('[data-facet="country"][data-value="tw"]').click();
  await expect(sheet).toBeHidden();
  await expect(page).toHaveURL(/country=tw/);
  await expect(button).toContainText("(2)");
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
});
