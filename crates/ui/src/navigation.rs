//! Same-origin navigation between editing surfaces (#1723).
//!
//! An explicit return destination stays optional: callers compute their own
//! fallback from the current saved/new state rather than posting a fallback
//! back as though the user had explicitly opened the editor from there.

use reqwest::Url;

const UI_ORIGIN: &str = "https://hfs.invalid";

/// Validates and normalizes a relative `/ui` destination, retaining its query
/// and fragment. Absolute/network URLs, ambiguous escaped path separators,
/// and traversal that leaves `/ui` are rejected rather than used as redirects.
pub(crate) fn safe_ui_return(requested: Option<&str>) -> Option<String> {
    let requested = requested?;
    if !requested.starts_with('/')
        || requested.starts_with("//")
        || requested.chars().any(|c| c.is_control() || c == '\\')
    {
        return None;
    }
    let path = requested.split(['?', '#']).next()?;
    if path != "/ui" && !path.starts_with("/ui/") {
        return None;
    }

    // URL parsing normalizes encoded dots too. Check the unnormalized path
    // first so `/ui/../ui` cannot leave the allowed tree and then re-enter it.
    let mut depth = 0usize;
    for segment in path[1..].split('/') {
        let decoded = decode_segment(segment)?;
        match decoded.as_str() {
            "" | "." => {}
            ".." => {
                if depth <= 1 {
                    return None;
                }
                depth -= 1;
            }
            _ => depth += 1,
        }
    }
    let base = Url::parse(UI_ORIGIN).ok()?;
    let url = base.join(requested).ok()?;
    if url.origin() != base.origin() || (url.path() != "/ui" && !url.path().starts_with("/ui/")) {
        return None;
    }
    Some(relative_url(&url))
}

/// Adds a validated explicit origin to an internal destination. Existing
/// `return_to` values are replaced, and query/fragment values are URL encoded.
pub(crate) fn with_return(destination: &str, return_to: Option<&str>) -> String {
    let destination = safe_ui_return(Some(destination)).unwrap_or_else(|| "/ui".to_string());
    let Some(return_to) = safe_ui_return(return_to) else {
        return destination;
    };
    let base = Url::parse(UI_ORIGIN).expect("constant UI origin is valid");
    let mut url = base.join(&destination).expect("validated UI destination");
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(key, _)| key != "return_to")
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    pairs.push(("return_to".to_string(), return_to));
    url.set_query(Some(
        &form_urlencoded::Serializer::new(String::new())
            .extend_pairs(pairs)
            .finish(),
    ));
    relative_url(&url)
}

/// Longest origin carried along (a chain of origins nests one `return_to`
/// in another; past this the page simply falls back to its structural
/// parent).
const MAX_ORIGIN: usize = 2048;

/// The page a request was opened from (C8, DESIGN.md § 6b): its `return_to`
/// query parameter, when that is a safe `/ui` destination
/// ([`safe_ui_return`]). The page head's back link returns there.
pub(crate) fn origin_in_query(query: Option<&str>) -> Option<String> {
    let value = form_urlencoded::parse(query?.as_bytes())
        .find(|(key, _)| key == "return_to")
        .map(|(_, value)| value.into_owned())?;
    if value.len() > MAX_ORIGIN {
        return None;
    }
    safe_ui_return(Some(&value))
}

/// The origin carried by a form's page: the `return_to` of a same-origin
/// `Referer` (the console sends no `Referrer-Policy`, so the browser default
/// keeps the full URL for same-origin requests). `host` is the request's
/// `Host`; a referer from another authority carries nothing.
pub(crate) fn origin_in_referer(referer: Option<&str>, host: Option<&str>) -> Option<String> {
    let url = Url::parse(referer?).ok()?;
    let authority = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str()?),
        None => url.host_str()?.to_string(),
    };
    if !host.is_some_and(|host| host.eq_ignore_ascii_case(&authority)) {
        return None;
    }
    origin_in_query(url.query())
}

/// A redirect that lands on the origin's own page lands on the origin
/// itself, with its filters, sort, page and fragment: Save, Cancel and
/// Delete then return to exactly the list the user came from. `location` is
/// the redirect target (a relative `/ui` path, or an absolute URL on this
/// server); anything else is left alone.
pub(crate) fn redirect_to_origin(location: &str, origin: &str) -> Option<String> {
    let base = Url::parse(UI_ORIGIN).expect("constant UI origin is valid");
    let target = if location.starts_with('/') && !location.starts_with("//") {
        base.join(location).ok()?
    } else {
        let absolute = Url::parse(location).ok()?;
        base.join(&relative_url(&absolute)).ok()?
    };
    let mut origin_url = base.join(origin).ok()?;
    if target.path() != origin_url.path() {
        return None;
    }
    // What the redirect adds to the page (a `done=` notice) rides along;
    // the origin's own parameters win.
    let mut pairs: Vec<(String, String)> = origin_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    for (key, value) in target.query_pairs() {
        if !pairs.iter().any(|(k, _)| *k == key) {
            pairs.push((key.into_owned(), value.into_owned()));
        }
    }
    if pairs.is_empty() {
        origin_url.set_query(None);
    } else {
        origin_url.set_query(Some(
            &form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs)
                .finish(),
        ));
    }
    let landed = relative_url(&origin_url);
    (landed != relative_url(&target)).then_some(landed)
}

/// Middleware (C8). A page opened with an origin that answers with a
/// redirect keeps the origin on the redirect. And a form posted from a page
/// that was opened with an origin
/// (Save, Delete, Cancel on a detail page), answered with a redirect to that
/// origin's page, lands on the origin itself: the list as it was filtered,
/// sorted and paged. The origin comes from the posting page's address (the
/// same-origin `Referer`), so forms need no hidden field. Covers `Location`
/// on a redirect and htmx's `HX-Redirect` / plain-path `HX-Location`.
pub(crate) async fn land_on_origin(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::{HeaderName, HeaderValue, Method, header};
    if request.method() == Method::GET || request.method() == Method::HEAD {
        // A page that answers with a redirect (a canonical address, the
        // current version of a code system) keeps the origin it was opened
        // with, so the page it lands on still has its back link.
        let origin = origin_in_query(request.uri().query());
        let mut response = next.run(request).await;
        if let Some(origin) = origin
            && response.status().is_redirection()
        {
            let carried = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .filter(|v| {
                    safe_ui_return(Some(v)).is_some()
                        && origin_in_query(v.split_once('?').map(|(_, q)| q)).is_none()
                })
                .map(|v| with_return(v, Some(&origin)));
            if let Some(carried) = carried
                && let Ok(value) = HeaderValue::from_str(&carried)
            {
                response.headers_mut().insert(header::LOCATION, value);
            }
        }
        return response;
    }
    let origin = {
        let headers = request.headers();
        let text = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
        origin_in_referer(text(header::REFERER), text(header::HOST))
    };
    let mut response = next.run(request).await;
    let Some(origin) = origin else {
        return response;
    };
    let redirect = response.status().is_redirection();
    for (name, applies) in [
        (header::LOCATION, redirect),
        (HeaderName::from_static("hx-redirect"), true),
        (HeaderName::from_static("hx-location"), true),
    ] {
        if !applies {
            continue;
        }
        let landed = response
            .headers()
            .get(&name)
            .and_then(|v| v.to_str().ok())
            .filter(|v| !v.trim_start().starts_with('{'))
            .and_then(|v| redirect_to_origin(v, &origin));
        if let Some(landed) = landed
            && let Ok(value) = HeaderValue::from_str(&landed)
        {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn relative_url(url: &Url) -> String {
    let mut target = url.path().to_string();
    if let Some(query) = url.query() {
        target.push('?');
        target.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        target.push('#');
        target.push_str(fragment);
    }
    target
}

fn decode_segment(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = if bytes[index] == b'%' {
            let hex = std::str::from_utf8(bytes.get(index + 1..index + 3)?).ok()?;
            index += 3;
            u8::from_str_radix(hex, 16).ok()?
        } else {
            let byte = bytes[index];
            index += 1;
            byte
        };
        // A path separator must be literal, and encoded controls must not
        // acquire meaning after routing or another decoding pass.
        if byte == b'/' || byte == b'\\' || byte == b'%' || byte.is_ascii_control() {
            return None;
        }
        decoded.push(byte);
    }
    let decoded = String::from_utf8(decoded).ok()?;
    (!decoded.chars().any(char::is_control)).then_some(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_is_the_validated_return_to_parameter_with_its_query_and_fragment() {
        assert_eq!(origin_in_query(None), None);
        assert_eq!(origin_in_query(Some("type=Patient")), None);
        let origin = "/ui/e/default/data/resources?type=Patient&q=Ann#results";
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("type", "Patient")
            .append_pair("return_to", origin)
            .finish();
        assert_eq!(origin_in_query(Some(&query)).as_deref(), Some(origin));
        for hostile in [
            "https://evil.example/ui",
            "//evil.example/ui",
            "/ui/../..",
            "/ui/%2e%2e/%2e%2e",
            "javascript:alert(1)",
            "/ui\\evil",
            "/other",
        ] {
            let query = form_urlencoded::Serializer::new(String::new())
                .append_pair("return_to", hostile)
                .finish();
            assert_eq!(origin_in_query(Some(&query)), None, "{hostile:?}");
        }
        let long = format!("/ui/resources?q={}", "a".repeat(MAX_ORIGIN));
        let query = form_urlencoded::Serializer::new(String::new())
            .append_pair("return_to", &long)
            .finish();
        assert_eq!(origin_in_query(Some(&query)), None);
    }

    #[test]
    fn a_form_carries_the_origin_of_its_page_through_a_same_origin_referer() {
        let referer = "http://console.test:8080/ui/idp/main/clients/app?return_to=%2Fui%2Fidp%2Fmain%2Fclients%3Fq%3Dportal";
        assert_eq!(
            origin_in_referer(Some(referer), Some("console.test:8080")).as_deref(),
            Some("/ui/idp/main/clients?q=portal")
        );
        assert_eq!(origin_in_referer(Some(referer), Some("other.test")), None);
        assert_eq!(origin_in_referer(Some(referer), None), None);
        assert_eq!(origin_in_referer(None, Some("console.test:8080")), None);
        assert_eq!(
            origin_in_referer(Some("http://console.test/ui/idp"), Some("console.test")),
            None
        );
    }

    #[test]
    fn a_redirect_to_the_origins_page_lands_on_the_origin_itself() {
        let origin = "/ui/idp/main/clients?q=portal&sort=name#list";
        assert_eq!(
            redirect_to_origin("/ui/idp/main/clients", origin).as_deref(),
            Some(origin)
        );
        assert_eq!(
            redirect_to_origin("/ui/idp/main/clients?done=deleted", origin).as_deref(),
            Some("/ui/idp/main/clients?q=portal&sort=name&done=deleted#list")
        );
        assert_eq!(
            redirect_to_origin("http://console.test/ui/idp/main/clients", origin).as_deref(),
            Some(origin)
        );
        // Another page, or the origin already: unchanged.
        assert_eq!(redirect_to_origin("/ui/idp/main/users", origin), None);
        assert_eq!(redirect_to_origin(origin, origin), None);
    }

    #[test]
    fn navigation_retains_absence_and_valid_query_fragment_destinations() {
        assert_eq!(safe_ui_return(None), None);
        for target in [
            "/ui",
            "/ui/",
            "/ui/resources?type=Patient&url=%2FPatient%3Fname%3DAna#results",
            "/ui/search-parameters?base=&q=Jos%C3%A9&sel=https%3A%2F%2Fexample.org%2Fsp",
            "/ui/sql/views?lib=a.b-1",
        ] {
            assert_eq!(safe_ui_return(Some(target)).as_deref(), Some(target));
        }
    }

    #[test]
    fn navigation_normalizes_traversal_within_ui() {
        assert_eq!(
            safe_ui_return(Some("/ui/sql/../resources")),
            Some("/ui/resources".into())
        );
        assert_eq!(
            safe_ui_return(Some("/ui/sql/%2e%2E/resources?type=Patient#x")),
            Some("/ui/resources?type=Patient#x".into())
        );
    }

    #[test]
    fn navigation_rejects_external_ambiguous_and_escaping_targets() {
        for target in [
            "",
            "ui/resources",
            " /ui",
            "//evil.test/ui",
            "https://evil.test/ui",
            "javascript:alert(1)",
            "/ui-other",
            "/uiframe/resources",
            "/ui/../resources",
            "/ui/../ui/resources",
            "/ui/%2e%2e/resources",
            "/ui/sql/../../ui",
            "/ui/%2f%2fevil.test",
            "/ui/%5c..%5c",
            "/ui/\\evil.test",
            "/ui/%00",
            "/ui/%0D%0a",
            "/ui/%252e%252e/resources",
            "/ui/%",
            "/ui/%GG",
            "/ui/%C2%85",
            "/ui?x=\n",
            "/ui#\t",
        ] {
            assert_eq!(safe_ui_return(Some(target)), None, "{target:?}");
        }
    }

    #[test]
    fn navigation_encodes_one_return_target_before_the_destination_fragment() {
        let origin = "/ui/search-parameters?base=Patient&sel=https%3A%2F%2Fexample.org%2Fx#detail";
        let target = with_return(
            "/ui/editor?type=SearchParameter&id=one&return_to=old#json",
            Some(origin),
        );
        let parsed = Url::parse(UI_ORIGIN).unwrap().join(&target).unwrap();
        let pairs: Vec<_> = parsed.query_pairs().collect();
        assert_eq!(
            pairs.iter().filter(|(key, _)| key == "return_to").count(),
            1
        );
        assert_eq!(
            pairs.iter().find(|(key, _)| key == "return_to").unwrap().1,
            origin
        );
        assert_eq!(parsed.fragment(), Some("json"));
        assert!(target.starts_with("/ui/editor?type=SearchParameter&id=one&return_to=%2Fui%2F"));
    }

    #[test]
    fn navigation_does_not_turn_missing_or_invalid_origins_into_explicit_fallbacks() {
        assert_eq!(
            with_return("/ui/sql/queries?lib=new#details", None),
            "/ui/sql/queries?lib=new#details"
        );
        assert_eq!(
            with_return("/ui/editor?type=Patient", Some("//evil.test")),
            "/ui/editor?type=Patient"
        );
        assert_eq!(with_return("https://evil.test", None), "/ui");
    }
}
