//! `/ui/_design` — the living design-system gallery (DESIGN.md).
//!
//! Renders every macro of `templates/ds/macros.html` (shared from
//! `helios-ui-chrome`) in every variant and state, plus the same components
//! with strings from all four locales side by side, so wrapping of long
//! German labels and CJK text is visible at a glance. It is the reference for
//! people and agents building pages, and the baseline of the visual
//! regression test (`e2e/tests/design-gallery.spec.ts`).
//!
//! Hidden from navigation; behind the console sign-in like every `/ui` page.
//! The explanatory prose on the page is English (it is a developer tool);
//! the component sample strings in the locale section come from the Fluent
//! catalogs.

use askama::Template;
use axum::extract::State;
use axum::response::Response;
use helios_ui_chrome::ds::{Col, Crumb, Opt, Row, Sort, Step, Tab};

use crate::i18n::{I18n, RequestLocale};
use crate::{RequestTenant, RequestVersion, Status, WebState, current_status, render};

/// One locale's sample strings for the side-by-side wrapping check.
pub(crate) struct LocaleSample {
    /// BCP 47 tag, stamped as `lang` on the column.
    pub(crate) lang: String,
    pub(crate) title: String,
    pub(crate) long_label: String,
    pub(crate) save: String,
    pub(crate) cancel: String,
    pub(crate) hint: String,
    pub(crate) empty: String,
    pub(crate) pill: String,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) cols: Vec<Col>,
    /// Ids and labels derived from the slug (macro arguments must be plain strings).
    pub(crate) card_id: String,
    pub(crate) field_name: String,
    pub(crate) tabs_label: String,
    pub(crate) table_label: String,
}

/// The gallery page.
#[derive(Template)]
#[template(path = "pages/design-gallery.html")]
pub(crate) struct DesignGalleryPage {
    pub(crate) status: Status,
    pub(crate) i18n: I18n,
    pub(crate) active_page: &'static str,
    pub(crate) crumbs: Vec<Crumb>,
    pub(crate) section_tabs: Vec<Tab>,
    pub(crate) view_tabs: Vec<Tab>,
    pub(crate) segments: Vec<Tab>,
    pub(crate) cols: Vec<Col>,
    pub(crate) dense_cols: Vec<Col>,
    pub(crate) rows: Vec<GalleryRow>,
    pub(crate) select_opts: Vec<Opt>,
    pub(crate) filter_status: Vec<Opt>,
    pub(crate) filter_kind: Vec<Opt>,
    pub(crate) radio_opts: Vec<Opt>,
    pub(crate) summary: Vec<Row>,
    pub(crate) steps: Vec<Step>,
    /// `ds::steps_links` sample (done steps link back).
    pub(crate) step_links: Vec<GalleryStepLink>,
    pub(crate) locales: Vec<LocaleSample>,
    pub(crate) colour_roles: Vec<&'static str>,
    /// Mobile & touch (DESIGN.md § 4a): a strip with more tabs than a phone
    /// shows, and a stacked table with a long value and an empty cell.
    pub(crate) mobile_tabs: Vec<Tab>,
    pub(crate) mobile_cols: Vec<Col>,
}

/// A sample step of `ds::steps_links`.
pub(crate) struct GalleryStepLink {
    pub(crate) label: &'static str,
    pub(crate) state: &'static str,
    pub(crate) href: &'static str,
}

/// A sample table row.
pub(crate) struct GalleryRow {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) href: String,
    pub(crate) version: String,
    pub(crate) resources: String,
    pub(crate) tone: &'static str,
    pub(crate) state: String,
}

/// The colour roles shown as swatches (each has a `.ds-gallery__chip--{role}`).
const COLOUR_ROLES: [&str; 17] = [
    "bg-content",
    "bg-frame",
    "surface",
    "surface-2",
    "border",
    "border-strong",
    "text",
    "text-2",
    "text-3",
    "accent",
    "accent-soft",
    "accent-strong",
    "ok-soft",
    "warn-soft",
    "danger-soft",
    "muted-soft",
    "color-focus-ring",
];

const LOCALES: [(&str, &str); 4] = [
    ("en", "en"),
    ("es", "es"),
    ("de", "de"),
    ("zh-Hant", "zh-hant"),
];

fn locale_sample(tag: &str, slug: &str) -> Option<LocaleSample> {
    let t = I18n::from_tag(tag)?;
    Some(LocaleSample {
        lang: t.lang(),
        title: t.t("vscan-endpoint-settings"),
        long_label: t.t("bulk-import-auth-backend"),
        save: t.t("action-save"),
        cancel: t.t("action-cancel"),
        hint: t.t("vscan-types-hint"),
        empty: t.t("subs-empty"),
        pill: t.t("nav-terminology"),
        tabs: vec![
            Tab::new(format!("?loc={slug}#locales"), t.t("nav-search-parameters")).current(true),
            Tab::new(
                format!("?loc={slug}&t=2#locales"),
                t.t("nav-capability-conformance"),
            ),
            Tab::new(format!("?loc={slug}&t=3#locales"), t.t("nav-tenants")),
        ],
        cols: vec![
            Col::new(t.t("cmp-rail-label")),
            Col::num(t.t("nav-tenants")),
        ],
        card_id: format!("loc-{slug}"),
        field_name: format!("loc_{slug}"),
        tabs_label: format!("{tag} tabs"),
        table_label: format!("{tag} table"),
    })
}

fn sample_rows() -> Vec<GalleryRow> {
    let row =
        |name: &str, url: &str, version: &str, resources: &str, tone, state: &str| GalleryRow {
            name: name.to_string(),
            url: url.to_string(),
            href: "#tables".to_string(),
            version: version.to_string(),
            resources: resources.to_string(),
            tone,
            state: state.to_string(),
        };
    vec![
        row(
            "hl7.fhir.us.core",
            "http://hl7.org/fhir/us/core/ImplementationGuide/hl7.fhir.us.core",
            "6.1.0",
            "1,204",
            "ok",
            "Installed",
        ),
        row(
            "tw.gov.mohw.twcore",
            "https://twcore.mohw.gov.tw/ig/twcore/ImplementationGuide/tw.gov.mohw.twcore",
            "0.3.2",
            "386",
            "warn",
            "Update available",
        ),
        row(
            "hl7.fhir.uv.extensions.r4.with.a.deliberately.long.package.identifier",
            "http://hl7.org/fhir/extensions/ImplementationGuide/hl7.fhir.uv.extensions",
            "5.2.0",
            "12,778",
            "danger",
            "Failed",
        ),
        row(
            "hl7.terminology.r4",
            "http://terminology.hl7.org/ImplementationGuide/hl7.terminology",
            "6.0.2",
            "4,051",
            "muted",
            "Disabled",
        ),
    ]
}

/// `GET /ui/_design`.
pub(crate) async fn page(
    State(state): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
) -> Response {
    render(DesignGalleryPage {
        status: current_status(&state, rv.0, &rt),
        i18n: I18n::new(locale),
        active_page: "design",
        crumbs: vec![
            Crumb::link("/ui", "Console"),
            Crumb::link("/ui/_design", "Design system"),
            Crumb::here("Gallery"),
        ],
        section_tabs: vec![
            Tab::new("/ui/_design", "Components").current(true),
            Tab::new("/ui/_design#page-templates", "Page templates"),
            Tab::new("/ui/_design#admin", "Admin"),
            Tab::new("/ui/_design#locales", "Locales"),
            Tab::new("/ui/_design#mobile", "Mobile & touch"),
        ],
        view_tabs: vec![
            Tab::new("?tab=overview#tabs", "Overview").current(true),
            Tab::new("?tab=resources#tabs", "Resources").count("1,204"),
            Tab::new("?tab=history#tabs", "History"),
            Tab::new("?tab=settings#tabs", "Settings"),
        ],
        segments: vec![
            Tab::new("?seg=all#tabs", "All").current(true).count("42"),
            Tab::new("?seg=active#tabs", "Active").count("38"),
            Tab::new("?seg=failed#tabs", "Failed").count("4"),
        ],
        cols: vec![
            Col::new("Package").sorted(Sort::Asc, "?sort=-name#tables"),
            Col::new("Canonical URL"),
            Col::new("Version").sorted(Sort::Sortable, "?sort=version#tables"),
            Col::num("Resources").sorted(Sort::Sortable, "?sort=resources#tables"),
            Col::new("Status"),
            Col::actions("Actions"),
        ],
        dense_cols: vec![
            Col::new("Package"),
            Col::new("Version"),
            Col::num("Resources"),
            Col::new("Status"),
        ],
        rows: sample_rows(),
        select_opts: vec![
            Opt::new("r4", "FHIR R4 (4.0.1)").selected(true),
            Opt::new("r4b", "FHIR R4B (4.3.0)"),
            Opt::new("r5", "FHIR R5 (5.0.0)"),
            Opt::new("r6", "FHIR R6 (ballot)").disabled(true),
        ],
        filter_status: vec![
            Opt::new("", "Any status").selected(true),
            Opt::new("ok", "Installed"),
            Opt::new("failed", "Failed"),
        ],
        filter_kind: vec![
            Opt::new("", "Any FHIR version").selected(true),
            Opt::new("r4", "R4"),
            Opt::new("r5", "R5"),
        ],
        radio_opts: vec![
            Opt::new("off", "Off").desc("Writes are stored as sent. Nothing is validated."),
            Opt::new("log", "Log only")
                .desc("Validate every write and record issues, but accept it.")
                .selected(true),
            Opt::new("enforce", "Enforce")
                .desc("Reject a write that fails validation with 422 and an OperationOutcome."),
            Opt::new("strict", "Strict (unavailable)")
                .desc("Also fail on warnings. Needs a terminology server.")
                .disabled(true),
        ],
        summary: vec![
            Row::new("Name", "Default endpoint"),
            Row::mono("Base URL", "https://hfs.example.org/fhir/default"),
            Row::new("FHIR version", "R4 (4.0.1)"),
            Row::mono("Resource id", "8f2c6d1e-9b7a-4c3e-a1f0-5d2b8e7c4a90"),
            Row::new("Created", "2026-12-01 09:14"),
        ],
        steps: vec![
            Step::new("Source", "done"),
            Step::new("Dependencies", "done"),
            Step::new("Options", "current"),
            Step::new("Install", "todo"),
            Step::new("Result", "todo"),
        ],
        step_links: vec![
            GalleryStepLink {
                label: "Basics",
                state: "done",
                href: "#page-templates",
            },
            GalleryStepLink {
                label: "Keys",
                state: "done",
                href: "#page-templates",
            },
            GalleryStepLink {
                label: "Users",
                state: "current",
                href: "",
            },
            GalleryStepLink {
                label: "Apps",
                state: "todo",
                href: "",
            },
        ],
        locales: LOCALES
            .iter()
            .filter_map(|(tag, slug)| locale_sample(tag, slug))
            .collect(),
        colour_roles: COLOUR_ROLES.to_vec(),
        mobile_tabs: vec![
            Tab::new("?m=overview#mobile", "Overview"),
            Tab::new("?m=apps#mobile", "Apps"),
            Tab::new("?m=apis#mobile", "APIs"),
            Tab::new("?m=users#mobile", "Users").current(true),
            Tab::new("?m=roles#mobile", "Roles & groups"),
            Tab::new("?m=keys#mobile", "Signing keys"),
            Tab::new("?m=sessions#mobile", "Sessions"),
            Tab::new("?m=settings#mobile", "Settings"),
            Tab::new("?m=test#mobile", "Test"),
        ],
        mobile_cols: vec![
            Col::new("Event"),
            Col::new("Resource"),
            Col::new("Outcome"),
            Col::actions("Actions"),
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_four_locales_resolve() {
        let samples: Vec<_> = LOCALES
            .iter()
            .filter_map(|(tag, slug)| locale_sample(tag, slug))
            .collect();
        assert_eq!(samples.len(), 4);
        // The long German compound and CJK text are what the section exists for.
        assert!(samples[2].long_label.chars().count() > 30);
        assert!(
            samples[3]
                .title
                .chars()
                .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
        );
    }

    #[test]
    fn every_colour_role_has_a_swatch_rule() {
        let css = include_str!("../assets/ds.css");
        for role in COLOUR_ROLES {
            assert!(
                css.contains(&format!(
                    ".ds-gallery__chip--{role} {{ background: var(--{role}); }}"
                )),
                "missing swatch rule for {role}"
            );
        }
    }
}
