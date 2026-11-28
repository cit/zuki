//! User-visible strings via [Fluent](https://projectfluent.org).
//!
//! The catalogs live in `data/i18n/{en,de}/zuki.ftl` and are embedded at
//! compile time (`include_str!`), in line with ADR-0001 (single binary).
//! `en` is the reference catalog and the fallback for missing keys; the
//! key sets of both catalogs must stay in sync (checked by a test).
//!
//! Usage:
//! ```ignore
//! zuki_core::i18n::t0("y-ready")
//! zuki_core::i18n::t("y-loading", &[("path", zuki_core::i18n::Value::str(path))])
//! ```
//!
//! Locale resolution: the `language` setting (`"system"` | `"en"` | `"de"`)
//! wins over the environment. There the first variable that is set among
//! `LC_ALL`, `LC_MESSAGES`, `LANG` decides (POSIX precedence); languages
//! other than `de` resolve to `en`. Call [`init`] once at startup; until then (e.g.
//! in unit tests) the global translator defaults to `en`, so tests stay
//! deterministic without touching the global.
//!
//! Isolation marks (U+2068/U+2069) are disabled so translated strings are
//! byte-stable for smoke reports and assertions.

use std::sync::OnceLock;

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentError, FluentResource};
use unic_langid::LanguageIdentifier;

const EN_FTL: &str = include_str!("../../../data/i18n/en/zuki.ftl");
const DE_FTL: &str = include_str!("../../../data/i18n/de/zuki.ftl");

/// One named template argument. The name must match the FTL parameter
/// (e.g. `$path`), the order is irrelevant.
pub enum Value {
    /// String placeholder, e.g. a path or error message.
    Str(String),
    /// Numeric placeholder, used by plural/select expressions.
    Num(i64),
}

impl Value {
    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub fn num(n: i64) -> Self {
        Self::Num(n)
    }
}

/// A translator bound to one locale (plus the `en` fallback for `de`).
///
/// Construct via [`Translator::new`] for tests; the process-wide
/// instance is managed by [`init`] / [`t`].
pub struct Translator {
    locale: &'static str,
    bundle: FluentBundle<FluentResource>,
    fallback: Option<FluentBundle<FluentResource>>,
}

impl Translator {
    /// Builds a standalone translator for `locale` (`"en"` or `"de"`).
    pub fn new(locale: &str) -> Self {
        match locale {
            "de" => Self {
                locale: "de",
                bundle: build_bundle("de", DE_FTL),
                fallback: Some(build_bundle("en", EN_FTL)),
            },
            _ => Self {
                locale: "en",
                bundle: build_bundle("en", EN_FTL),
                fallback: None,
            },
        }
    }

    pub fn locale(&self) -> &'static str {
        self.locale
    }

    /// Formats `key` with the given arguments; `None` if the key is
    /// missing in both catalogs or formatting fails (e.g. a select
    /// expression received an unknown tag).
    pub fn format(&self, key: &str, args: &[(&str, Value)]) -> Option<String> {
        let mut fluent_args = FluentArgs::new();
        for (name, value) in args {
            match value {
                Value::Str(s) => fluent_args.set(*name, s.as_str()),
                Value::Num(n) => fluent_args.set(*name, *n),
            }
        }
        let arg_ref = if args.is_empty() {
            None
        } else {
            Some(&fluent_args)
        };

        for bundle in std::iter::once(&self.bundle).chain(self.fallback.iter()) {
            let Some(message) = bundle.get_message(key) else {
                continue;
            };
            let Some(pattern) = message.value() else {
                continue;
            };
            let mut errors: Vec<FluentError> = Vec::new();
            let out = bundle.format_pattern(pattern, arg_ref, &mut errors);
            // A formatting error means the arguments do not match the
            // message — do not silently fall back to the English text.
            return Some(out.into_owned()).filter(|_| errors.is_empty());
        }
        None
    }
}

impl Default for Translator {
    fn default() -> Self {
        Self::new("en")
    }
}

fn build_bundle(locale: &str, ftl: &str) -> FluentBundle<FluentResource> {
    let langid: LanguageIdentifier = locale
        .parse()
        .unwrap_or_else(|error| panic!("i18n: invalid locale {locale:?}: {error}"));
    let resource =
        FluentResource::try_new(ftl.to_string()).unwrap_or_else(|(_resource, errors)| {
            panic!("i18n: invalid FTL for {locale:?}: {errors:?}")
        });
    // `new_concurrent` (thread-safe memoizer): the translator lives in a
    // process-wide `static` and is queried from several UI threads.
    let mut bundle = FluentBundle::new_concurrent(vec![langid]);
    // Keep strings byte-stable (no U+2068/U+2069 around placeholders).
    bundle.set_use_isolating(false);
    bundle
        .add_resource(resource)
        .unwrap_or_else(|errors| panic!("i18n: key collision in {locale:?}: {errors:?}"));
    bundle
}

/// The process-wide translator. Until [`init`] is called, defaults to `en`
/// (this is what unit tests and the smoke baseline rely on).
static TRANSLATOR: OnceLock<Translator> = OnceLock::new();
static DEFAULT_EN: OnceLock<Translator> = OnceLock::new();

fn translator() -> &'static Translator {
    TRANSLATOR
        .get()
        .unwrap_or_else(|| DEFAULT_EN.get_or_init(Translator::default))
}

/// Initializes the locale for the whole process. Returns the locale that
/// is actually in use (`"en"` or `"de"`). Call exactly once at startup.
pub fn init(locale: &str) -> &'static str {
    let locale = if locale.starts_with("de") { "de" } else { "en" };
    TRANSLATOR.get_or_init(|| Translator::new(locale)).locale
}

/// The locale in use right now (`"en"` before [`init`]).
pub fn current_locale() -> &'static str {
    translator().locale
}

/// Translates `key` without arguments.
///
/// Unknown keys fall back to the key itself so problems are visible in the
/// UI instead of vanishing (and logged in debug builds).
pub fn t0(key: &str) -> String {
    t(key, &[])
}

/// Translates `key` with the given named arguments.
pub fn t(key: &str, args: &[(&str, Value)]) -> String {
    let Some(out) = translator().format(key, args) else {
        #[cfg(debug_assertions)]
        eprintln!("zuki i18n: missing key or bad arguments: {key}");
        return key.to_string();
    };
    out
}

/// Resolves the UI locale from the `language` setting and the locale
/// environment (in precedence order). Pure on its inputs so it is
/// testable; `configured` accepts `"system"`, `"en"`, `"de"` (case- and
/// case-insensitive, surrounding whitespace tolerated).
pub fn resolve_locale(
    configured: Option<&str>,
    lc_all: Option<&str>,
    lc_messages: Option<&str>,
    lang: Option<&str>,
) -> &'static str {
    if let Some(value) = configured {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "en" => return "en",
            "de" => return "de",
            "system" => {}
            other => {
                eprintln!(
                    "zuki i18n: unknown language setting {other:?}, falling back to the system locale"
                );
            }
        }
    }
    // POSIX precedence: the first variable that is set (non-empty) decides
    // the locale; later ones are not consulted. Only `en` and `de` are
    // shipped, every other language (including `C`/`POSIX`) maps to `en`.
    let decisive = [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find_map(base_language);
    match decisive.as_deref() {
        Some("de") => "de",
        _ => "en",
    }
}

/// `de_DE.UTF-8` → `de`, `en-US` → `en`, `de@euro` → `de`, `de.UTF-8` → `de`.
fn base_language(value: &str) -> Option<String> {
    value
        .split(['_', '-', '@', '.'])
        .next()
        .filter(|part| !part.is_empty())
        .map(|part| part.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_english_without_init() {
        assert_eq!(current_locale(), "en");
        assert_eq!(t0("y-ready"), "Ready");
    }

    #[test]
    fn formats_string_arguments() {
        assert_eq!(
            t("y-loading", &[("path", Value::str("/tmp/zuki"))]),
            "Loading /tmp/zuki …"
        );
    }

    #[test]
    fn formats_number_arguments_and_plurals() {
        assert_eq!(t("y-yanked", &[("n", Value::num(1))]), "Yanked 1 item");
        assert_eq!(t("y-yanked", &[("n", Value::num(3))]), "Yanked 3 items");
    }

    #[test]
    fn select_expressions_use_locale_independent_tags() {
        assert_eq!(
            t(
                "y-sorted",
                &[("by", Value::str("name")), ("order", Value::str("asc"))]
            ),
            "Sorted by name (ascending)"
        );
        assert_eq!(
            t(
                "y-pasting",
                &[
                    ("verb", Value::str("move")),
                    ("n", Value::num(2)),
                    ("dst", Value::str("/sub")),
                ]
            ),
            "Moving 2 items → /sub"
        );
    }

    #[test]
    fn german_translates_and_falls_back_to_english() {
        let de = Translator::new("de");
        assert_eq!(de.locale(), "de");
        assert_eq!(de.format("y-ready", &[]).as_deref(), Some("Bereit"));
        assert_eq!(
            de.format("y-yanked", &[("n", Value::num(2),)]).as_deref(),
            Some("2 Elemente in die Zwischenablage kopiert")
        );
        assert_eq!(
            de.format(
                "y-remove-heading",
                &[("mode", Value::str("trash"),), ("n", Value::num(1))]
            )
            .as_deref(),
            Some("1 Element in den Papierkorb verschieben?")
        );
    }

    #[test]
    fn unknown_key_yields_the_key_itself() {
        assert_eq!(t0("y-does-not-exist"), "y-does-not-exist");
    }

    #[test]
    fn catalogs_have_parity() {
        fn keys(ftl: &str) -> std::collections::BTreeSet<String> {
            let resource = FluentResource::try_new(ftl.to_string()).expect("valid FTL");
            resource
                .entries()
                .filter_map(|entry| match entry {
                    fluent_syntax::ast::Entry::Message(m) => Some(m.id.name.to_string()),
                    fluent_syntax::ast::Entry::Term(t) => Some(t.id.name.to_string()),
                    _ => None,
                })
                .collect()
        }
        let en = keys(EN_FTL);
        let de = keys(DE_FTL);
        let missing_in_de: Vec<&String> = en.difference(&de).collect();
        let missing_in_en: Vec<&String> = de.difference(&en).collect();
        assert!(
            missing_in_de.is_empty(),
            "keys missing in de catalog: {missing_in_de:?}"
        );
        assert!(
            missing_in_en.is_empty(),
            "keys missing in en catalog: {missing_in_en:?}"
        );
    }

    /// Collects the `$variables` a pattern references, including the
    /// selectors and variants of (nested) select expressions.
    fn collect_variables(
        pattern: &fluent_syntax::ast::Pattern<&str>,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        use fluent_syntax::ast::{Expression, InlineExpression, PatternElement};
        fn inline(expr: &InlineExpression<&str>, out: &mut std::collections::BTreeSet<String>) {
            match expr {
                InlineExpression::VariableReference { id } => {
                    out.insert(id.name.to_string());
                }
                InlineExpression::Placeable { expression } => expression_vars(expression, out),
                _ => {}
            }
        }
        fn expression_vars(expr: &Expression<&str>, out: &mut std::collections::BTreeSet<String>) {
            match expr {
                Expression::Inline(expr) => inline(expr, out),
                Expression::Select { selector, variants } => {
                    inline(selector, out);
                    for variant in variants {
                        collect_variables(&variant.value, out);
                    }
                }
            }
        }
        for element in &pattern.elements {
            if let PatternElement::Placeable { expression } = element {
                expression_vars(expression, out);
            }
        }
    }

    #[test]
    fn catalogs_use_the_same_placeholders() {
        fn variables(
            ftl: &str,
        ) -> std::collections::BTreeMap<String, std::collections::BTreeSet<String>> {
            let resource = FluentResource::try_new(ftl.to_string()).expect("valid FTL");
            resource
                .entries()
                .filter_map(|entry| match entry {
                    fluent_syntax::ast::Entry::Message(m) => {
                        let mut vars = std::collections::BTreeSet::new();
                        if let Some(pattern) = &m.value {
                            collect_variables(pattern, &mut vars);
                        }
                        Some((m.id.name.to_string(), vars))
                    }
                    _ => None,
                })
                .collect()
        }
        let en = variables(EN_FTL);
        let de = variables(DE_FTL);
        for (key, en_vars) in &en {
            assert_eq!(
                Some(en_vars),
                de.get(key),
                "placeholders of {key} differ between en and de"
            );
        }
    }

    #[test]
    fn german_handles_selects_and_composed_messages() {
        let de = Translator::new("de");
        assert_eq!(
            de.format(
                "y-removing",
                &[("verb", Value::str("delete")), ("n", Value::num(2))]
            )
            .as_deref(),
            Some("Lösche 2 Elemente dauerhaft …")
        );
        assert_eq!(
            de.format(
                "y-sorted",
                &[("by", Value::str("size")), ("order", Value::str("desc"))]
            )
            .as_deref(),
            Some("Sortiert nach Größe (absteigend)")
        );
        assert_eq!(
            de.format("y-count-directory", &[("n", Value::num(1))])
                .as_deref(),
            Some("1 Verzeichnis")
        );
    }

    #[test]
    fn missing_argument_is_reported_instead_of_formatted() {
        // A call site that forgets an argument must not render a
        // half-formatted string; `t` then falls back to the key.
        assert_eq!(Translator::new("en").format("y-loading", &[]), None);
        assert_eq!(t("y-loading", &[]), "y-loading");
    }

    #[test]
    fn resolve_locale_prefers_the_setting() {
        assert_eq!(
            resolve_locale(Some("de"), Some("en_US.UTF-8"), None, Some("en_US.UTF-8")),
            "de"
        );
        assert_eq!(
            resolve_locale(Some("en"), Some("de_DE.UTF-8"), None, None),
            "en"
        );
        // "system" (case-insensitive) defers to the environment.
        assert_eq!(
            resolve_locale(Some("SYSTEM"), Some("de_DE.UTF-8"), None, None),
            "de"
        );
        // Unknown setting falls back to the environment.
        assert_eq!(
            resolve_locale(Some("fr"), None, None, Some("en_US.UTF-8")),
            "en"
        );
        assert_eq!(resolve_locale(None, Some("de_DE.UTF-8"), None, None), "de");
    }

    #[test]
    fn resolve_locale_walks_the_environment() {
        // LC_ALL wins over LC_MESSAGES, LC_MESSAGES over LANG.
        assert_eq!(
            resolve_locale(
                Some("system"),
                Some("de_DE.UTF-8"),
                Some("en_US.UTF-8"),
                Some("en_US.UTF-8")
            ),
            "de"
        );
        assert_eq!(
            resolve_locale(None, None, Some("de_DE.UTF-8"), Some("en_US.UTF-8")),
            "de"
        );
        assert_eq!(
            resolve_locale(None, None, Some("en_US.UTF-8"), Some("de_DE.UTF-8")),
            "en"
        );
        // The first variable that is set decides, even if its language is
        // not shipped: an explicit `fr`/`C` must not fall through to a
        // lower-priority `de`.
        assert_eq!(
            resolve_locale(
                None,
                Some("fr_FR.UTF-8"),
                Some("de_DE.UTF-8"),
                Some("de_DE.UTF-8")
            ),
            "en"
        );
        assert_eq!(
            resolve_locale(None, Some("C"), Some("de_DE.UTF-8"), None),
            "en"
        );
        assert_eq!(resolve_locale(None, None, None, Some("de@euro")), "de");
        assert_eq!(resolve_locale(None, None, None, Some("de.UTF-8")), "de");
        // An empty variable counts as unset.
        assert_eq!(resolve_locale(None, Some(""), None, Some("de_DE")), "de");
        // Unsupported base language → en.
        assert_eq!(resolve_locale(None, None, None, Some("fr_FR.UTF-8")), "en");
        assert_eq!(resolve_locale(None, None, None, None), "en");
    }
}
