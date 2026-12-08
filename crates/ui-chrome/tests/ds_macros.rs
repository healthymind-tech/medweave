//! The design-system macros (`templates/ds/macros.html`) render the
//! canonical markup: the classes ds.css and the legacy component layer
//! style, and the ARIA wiring the a11y gate expects.

use askama::Template;
use helios_ui_chrome::ds::{Col, Crumb, ICONS, Opt, Row, Sort, Step, TONES, Tab, is_tone};

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::page_head("Endpoints", "All FHIR endpoints.", "/ui", "Back") %}{% call ds::button("New", "primary", "button", "plus") %}{% endcall %}{% endcall %}
{%- call ds::breadcrumbs(crumbs, "Breadcrumb") %}{% endcall %}
{%- call ds::route_tabs(tabs, "Sections") %}{% endcall %}
{%- call ds::segmented(tabs, "Filter") %}{% endcall %}"#
)]
struct Head {
    crumbs: Vec<Crumb>,
    tabs: Vec<Tab>,
}

#[test]
fn page_head_has_the_canonical_title_and_actions() {
    let html = Head {
        crumbs: vec![Crumb::link("/ui", "Console"), Crumb::here("Endpoints")],
        tabs: vec![
            Tab::new("/a", "All").current(true).count("3"),
            Tab::new("/b", "Failed"),
        ],
    }
    .render()
    .unwrap();
    assert!(html.contains(r#"<h1 class="page-head__title ds-page-head__title">Endpoints</h1>"#));
    assert!(html.contains(r#"<a class="ds-back" href="/ui">"#));
    assert!(html.contains(r#"class="ds-btn ds-btn--primary""#));
    assert!(html.contains(r#"<span aria-current="page">Endpoints</span>"#));
    assert!(html.contains(r#"<a class="route-tab" href="/a" aria-current="page">All"#));
    assert!(html.contains(r#"<span class="ds-segmented__count">3</span>"#));
    assert!(html.contains(r#"<a class="ds-segmented__item" href="/a" aria-current="true">"#));
}

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::table(cols, "Packages", true, true) %}<tr>{% call ds::td_link("/p/1", "us.core", "6.1.0", "Name") %}{% endcall %}{% call ds::td_num("1,204", "Count") %}{% endcall %}{% call ds::td_trunc("http://example.org/a/very/long/url", "", true) %}{% endcall %}{% call ds::td_clamp("A long issue example", "Example") %}{% endcall %}{% call ds::td_actions() %}x{% endcall %}</tr>{% endcall %}
{%- call ds::table(cols, "Empty", false, false, true, "Nothing here.") %}{% endcall %}
{%- call ds::pagination("1–50 of 70", "Pages", "", "?page=2", "Previous", "Next") %}{% endcall %}"#
)]
struct Table {
    cols: Vec<Col>,
}

#[test]
fn table_renders_headers_numeric_cells_and_the_empty_row() {
    let html = Table {
        cols: vec![
            Col::new("Name").sorted(Sort::Asc, "?sort=-name"),
            Col::num("Count"),
            Col::new("URL"),
            Col::new("Example"),
            Col::actions("Actions"),
        ],
    }
    .render()
    .unwrap();
    assert!(html.contains(r#"role="region" aria-label="Packages""#));
    assert!(html.contains(r#"class="ds-table ds-table--dense ds-table--stack""#));
    assert!(html.contains(r#"aria-sort="ascending""#));
    assert!(html.contains(r#"<th scope="col" class="num ds-num">Count</th>"#));
    assert!(html.contains(r#"<span class="ds-visually-hidden">Actions</span>"#));
    assert!(html.contains(r#"<td class="num ds-num" data-label="Count">1,204</td>"#));
    assert!(html.contains(r#"title="http://example.org/a/very/long/url""#));
    assert!(html.contains(r#"<span class="ds-clamp" title="A long issue example">"#));
    assert!(
        html.contains(r#"<tr class="ds-table__empty"><td colspan="5">Nothing here.</td></tr>"#)
    );
    assert!(html.contains(r#"aria-disabled="true""#));
    assert!(html.contains(r#"href="?page=2" rel="next""#));
}

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::field_input("Name", "name", "x", "text", "A hint.", "Taken.", true) %}{% endcall %}
{%- call ds::field_input("Plain", "plain") %}{% endcall %}
{%- call ds::field_input("Port", "port", "8080", "number", "", "", false, "", false, false, "", "off", true) %}{% endcall %}
{%- call ds::field_select("Version", "ver", opts) %}{% endcall %}
{%- call ds::field_textarea("Notes", "notes", "", 3, "", "Required.") %}{% endcall %}
{%- call ds::field_checkbox("On", "on", true, "Hint", false, "custom-id") %}{% endcall %}
{%- call ds::radio_cards("mode", "Mode", opts, "Pick one.") %}{% endcall %}"#
)]
struct Form {
    opts: Vec<Opt>,
}

#[test]
fn fields_wire_labels_hints_and_errors() {
    let html = Form {
        opts: vec![
            Opt::new("a", "A").desc("First").selected(true),
            Opt::new("b", "B").disabled(true),
        ],
    }
    .render()
    .unwrap();
    assert!(html.contains(r#"for="f-name""#));
    assert!(html.contains(r#"aria-invalid="true""#));
    assert!(html.contains(r#"aria-describedby="f-name-hint f-name-err""#));
    assert!(html.contains(r#"<p class="ds-field__error" id="f-name-err">"#));
    assert!(html.contains(r#"required aria-required="true""#));
    // No hint, no error: no dangling aria-describedby.
    let plain = html.split(r#"id="f-plain""#).nth(1).unwrap();
    assert!(
        !plain
            .split('>')
            .next()
            .unwrap()
            .contains("aria-describedby")
    );
    assert!(html.contains(r#"aria-describedby="f-notes-err""#));
    assert!(html.contains("ds-field__control--short"));
    assert!(html.contains(r#"<option value="a" selected>A</option>"#));
    assert!(html.contains(r#"<option value="b" disabled>B</option>"#));
    assert!(html.contains(r#"id="custom-id" name="on" value="on" checked"#));
    assert!(html.contains(r#"<fieldset class="ds-radio-cards" aria-describedby="rc-mode-hint">"#));
    assert!(html.contains(r#"<input type="radio" name="mode" value="a" checked>"#));
    assert!(html.contains(r#"<span class="ds-radio-card__desc">First</span>"#));
}

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::select("type", "Resource type", "rt", "field", true, false, true, "f1", "rt-hint") %}<optgroup label="Clinical"><option>Observation</option></optgroup>{% endcall %}
{%- call ds::select("sort", "Sort", "", "filter") %}<option value="a">A</option>{% endcall %}
{%- call ds::filter_select("s", "State", opts) %}{% endcall %}"#
)]
struct Selects {
    opts: Vec<Opt>,
}

/// Every select the macros render is the design-system select (marked for
/// ds-select.js and the `tpl-select` lint), with its look, its ARIA and its
/// body of options / option groups.
#[test]
fn selects_are_the_design_system_select() {
    let html = Selects {
        opts: vec![Opt::new("", "Any").selected(true)],
    }
    .render()
    .unwrap();
    assert!(html.contains(
        r#"<select class="ds-field__control ds-field__select" data-ds-select name="type" id="rt" aria-label="Resource type" required aria-required="true" data-ds-select-search form="f1" aria-describedby="rt-hint"><optgroup label="Clinical">"#
    ));
    assert!(html.contains(r#"<select class="ds-filter__select" data-ds-select name="sort" aria-label="Sort"><option value="a">A</option></select>"#));
    assert!(html.contains(r#"<select class="ds-filter__select" name="s" data-ds-select>"#));
    assert_eq!(
        html.matches("<select").count(),
        html.matches("data-ds-select").count() - 1
    );
}

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::badge("ok", "P") %}{% endcall %}{% call ds::badge("warn", "P") %}{% endcall %}{% call ds::badge("danger", "P") %}{% endcall %}{% call ds::badge("info", "P") %}{% endcall %}{% call ds::badge("accent", "P") %}{% endcall %}{% call ds::badge("muted", "P") %}{% endcall %}
{%- call ds::alert("danger", "Failed", "Boom") %}{% endcall %}
{%- call ds::alert("ok", "", "Done") %}{% endcall %}
{%- call ds::kpi("Resources", "70,048", "sub", "/ui") %}{% endcall %}
{%- call ds::kpi("Errors", "4", "", "", "danger") %}{% endcall %}
{%- call ds::empty_state("Nothing", "Text") %}{% call ds::button("Do it", "primary") %}{% endcall %}{% endcall %}
{%- call ds::button("Remove", "danger", "button", "trash", true) %}{% endcall %}
{%- call ds::link_button("Docs", "https://x.test", "ghost", "", false, true) %}{% endcall %}
{%- call ds::summary(rows) %}{% endcall %}
{%- call ds::steps(steps, "Progress") %}{% endcall %}
{%-  call ds::icon("alert") %}{% endcall %}{% call ds::icon("arrow-right") %}{% endcall %}{% call ds::icon("check") %}{% endcall %}{% call ds::icon("check-circle") %}{% endcall %}{% call ds::icon("chevron-down") %}{% endcall %}{% call ds::icon("chevron-left") %}{% endcall %}{% call ds::icon("external") %}{% endcall %}{% call ds::icon("info") %}{% endcall %}{% call ds::icon("plus") %}{% endcall %}{% call ds::icon("search") %}{% endcall %}{% call ds::icon("sliders") %}{% endcall %}{% call ds::icon("trash") %}{% endcall %}{% call ds::icon("x") %}{% endcall %}{% call ds::icon("x-circle") %}{% endcall %}
{%- call ds::card("Title", "Sub", "c1", true) %}{% call ds::card_body() %}B{% endcall %}{% endcall %}
{%- call ds::card() %}{% call ds::card_head("H", "", "h1id", 3) %}A{% endcall %}{% call ds::card_foot() %}F{% endcall %}{% endcall %}
{%- call ds::toolbar("Filter") %}{% call ds::search("q", "Search", "x") %}{% endcall %}{% call ds::filter_select("s", "State", opts) %}{% endcall %}{% call ds::chip("On", "?c=1", true, "2") %}{% endcall %}{% endcall %}
{%- call ds::settings_section("sec", "Section", "Desc") %}F{% endcall %}
{%- call ds::stack("lg") %}{% call ds::grid(3) %}{% call ds::cluster("sm", "between") %}{% call ds::split("left") %}x{% endcall %}{% endcall %}{% endcall %}{% endcall %}"#
)]
struct Misc {
    rows: Vec<Row>,
    steps: Vec<Step>,
    opts: Vec<Opt>,
}

#[test]
fn every_other_macro_renders() {
    let html = Misc {
        rows: vec![Row::new("Name", "Default"), Row::mono("Id", "abc")],
        steps: vec![
            Step::new("One", "done"),
            Step::new("Two", "current"),
            Step::new("Three", "todo"),
        ],
        opts: vec![Opt::new("", "Any").selected(true)],
    }
    .render()
    .unwrap();
    for t in TONES {
        assert!(is_tone(t));
        assert!(
            html.contains(&format!("ds-badge ds-badge--{t}")),
            "badge {t}"
        );
    }
    // Danger is announced, everything else is a status; never colour alone.
    assert!(html.contains(r#"class="ds-alert ds-alert--danger" role="alert""#));
    assert!(html.contains(r#"class="ds-alert ds-alert--ok" role="status""#));
    assert!(html.contains(r#"<a class="ds-card ds-kpi ds-kpi--link" href="/ui">"#));
    assert!(html.contains(r#"<div class="ds-card ds-kpi ds-kpi--danger">"#));
    assert!(html.contains(r#"<p class="ds-empty__title">Nothing</p>"#));
    assert!(html.contains(
        r#"class="ds-btn ds-btn--danger ds-btn--icon" aria-label="Remove" title="Remove""#
    ));
    assert!(html.contains(r#"target="_blank" rel="noopener noreferrer""#));
    assert!(html.contains(r#"<dd class="ds-mono">abc</dd>"#));
    assert!(html.contains(r#"aria-current="step""#));
    assert!(html.matches("<svg").count() >= ICONS.len());
    assert!(html.contains(
        r#"<section class="ds-card ds-card--dense" id="c1" aria-labelledby="c1-title">"#
    ));
    assert!(html.contains(r#"<h3 class="ds-card__title" id="h1id">H</h3>"#));
    assert!(
        html.contains(
            r#"<form class="ds-toolbar" role="search" aria-label="Filter" method="get">"#
        )
    );
    assert!(html.contains(r#"<a class="ds-chip" href="?c=1" aria-current="true">"#));
    // ok / warn / danger badges never rely on colour alone.
    assert!(html.contains(r#"<span class="ds-badge ds-badge--danger"><svg"#));
    assert!(
        html.contains(
            r#"<section class="ds-card ds-settings" id="sec" aria-labelledby="sec-title">"#
        )
    );
    assert!(html.contains(r#"class="ds-split ds-split--left""#));
    // Every class the macros emit has a rule: ds-* in ds.css, the rest in app.css.
    let ds_css = include_str!("../../ui/assets/ds.css");
    let app_css = include_str!("../../ui/assets/app.css");
    for class in html
        .split("class=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .flat_map(|s| s.split_whitespace())
    {
        let needle = format!(".{class}");
        let defined = |css: &str| {
            css.match_indices(&needle).any(|(i, _)| {
                css[i + needle.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| !(c.is_alphanumeric() || c == '-' || c == '_'))
            })
        };
        assert!(
            defined(ds_css) || defined(app_css),
            "class {class} has no rule in ds.css or app.css"
        );
    }
}
