//! Layout guards for the shared stylesheet (hm/fix-layout-overflow).
//!
//! The layout auditor (hfs-eval/eval/scripts/ui-functional/layout_audit.py)
//! measures the rendered console; these checks keep the rules it found
//! missing from being dropped again in a later stylesheet edit.

// Rules moved into ds.css (C7) are found there: both sheets, app.css first.
const APP: &str = include_str!("../assets/app.css");

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = rest[i + 2..]
            .find("*/")
            .map_or("", |j| &rest[i + 2 + j + 2..]);
    }
    out.push_str(rest);
    out
}
const CSS: &str = concat!(
    include_str!("../assets/app.css"),
    include_str!("../assets/ds.css")
);

/// The body of the last top-level rule whose selector list contains `selector`.
fn rule(selector: &str) -> &'static str {
    let at = CSS
        .rfind(&format!("{selector} {{"))
        .or_else(|| CSS.rfind(&format!("{selector},")))
        .unwrap_or_else(|| panic!("no rule for {selector} in app.css"));
    let open = at + CSS[at..].find('{').unwrap();
    let close = open + CSS[open..].find('}').unwrap();
    &CSS[open + 1..close]
}

#[test]
fn form_controls_use_the_console_font() {
    // Browsers default <input>/<button>/<select>/<textarea> to their own font
    // (Arial on Linux): list search boxes and icon buttons rendered in it.
    assert!(rule(":where(button, input, select, textarea)").contains("font-family: inherit"));
}

#[test]
fn name_cells_keep_tags_beside_a_truncating_url() {
    // The ICD-10-CM zh-Hant "supplement" tag was painted over its URL.
    let url = rule(".ds-table .col-name .ds-url");
    for decl in [
        "display: block",
        "overflow: hidden",
        "text-overflow: ellipsis",
        "white-space: nowrap",
    ] {
        assert!(url.contains(decl), "{decl} on .col-name .ds-url");
    }
    // The terminology browsers' name/tag line moved to ds::table cells
    // (Phase B step 8a); `.col-name__line` is gone with its markup.
}

#[test]
fn disclosures_share_one_style() {
    // Inline disclosures: no native marker, a chevron, padding, focus ring.
    let inline = rule(".ds-diff__textual > summary");
    for decl in [
        "list-style: none",
        "padding: calc(var(--s1) + var(--ds-gap-2xs)) calc(var(--s2) + var(--ds-gap-2xs)) calc(var(--s1) + var(--ds-gap-2xs)) var(--s2)",
        "cursor: pointer",
    ] {
        assert!(inline.contains(decl), "{decl} on inline summaries");
    }
    assert!(CSS.contains("details > summary:focus-visible {"));
    // Card disclosures keep the card-head padding (the import job's
    // "Raw result" label sat on the pill's left edge) and drop the head's
    // bottom rule while closed.
    assert!(
        rule("details.ds-card > summary.ds-card__head").contains("padding: var(--s3) var(--s3)")
    );
    assert!(
        rule("details.ds-card:not([open]) > summary.ds-card__head")
            .contains("border-bottom-color: transparent")
    );
}

#[test]
fn stacked_cards_are_spaced() {
    // Cards after a wrapper (htmx target, two-column grid) or inside a
    // classless wrapper (job detail, jobs list) touched each other.
    assert!(
        rule(".content:not(.content--app) > div:not([class]) > :is(.ds-card, details.ds-card) ~ :is(.ds-card, details.ds-card)")
            .contains("margin-top: var(--ds-card-pad-roomy)")
    );
}

#[test]
fn fieldsets_draw_no_browser_frame() {
    // The endpoint Security "Authorization server" group kept the browser's
    // groove frame; its bottom rule lay on the Issuer/Audience/JWKS labels.
    let fieldset = rule(":where(fieldset)");
    for decl in ["border: 0", "padding: 0", "margin: 0", "min-width: 0"] {
        assert!(fieldset.contains(decl), "{decl} on fieldsets");
    }
    // C7 F3: the IdP provider fieldset spacing lives in ds.css now.
    let ds = include_str!("../assets/ds.css");
    assert!(ds.contains(".ds-idp-provider { margin: var(--s1) 0 calc(var(--s4) + var(--s1)); }"));
}

#[test]
fn workspace_rail_is_narrower_and_collapses() {
    // hm/vd-layout, C7: the workspace is the page template's rail + column
    // (`data-ws` on `.ds-pg-list`, workspace.js); the rail collapses to a
    // 44px strip, remembered (`data-rail` / `:root[data-ws-rail]`).
    let ds = include_str!("../assets/ds.css");
    let at = ds
        .find("C7 F2 — the workspace on the page templates")
        .expect("the C7 F2 workspace block in ds.css");
    let ws = &ds[at..];
    assert!(
        ws.contains("html.js .ds-pg-list[data-ws][data-rail=\"collapsed\"] > .ds-pg-list__rail,")
    );
    assert!(ws.contains("width: 44px;"));
    // The editor/form split and the view modes.
    assert!(ds.contains("flex: var(--ws-split, 50) 1 0;"));
    assert!(ds.contains("flex: calc(100 - var(--ws-split, 50)) 1 0;"));
    assert!(ds.contains(
        r#"html[data-ws-view="json"] .ds-editor__grid--stretch[data-ws-pair] > .ds-editor-form"#
    ));
    assert!(ds.contains(
        ".ds-editor__grid--stretch[data-ws-pair=\"fill\"] {\n    height: var(--ws-fill, 70vh);"
    ));
}

#[test]
fn collapsed_sidebar_is_a_64px_rail_that_never_moves_on_hover() {
    // The rail width token (one block per cascade layer, so the token rule
    // sits with the layer's other rules, not under a section comment).
    let tokens = &APP[APP
        .find(r#":root[data-sb="collapsed"] {"#)
        .expect("the collapsed-rail token rule")..];
    assert!(tokens[..tokens.find('}').unwrap()].contains("--sidebar-w: 64px;"));
    // Hover only ever changes colours: no rule keyed on the sidebar state
    // (`data-sb`) and `:hover` sets geometry.
    let css = strip_comments(APP);
    let mut rest = css.as_str();
    while let Some(open) = rest.find('{') {
        let selector = rest[..open].rsplit(['}', ';']).next().unwrap_or("");
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let body = &rest[open + 1..open + close];
        if selector.contains("data-sb") && selector.contains(":hover") && !body.contains('{') {
            for prop in ["width", "padding", "margin", "transform", "gap", "display"] {
                assert!(
                    !body
                        .lines()
                        .any(|l| l.trim_start().starts_with(&format!("{prop}:"))),
                    "a :hover rule on the collapsible sidebar sets {prop}: {selector} {{{body}}}"
                );
            }
        }
        rest = &rest[open + 1..];
    }
    // The animation runs only while `.sb-anim` is set (a click or Ctrl+B),
    // never on load or resize.
    assert!(APP.contains(":root.sb-anim body {"));
}

#[test]
fn first_paint_boot_stamps_the_layout_preferences() {
    let boot = include_str!("../../ui-chrome/templates/partials/theme-boot.html");
    for needle in [
        r#"getItem("hfs-sidebar")"#,
        r#"e.setAttribute("data-sb",b)"#,
        r#"w.innerWidth<1280?"collapsed":"expanded""#,
        r#"getItem("hfs-ws-rail")"#,
        r#"getItem("hfs-ws-view")"#,
        r#""--ws-split""#,
    ] {
        assert!(boot.contains(needle), "theme-boot.html lacks {needle}");
    }
}

#[test]
fn master_detail_shows_no_detail_column_until_selected() {
    // hm/md-detail: with nothing selected the list spans the detail track
    // (no empty placeholder column); the open detail clips while its track
    // animates; the list's columns follow its own width, never a scrollbar.
    // The page layout itself is the List template's (`.ds-pg-md`, ds.css);
    // the C2-era `.filter-layout[data-md]` track rules matched nothing after
    // search-parameters moved onto it and were dropped in C7.
    assert!(
        rule("[data-md] > [data-md-list] > .ds-card").contains("container: md-list / inline-size")
    );
    for (width, col) in [
        ("720px", ".ds-md-col-expr"),
        ("560px", ".ds-md-col-base"),
        ("400px", ".ds-md-col-type"),
    ] {
        // Whitespace-insensitive; the column rules moved to ds.css (ds-top) in C7.
        let flat = CSS.split_whitespace().collect::<Vec<_>>().join(" ");
        // The stacked (phone) table cell is named too: its td[data-label] rule
        // would otherwise out-specify the bare column class.
        let q = format!(
            "@container md-list (max-width: {width}) {{ {col}, .ds-table.ds-table--stack td{col} {{ display: none;"
        );
        assert!(flat.contains(&q), "{q}");
    }
}

#[test]
fn master_detail_motion_goes_through_the_shared_helper() {
    let js = include_str!("../assets/shell.js");
    // The open/close animate the grid tracks through `HM.motion` (reduced
    // motion → no animation), and the panel slides with `motion.enter` /
    // `motion.leave`.
    assert!(js.contains("tracks: function (el, from, to, o)"));
    assert!(js.contains("if (!el || REDUCED || typeof el.animate !== \"function\") return null;"));
    assert!(js.contains("function mdOpen(md, ndet)"));
    assert!(js.contains("function mdClose(md, det)"));
    assert!(js.contains("motion.tracks(md, from, t,"));
    // Esc and a second click on the selected row close through the × link.
    assert!(js.contains("e.key !== \"Escape\""));
    assert!(js.contains("A second click on the selected row closes the detail."));
}
