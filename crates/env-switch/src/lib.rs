//! The one reader of on/off environment variables (port of upstream #3263,
//! extended to every switch of the fork).
//!
//! Every boolean setting of `hfs`, `hts` and their libraries reads its value
//! here, so they all accept the same spellings and none of them turns a value
//! it does not recognise into a setting the operator did not ask for:
//!
//! - `true`, `1`, `yes`, `on` switch on; `false`, `0`, `no`, `off` switch off;
//!   any case, surrounding whitespace ignored ([`parse_switch`]);
//! - an unset or blank variable keeps the setting's default;
//! - anything else (`enabled`, `tru`, `2`, a value that is not Unicode) is an
//!   error naming the variable and the value ([`switch_value`],
//!   [`switch_from_env`]), and the servers refuse to start on it.
//!
//! Before this crate, `HFS_AUTH_ENABLED=yes` (or `"true "`) started the server
//! with authentication off, `HFS_SUBSCRIPTIONS_ENABLED=enabled` turned the
//! engine on and a misspelt `HFS_TENANT_STRICT_VALIDATION` turned tenant
//! validation off, each without a word.
//!
//! Constructors that cannot return an error (`from_env() -> Self`) use
//! [`switch_or`] / [`env_switch_or`] and pass the *protective* value for an
//! unrecognised spelling (authentication on, `Secure` cookies, private
//! endpoints refused, forwarded headers not trusted), so an embedder that
//! skips the startup check does not run open either.
//!
//! The crate has no dependencies: every crate with a switch depends on it.

use std::ffi::OsStr;

/// The accepted spellings, for messages.
pub const ACCEPTED: &str = "true, false, 1, 0, yes, no, on or off";

const ON: [&str; 4] = ["true", "1", "yes", "on"];
const OFF: [&str; 4] = ["false", "0", "no", "off"];

/// Reads an on/off value: `true`/`false`, `1`/`0`, `yes`/`no`, `on`/`off`, in
/// any case and with surrounding whitespace ignored. `None` for anything else,
/// a blank value included.
pub fn parse_switch(value: &str) -> Option<bool> {
    let value = value.trim();
    if ON.iter().any(|on| value.eq_ignore_ascii_case(on)) {
        Some(true)
    } else if OFF.iter().any(|off| value.eq_ignore_ascii_case(off)) {
        Some(false)
    } else {
        None
    }
}

/// The message for `name` set to `value`, a value [`parse_switch`] does not
/// recognise.
pub fn invalid_value(name: &str, value: &str) -> String {
    format!("{name}={value:?} is not a recognised value; use {ACCEPTED}")
}

/// The message for `name` set to a value that is not valid Unicode.
pub fn not_unicode(name: &str, value: &OsStr) -> String {
    format!("{name}={value:?} is not valid Unicode; use {ACCEPTED}")
}

/// Reads the on/off variable `name` whose raw value is `value` (`None`:
/// unset). An unset or blank value is `default`; a value [`parse_switch`]
/// does not recognise is an error naming the variable and the value.
pub fn switch_value(name: &str, value: Option<&str>, default: bool) -> Result<bool, String> {
    match value {
        None => Ok(default),
        Some(v) if v.trim().is_empty() => Ok(default),
        Some(v) => parse_switch(v).ok_or_else(|| invalid_value(name, v)),
    }
}

/// [`switch_value`], reading `value` as `on_invalid` when it is not a
/// recognised spelling. Pass the protective setting as `on_invalid`; the
/// startup check reports the value.
pub fn switch_or(name: &str, value: Option<&str>, default: bool, on_invalid: bool) -> bool {
    switch_value(name, value, default).unwrap_or(on_invalid)
}

/// Reads the on/off variable `name` from the process environment, as
/// [`switch_value`]. A value that is not Unicode is an error too: read as
/// unset, it would turn a setting the operator made into the default.
pub fn switch_from_env(name: &str, default: bool) -> Result<bool, String> {
    let Some(raw) = std::env::var_os(name) else {
        return Ok(default);
    };
    let value = raw.to_str().ok_or_else(|| not_unicode(name, &raw))?;
    switch_value(name, Some(value), default)
}

/// [`switch_from_env`], reading an unrecognised (or non-Unicode) value as
/// `on_invalid`.
pub fn env_switch_or(name: &str, default: bool, on_invalid: bool) -> bool {
    switch_from_env(name, default).unwrap_or(on_invalid)
}

/// The error for `name`, if its value in the process environment is not a
/// usable switch (unrecognised or not Unicode). For startup checks.
pub fn env_switch_error(name: &str) -> Option<String> {
    switch_from_env(name, false).err()
}

/// One message for each of `names` whose value `get` returns and is not a
/// usable switch. For startup checks over an injected environment.
pub fn switch_errors<'a>(
    names: impl IntoIterator<Item = &'a str>,
    get: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    names
        .into_iter()
        .filter_map(|name| switch_value(name, get(name).as_deref(), false).err())
        .collect()
}

/// Value parsers for `clap` arguments backed by an environment variable
/// (`#[arg(env = "...", value_parser = helios_env_switch::arg::default_on)]`).
///
/// `clap` hands an empty or blank variable to the parser, so each parser knows
/// the default it stands for: keep the parser in step with the argument's
/// `default_value`. These are plain functions; the crate does not depend on
/// `clap`.
pub mod arg {
    use super::{ACCEPTED, parse_switch};

    fn parse(value: &str, blank: Option<bool>) -> Result<bool, String> {
        if value.trim().is_empty() {
            return blank.ok_or_else(|| format!("a value is required; use {ACCEPTED}"));
        }
        parse_switch(value)
            .ok_or_else(|| format!("{value:?} is not a recognised value; use {ACCEPTED}"))
    }

    /// A switch whose default is on: blank is `true`.
    pub fn default_on(value: &str) -> Result<bool, String> {
        parse(value, Some(true))
    }

    /// A switch whose default is off: blank is `false`.
    pub fn default_off(value: &str) -> Result<bool, String> {
        parse(value, Some(false))
    }

    /// A switch without a default (an `Option<bool>` argument): blank is an
    /// error, as it would otherwise have to pick a side.
    pub fn required(value: &str) -> Result<bool, String> {
        parse(value, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "EXAMPLE_SWITCH";

    #[test]
    fn every_spelling_in_any_case_and_padding() {
        for on in [
            "true", "TRUE", "True", "1", "yes", "YES", "on", "On", " true ", "true\n", "\ton",
        ] {
            assert_eq!(parse_switch(on), Some(true), "{on:?}");
        }
        for off in [
            "false", "False", "0", "no", "NO", "off", "OFF", " false ", "off\r\n",
        ] {
            assert_eq!(parse_switch(off), Some(false), "{off:?}");
        }
    }

    #[test]
    fn anything_else_is_not_a_switch() {
        for unknown in [
            "",
            "  ",
            "enabled",
            "disabled",
            "tru",
            "2",
            "-1",
            "y",
            "n",
            "t",
            "f",
            "true false",
            "on!",
            "true\u{200b}",
            "01",
        ] {
            assert_eq!(parse_switch(unknown), None, "{unknown:?}");
        }
    }

    #[test]
    fn unset_and_blank_keep_the_default() {
        for default in [true, false] {
            assert_eq!(switch_value(NAME, None, default), Ok(default));
            assert_eq!(switch_value(NAME, Some(""), default), Ok(default));
            assert_eq!(switch_value(NAME, Some(" \t"), default), Ok(default));
        }
        assert_eq!(switch_value(NAME, Some("off"), true), Ok(false));
        assert_eq!(switch_value(NAME, Some(" YES "), false), Ok(true));
    }

    #[test]
    fn an_unrecognised_value_is_an_error_naming_variable_and_value() {
        let error = switch_value(NAME, Some("enabled"), false).unwrap_err();
        assert_eq!(
            error,
            "EXAMPLE_SWITCH=\"enabled\" is not a recognised value; \
             use true, false, 1, 0, yes, no, on or off"
        );
    }

    #[test]
    fn switch_or_reads_an_unrecognised_value_as_the_protective_setting() {
        assert!(switch_or(NAME, Some("nope"), false, true));
        assert!(!switch_or(NAME, Some("nope"), true, false));
        assert!(!switch_or(NAME, None, false, true));
        assert!(switch_or(NAME, Some("on"), false, false));
    }

    #[test]
    fn switch_errors_names_only_the_bad_ones() {
        let get = |name: &str| match name {
            "EXAMPLE_A" => Some("yes".to_string()),
            "EXAMPLE_B" => Some("maybe".to_string()),
            "EXAMPLE_C" => Some(" ".to_string()),
            _ => None,
        };
        let errors = switch_errors(["EXAMPLE_A", "EXAMPLE_B", "EXAMPLE_C", "EXAMPLE_D"], get);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].starts_with("EXAMPLE_B=\"maybe\""), "{errors:?}");
    }

    #[test]
    fn process_environment_reads_and_refuses_non_unicode() {
        // A name no other test or component uses, so mutating it is safe.
        const VAR: &str = "HELIOS_ENV_SWITCH_SELF_TEST";
        unsafe { std::env::remove_var(VAR) };
        assert_eq!(switch_from_env(VAR, true), Ok(true));
        unsafe { std::env::set_var(VAR, " Off ") };
        assert_eq!(switch_from_env(VAR, true), Ok(false));
        assert!(env_switch_error(VAR).is_none());
        unsafe { std::env::set_var(VAR, "maybe") };
        assert!(env_switch_or(VAR, false, true));
        assert!(env_switch_error(VAR).unwrap().contains("\"maybe\""));
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            // "true" followed by a Latin-1 no-break space.
            let value = std::ffi::OsString::from_vec(b"true\xa0".to_vec());
            unsafe { std::env::set_var(VAR, &value) };
            let error = switch_from_env(VAR, false).unwrap_err();
            assert!(error.contains("not valid Unicode"), "{error}");
            assert!(env_switch_or(VAR, false, true));
            assert!(!env_switch_or(VAR, true, false));
        }
        unsafe { std::env::remove_var(VAR) };
    }

    #[test]
    fn arg_parsers_know_their_blank_default() {
        assert_eq!(arg::default_on(""), Ok(true));
        assert_eq!(arg::default_on("  "), Ok(true));
        assert_eq!(arg::default_off(""), Ok(false));
        assert_eq!(arg::default_on("off"), Ok(false));
        assert_eq!(arg::default_off(" Yes "), Ok(true));
        assert!(arg::required("").is_err());
        assert_eq!(arg::required("1"), Ok(true));
        let error = arg::default_on("garbage").unwrap_err();
        assert!(
            error.contains("\"garbage\"") && error.contains(ACCEPTED),
            "{error}"
        );
    }
}
