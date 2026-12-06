//! The shared design-system macros (crates/ui-chrome/templates/ds, linked in
//! as `templates/ds`) compile and render inside the terminology console's own
//! template tree, so HTS pages can compose the same components as HFS.

use askama::Template;
use helios_ui_chrome::ds::{Col, Tab};

#[derive(Template)]
#[template(
    ext = "html",
    source = r#"{% import "ds/macros.html" as ds %}
{%- call ds::page_head("CodeSystems", "Loaded code systems.") %}{% endcall %}
{%- call ds::segmented(tabs, "Views") %}{% endcall %}
{%- call ds::table(cols, "Code systems", true) %}<tr><td>SNOMED CT</td>{% call ds::td_num("358,000") %}{% endcall %}</tr>{% endcall %}"#
)]
struct Smoke {
    tabs: Vec<Tab>,
    cols: Vec<Col>,
}

#[test]
fn ds_macros_render_in_the_hts_template_tree() {
    let html = Smoke {
        tabs: vec![Tab::new("?tab=all", "All").current(true)],
        cols: vec![Col::new("Name"), Col::num("Concepts")],
    }
    .render()
    .unwrap();
    assert!(html.contains(r#"<h1 class="page-head__title ds-page-head__title">CodeSystems</h1>"#));
    assert!(html.contains(r#"class="ds-table ds-table--dense""#));
    assert!(html.contains(r#"<td class="num ds-num">358,000</td>"#));
}

#[derive(Template)]
#[template(
    ext = "html",
    source = r##"{% import "ds/macros.html" as ds %}
{%- call ds::toolbar("Filter", "/list", "get", "f", "/list/rows", "#rows") %}{% call ds::search("q", "Search", "", "", "q-id") %}{% endcall %}{% call ds::more_filters("Filters", "1") %}x{% endcall %}{% endcall %}
{%- call ds::td_meta("2.0.1", "2021-11-09", "Version") %}{% endcall %}
{%- call ds::td_trunc("hl7.org/x", "URL", true, "http://hl7.org/x") %}{% endcall %}
{%- call ds::progress(41, "Import") %}{% endcall %}
{%- call ds::tabs_segmented(tabs, "Ops", "#region") %}{% endcall %}
{%- call ds::field_checkbox("child", "property", false, "", false, "p-child", "child") %}{% endcall %}"##
)]
struct PhaseB8a {
    tabs: Vec<Tab>,
}

#[test]
fn step_8a_macro_additions_render() {
    let html = PhaseB8a {
        tabs: vec![Tab::new("/a/lookup", "Lookup").current(true)],
    }
    .render()
    .unwrap();
    assert!(html.contains(r##"id="f" hx-get="/list/rows" hx-target="#rows" hx-select="#rows""##));
    assert!(html.contains(r#"id="q-id""#));
    assert!(html.contains(r#"<details class="ds-more" open>"#));
    assert!(html.contains(
        r#"<span class="ds-meta">2.0.1<span class="ds-cell-sub">2021-11-09</span></span>"#
    ));
    assert!(html.contains(r#"title="http://hl7.org/x">hl7.org/x</span>"#));
    assert!(
        html.contains(r#"<progress class="ds-progress" max="100" value="41" aria-valuenow="41" aria-label="Import">"#)
    );
    assert!(html.contains(r##"hx-boost="true" hx-target="#region" hx-select="#region""##));
    assert!(html.contains(r#"name="property" value="child""#));
}
