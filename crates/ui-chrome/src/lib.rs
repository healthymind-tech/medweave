//! Shared chrome markup for the two Helios web UIs.
//!
//! # Why this crate exists
//!
//! HFS (`crates/ui`) and HTS (`crates/hts-ui`) present one product to an
//! operator, so their topbar has to look and behave the same. Until now that
//! was maintained by copying markup between the two template trees and hoping.
//! It did not hold:
//!
//! * `crates/hts-ui/templates/layouts/base.html` carried a comment asserting
//!   the account menu was byte-for-byte the HFS block. That assertion silently
//!   stopped being true.
//! * A `.lang-switcher` control survived in the HTS copy after HFS had deleted
//!   both the control and its CSS rule — HTS was rendering markup that nothing
//!   styled any more.
//! * `crates/hts-ui/tests/chrome_parity.rs` grew to 517 lines whose entire job
//!   is to notice that kind of drift *after* it has been committed.
//!
//! A test that detects divergence is strictly worse than a structure that
//! cannot diverge. So the markup lives here, once, and both crates render it
//! through [`user_menu`]. There is no second copy to fall out of step with.
//!
//! # What is shared, and how
//!
//! The template is [`templates/partials/user-menu.html`][partial] plus the two
//! icons it includes. `{% include "icons/..." %}` resolves against *this*
//! crate's `templates/` root, because the `#[derive(Template)]` that owns the
//! partial lives in this crate — a consumer needs no icon files of its own.
//!
//! [partial]: https://github.com/HeliosSoftware/hfs/blob/main/crates/ui-chrome/templates/partials/user-menu.html
//!
//! The partial is a byte-verbatim extract of what used to be
//! `crates/ui/templates/layouts/base.html:233-267`, so moving it changed no
//! HFS page byte. Preserving that is a hard requirement, and it is what the
//! trailing whitespace-suppression sentinel in the partial is for: the caller
//! supplies the newline after `</details>`, so the render must not end with
//! one. See `tests/user_menu.rs::renders_without_a_trailing_newline`.
//!
//! [`capability`] shares more than markup: the CapabilityStatement projection
//! itself lives there, because HFS and HTS were each parsing the same document
//! into their own `CapabilityView` and each fixing the result separately.
//!
//! # What is deliberately *not* shared here
//!
//! CSS. `crates/ui/assets/app.css` is already shared byte-for-byte by
//! `crates/hts-ui/src/lib.rs` embedding `../ui/assets` directly, and lifting
//! it into a neutral crate is gated on #543. The same goes for
//! `json-view.js`, which drives the folding for both products from that embed.
//!
//! # Usage
//!
//! ```no_run
//! use helios_ui_chrome::{ChromeLabels, UserIdentity, user_menu};
//!
//! struct Labels;
//! impl ChromeLabels for Labels {
//!     fn lang(&self) -> String {
//!         "en".to_string()
//!     }
//!     fn t(&self, key: &str) -> String {
//!         // a real consumer routes this into its fluent bundle
//!         key.to_string()
//!     }
//! }
//!
//! let html = user_menu(&Labels, UserIdentity::default())?;
//! # Ok::<(), askama::Error>(())
//! ```
//!
//! The rendered fragment is normally handed to the consuming layout as a
//! pre-escaped string, e.g. `{{ user_menu|safe }}` — see the note on
//! [`user_menu`] about why that is sound.

use askama::Template;

/// The CapabilityStatement read model and cards shared by both products
/// (#808). Markup *and* projection, unlike the chrome above, because the two
/// pages disagreeing about what `/metadata` says would be worse than the two
/// topbars disagreeing about a button.
pub mod capability;

/// The bounded, incremental JSON-fragment engine behind the Raw
/// CapabilityStatement card (#808, generalized from HFS's #798). Both
/// products lazy-load the same paginated, highlighted tree via htmx instead
/// of each choosing its own compromise (HFS's render budget vs. HTS's
/// byte-capped `<pre>`).
pub mod capability_json;

/// A foldable, line-numbered, syntax-highlighted JSON view (#264, #808).
/// [`capability_json`] builds on this, and the HTS workbench's raw
/// request/response fold renders it through [`json_view::render`] (#803);
/// HFS's Resource Editor, Batch, and Resources pages also render a
/// [`json_view::JsonLine`] vector through their own copy of the partial this
/// engine feeds.
pub mod json_view;

/// The framing policy both products answer with: which pages, if any, may
/// show a UI inside a frame, and the response header values that say so.
pub mod framing;

/// The script policy both products answer with: script runs only from the
/// UI's own origin, never inline.
pub mod scripting;

/// Locale number formatting (`70,048` / `70.048`) shared by both products:
/// the plain [`number::integer`]/[`number::decimal`] helpers and the
/// [`number::fluent_formatter`] each host installs on its Fluent bundles, so
/// a figure reads the same in a template, a translated message, and the
/// browser's own `toLocaleString` (`crates/ui/assets/number.js`).
pub mod number;

pub mod navigation;

/// The console navigation registry (one sidebar for every section).
pub mod nav;

/// The one console shell shared by the FHIR and terminology pages.
pub mod shell;

/// The MedWeave brand chrome: sidebar brand, favicons, attribution footer.
pub mod brand;

/// The frame of the standalone (sign-in and message) pages of both consoles.
pub mod auth;

/// MedWeave design tokens and their WCAG contrast guarantees (design §10.2).
pub mod tokens;

/// View models for the design-system component macros
/// (`templates/ds/macros.html`, symlinked into both consoles; DESIGN.md).
pub mod ds;

pub use auth::{
    AuthBrand, LangLink, auth_brand, auth_footer, auth_toolbar, lang_links, password_toggle,
    theme_attributes,
};
pub use brand::{BrandLinks, brand, brand_head, site_footer, topbar_brand};
pub use navigation::{
    Crumb, HFS_CONSOLE_COOKIE, HFS_CONSOLE_PATH, HTS_CONSOLE_PATH, Product, ProductLinks,
    breadcrumb, has_hfs_console_cookie, hfs_console_set_cookie, product_switcher,
};

/// Name of the cookie the language switcher's `?lang=` persists its choice
/// in. One cookie for both products: HFS and HTS present one console to an
/// operator, so picking a language in one must carry over to the other.
/// (HTS used to write its own `hts_lang`; its negotiation still reads that
/// name as a fallback so an existing choice is not lost.)
pub const LANG_COOKIE: &str = "hfs_lang";

/// Name of the cookie the theme switcher persists its choice in: `system`
/// (follow `prefers-color-scheme`, the default), `light` or `dark`.
///
/// Like [`LANG_COOKIE`], one cookie for both products, `Path=/`, so the HFS
/// console (`/ui`) and the HTS console (`/ui/hts`) read the same choice. It
/// is written client-side by `crates/ui/assets/theme.js` (the one theme
/// script both consoles serve) and read before first paint by the inline
/// [`theme_boot`] script. Neither server reads it: the system mode can only
/// be resolved in the browser, so the server never renders a theme.
pub const THEME_COOKIE: &str = "hfs_theme";

/// The localStorage key both consoles cached the theme under before
/// [`THEME_COOKIE`] existed (`light` | `dark`). Read once as a fallback and
/// migrated into the cookie by `theme.js`, then removed.
pub const LEGACY_THEME_KEY: &str = "hfs-theme";

/// The localisation surface the shared chrome needs from its host.
///
/// Both products already own a fluent-backed i18n type; this trait is the
/// narrow slice of it the chrome actually uses, so neither crate has to expose
/// its bundle machinery here. (The only Fluent type this crate names is the
/// one [`number::fluent_formatter`] must match to be installed on a bundle.)
///
/// Implementations are looked up dynamically ([`user_menu`] takes
/// `&dyn ChromeLabels`), which keeps the template a single monomorphisation
/// shared by both binaries.
pub trait ChromeLabels {
    /// The BCP-47 language tag currently in effect, e.g. `"en"`, `"es"`,
    /// `"de"`, `"zh-Hant"`.
    ///
    /// The language segmented control marks exactly the matching entry with
    /// `aria-current="true"`. A tag this crate does not offer simply leaves all
    /// four unmarked; that is a valid state, not an error.
    fn lang(&self) -> String;

    /// Resolve a message key to display text in [`lang`](ChromeLabels::lang).
    ///
    /// The keys the chrome asks for are `user-menu-label`, `user-anonymous`,
    /// `user-local-hint`, `language-label`, `language-en`, `language-es`,
    /// `language-de`, `language-zh-hant`, and `user-logout`, plus
    /// `json-view-toggle-fold` for
    /// [`json_view::render`]. A consumer missing any of them will render
    /// whatever its bundle's fallback produces.
    ///
    /// The returned text is HTML-escaped by the template. Do not pre-escape it,
    /// and do not return markup expecting it to render as markup.
    fn t(&self, key: &str) -> String;

    /// A count the way [`lang`](ChromeLabels::lang) writes it (`70,048` /
    /// `70.048`) — see [`number`]. Provided, so a host implements nothing
    /// extra for it.
    /// Takes a reference because that is what Askama hands a template's
    /// field accesses over as.
    fn num(&self, n: &usize) -> String {
        number::integer(*n as i128, &self.lang())
    }
}

/// Who the account menu should say is signed in.
///
/// Every field is optional or defaults to the signed-out shape, so
/// `UserIdentity::default()` renders the anonymous local-operator state that
/// both products show today (neither has a browser login flow yet — #320).
///
/// The avatar follows a three-step fallback: [`photo`](Self::photo), else
/// [`initials`](Self::initials), else a generic user icon.
#[derive(Clone, Copy, Debug, Default)]
pub struct UserIdentity<'a> {
    /// Primary line of the account card — a display name. Falls back to the
    /// `user-anonymous` label.
    pub display: Option<&'a str>,

    /// Secondary line — typically an email address or IdP subject. Falls back
    /// to the `user-local-hint` label.
    pub secondary: Option<&'a str>,

    /// One or two letters drawn in the avatar when there is no
    /// [`photo`](Self::photo).
    pub initials: Option<&'a str>,

    /// URL of an avatar image, used in preference to
    /// [`initials`](Self::initials). Emitted into `src`, so it must be a URL
    /// the consumer trusts.
    pub photo: Option<&'a str>,

    /// Whether to render the Sign out link at all. False renders no link,
    /// whatever [`logout_href`](Self::logout_href) holds.
    pub can_logout: bool,

    /// Where Sign out points. Only read when
    /// [`can_logout`](Self::can_logout) is true, which is why the default
    /// empty string is harmless.
    pub logout_href: &'a str,

    /// Console pages reached from the account menu (console redesign §5.1:
    /// My account, Console settings, About), above the language row.
    pub links: &'a [MenuLink<'a>],
}

impl<'a> UserIdentity<'a> {
    /// The account card's second line: the secondary value, unless it only
    /// repeats the display name ("admin" / "admin", audit G1-02).
    pub fn secondary_line(&self) -> Option<&'a str> {
        self.secondary.filter(|s| Some(*s) != self.display)
    }
}

/// One entry of the account menu.
#[derive(Clone, Copy, Debug)]
pub struct MenuLink<'a> {
    /// Target.
    pub href: &'a str,
    /// Label, already translated.
    pub label: &'a str,
    /// Icon name: `user`, `users` or `info`.
    pub icon: &'a str,
}

/// The shared account menu: avatar `<summary>`, account card, language
/// segmented control, and the sign-out link.
///
/// Returns an HTML fragment indented to sit inside a `.topbar__tools`
/// container, starting at column 8 and ending at `</details>` with **no**
/// trailing newline — the caller supplies that. Splicing the result into a
/// layout with `|safe` is sound because every value that reaches the output
/// goes through the default HTML escaper first; see
/// `tests/user_menu.rs::labels_are_html_escaped_before_the_safe_filter`, which
/// exists to keep that true if an IdP claim ever lands in
/// [`UserIdentity::display`].
///
/// # Errors
///
/// Propagates [`askama::Error`] from rendering. In practice the template has
/// no fallible construct, so this is a formality the signature keeps honest.
pub fn user_menu(i18n: &dyn ChromeLabels, user: UserIdentity<'_>) -> Result<String, askama::Error> {
    UserMenuTemplate { i18n, user }.render()
}

/// The topbar theme switcher: ONE button that cycles the preference
/// system -> light -> dark -> system (`theme.js`), showing the icon and the
/// accessible label of the mode currently in effect.
///
/// Needs the keys `theme-toggle-system`, `theme-toggle-light` and
/// `theme-toggle-dark` from the host's catalog. Like [`user_menu`], the
/// fragment starts at column 8 and carries no trailing newline.
///
/// # Errors
///
/// Propagates [`askama::Error`] from rendering.
pub fn theme_toggle(i18n: &dyn ChromeLabels) -> Result<String, askama::Error> {
    ThemeToggleTemplate { i18n }.render()
}

/// The inline `<script>` both layouts put in `<head>`, ahead of any
/// stylesheet-dependent paint: it reads [`THEME_COOKIE`] (falling back to
/// [`LEGACY_THEME_KEY`]) and stamps `data-theme-pref` and the effective
/// `data-theme` on `<html>`, so a stored dark choice never flashes light.
///
/// # Errors
///
/// Propagates [`askama::Error`] from rendering.
pub fn theme_boot() -> Result<String, askama::Error> {
    ThemeBootTemplate {
        cookie: THEME_COOKIE,
        legacy_key: LEGACY_THEME_KEY,
    }
    .render()
}

#[derive(Template)]
#[template(path = "partials/theme-toggle.html")]
struct ThemeToggleTemplate<'a> {
    i18n: &'a dyn ChromeLabels,
}

#[derive(Template)]
#[template(path = "partials/theme-boot.html")]
struct ThemeBootTemplate {
    cookie: &'static str,
    legacy_key: &'static str,
}

/// Avatar initials for a person, endpoint or tenant label: the first letter
/// of each of the first two words, upper-cased. Words are runs of letters and
/// digits, so punctuation and brackets never become an "initial"
/// ("Sandbox (demo)" is `SD`, not `S(`). A label that starts in a caseless
/// script (Chinese, Japanese, Korean…) gives its first character alone
/// ("臺大醫院 測試" is `臺`): two CJK characters read as a word, not as
/// initials. Returns an empty string when the label has no letter or digit;
/// callers pick their own placeholder.
#[must_use]
pub fn avatar_initials(label: &str) -> String {
    let mut words = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    let Some(first) = words.next().and_then(|w| w.chars().next()) else {
        return String::new();
    };
    let caseless =
        |c: char| c.is_alphabetic() && !c.is_ascii() && !c.is_lowercase() && !c.is_uppercase();
    if caseless(first) {
        return first.to_string();
    }
    let mut out: String = first.to_uppercase().collect();
    if let Some(second) = words.next().and_then(|w| w.chars().next())
        && !caseless(second)
    {
        out.extend(second.to_uppercase());
    }
    out
}

/// JSON text made safe as the raw content of a `<script>` element
/// (`<script type="application/json">…</script>`), where the HTML parser does
/// not decode entities and stops at the first `</script` it meets.
///
/// serde_json escapes only quotes, backslashes and control characters, so a
/// stored string holding `</script>` would end the element and the rest would
/// be read as markup, and one holding `<!--` would put the parser into its
/// escaped-script states. Every `<`, `>` and `&` is written as `\u003c`,
/// `\u003e` and `\u0026`, which `JSON.parse` reads back unchanged. Valid JSON
/// carries those characters only inside strings, so the rewrite never changes
/// the value. Use this for every JSON value a template emits with `|safe`
/// inside a `<script>` element.
#[must_use]
pub fn json_for_script(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        match c {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod json_for_script_tests {
    use super::json_for_script;

    #[test]
    fn script_breaking_text_is_escaped_and_round_trips() {
        let value = serde_json::json!({
            "name": "</script><img src=x onerror=alert(1)>&amp;<!--<script>",
            "nested": ["</SCRIPT>", "a<b>c"],
        });
        let out = json_for_script(&value.to_string());
        for needle in ["<", ">", "&"] {
            assert!(!out.contains(needle), "{needle} left in {out}");
        }
        let back: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(back, value);
    }
}

/// One caller-supplied value as a single URL path segment, or `None` when it
/// cannot be one.
///
/// Both UIs build upstream URLs as `{base}/{type}/{id}` from ids that arrive
/// in a query string, a form or a path parameter. Written into the URL as
/// they are, `../Patient/1` or `x?_format=json` name a different resource or
/// add a query. Every byte outside the RFC 3986 unreserved set is
/// percent-encoded here, so `/`, `?`, `#` and `%` stay inside the segment.
///
/// Encoding cannot help with `.` and `..`: a URL parser removes dot segments
/// in either spelling (`..` and `%2e%2e`). Those, and the empty string, have
/// no segment form, so they answer `None`.
#[must_use]
pub fn path_segment(value: &str) -> Option<String> {
    if value.is_empty() || value.bytes().all(|b| b == b'.') {
        return None;
    }
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

#[cfg(test)]
mod path_segment_tests {
    use super::path_segment;

    #[test]
    fn ordinary_ids_pass_unchanged() {
        for id in ["abc", "A.1-b", "ex_cs~2", "..a", "a.."] {
            assert_eq!(path_segment(id).as_deref(), Some(id));
        }
    }

    #[test]
    fn separators_stay_inside_the_segment() {
        assert_eq!(
            path_segment("../Patient/1").as_deref(),
            Some("..%2FPatient%2F1")
        );
        assert_eq!(path_segment("x?a=b#c").as_deref(), Some("x%3Fa%3Db%23c"));
        assert_eq!(path_segment("%2e%2e").as_deref(), Some("%252e%252e"));
        assert_eq!(path_segment("a|1.0").as_deref(), Some("a%7C1.0"));
        assert_eq!(path_segment("é").as_deref(), Some("%C3%A9"));
    }

    #[test]
    fn dot_segments_and_the_empty_string_have_no_segment_form() {
        for bad in ["", ".", "..", "..."] {
            assert_eq!(path_segment(bad), None, "{bad:?}");
        }
    }
}

/// Re-exported so consumers can name [`askama::Error`] — the error type of
/// [`user_menu`] — without adding their own askama dependency, and without the
/// two crates being able to drift onto different askama versions.
pub use askama;

/// The one binding of the shared partial.
///
/// The field is named `i18n` (not `labels`) on purpose: the markup was lifted
/// out of `crates/ui` verbatim and still says `{{ i18n.t("...") }}`. Renaming
/// the field would mean rewriting the template, which would break the
/// byte-for-byte extraction this crate is built on.
#[derive(Template)]
#[template(path = "partials/user-menu.html")]
struct UserMenuTemplate<'a> {
    i18n: &'a dyn ChromeLabels,
    user: UserIdentity<'a>,
}

#[cfg(test)]
mod initials_tests {
    use super::avatar_initials;

    #[test]
    fn first_letters_of_the_first_two_words() {
        assert_eq!(avatar_initials("Demo User"), "DU");
        assert_eq!(avatar_initials("Ada Byron Lovelace"), "AB");
        assert_eq!(avatar_initials("console-admin"), "CA");
        assert_eq!(avatar_initials("demo"), "D");
        assert_eq!(avatar_initials("  spaced   out  "), "SO");
    }

    #[test]
    fn punctuation_and_brackets_are_never_initials() {
        assert_eq!(avatar_initials("Sandbox (demo)"), "SD");
        assert_eq!(avatar_initials("sandbox (demo)"), "SD");
        assert_eq!(avatar_initials("(test) server"), "TS");
        assert_eq!(avatar_initials("[EU] — Production"), "EP");
        assert_eq!(avatar_initials("\"quoted\" name"), "QN");
        assert_eq!(avatar_initials("()"), "");
        assert_eq!(avatar_initials(""), "");
    }

    #[test]
    fn cjk_names_give_their_first_character() {
        assert_eq!(avatar_initials("臺大醫院 測試"), "臺");
        assert_eq!(avatar_initials("（測試）端點"), "測");
        assert_eq!(avatar_initials("東京 Clinic"), "東");
        assert_eq!(avatar_initials("서울 병원"), "서");
        assert_eq!(avatar_initials("Clinic 東京"), "C");
    }
}
