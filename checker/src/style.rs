//! Optional checks of keys and texts. `--enable` selects them.

use std::collections::BTreeSet;

use embedded_i18n_catalog::CONTEXT_SEPARATOR;

use crate::{Options, Reporter, Severity, catalogs::Catalog, french};

/// The diagnostic codes that `--enable` accepts.
pub const OPTIONAL: &[&str] = &["french-typography", "key-style"];

pub fn check(catalog: &Catalog, options: &Options, reporter: &mut Reporter<'_>) {
    if options.enable.contains("key-style") {
        key_style(catalog, reporter);
    }
    // Other French locales, such as `fr-CA`, have other rules for spaces.
    if options.enable.contains("french-typography")
        && matches!(catalog.locale.as_str(), "fr" | "fr-FR")
    {
        french_typography(catalog, reporter);
    }
}

fn french_typography(catalog: &Catalog, reporter: &mut Reporter<'_>) {
    let messages = catalog.translations.messages.iter();
    let plurals = catalog.translations.plurals.iter();
    let texts =
        messages.chain(plurals.flat_map(|(key, forms)| forms.iter().map(move |form| (key, form))));
    for (key, text) in texts {
        let key = key.replace(CONTEXT_SEPARATOR, ".");
        for issue in french::issues(text) {
            catalog.report(
                reporter,
                "french-typography",
                Severity::Warning,
                Some(&key),
                format!("{key:?}: {issue}"),
            );
        }
    }
}

fn key_style(catalog: &Catalog, reporter: &mut Reporter<'_>) {
    let keys: BTreeSet<_> = catalog
        .translations
        .messages
        .keys()
        .chain(catalog.translations.plurals.keys())
        .map(|key| key.replace(CONTEXT_SEPARATOR, "."))
        .collect();
    let mut groups = BTreeSet::new();
    for key in &keys {
        groups.extend(
            key.match_indices('.')
                .map(|(end, _)| &key[..end])
                .filter(|group| keys.contains(*group)),
        );
        if !is_dotted_snake_case(key) {
            catalog.report(
                reporter,
                "key-style",
                Severity::Warning,
                Some(key),
                format!("{key:?} is not a dotted lowercase snake_case key"),
            );
        }
    }
    for group in groups {
        catalog.report(
            reporter,
            "key-style",
            Severity::Warning,
            Some(group),
            format!("{group:?} is both a message and a group of messages"),
        );
    }
}

/// Two segments or more, each `[a-z][a-z0-9_]*`.
fn is_dotted_snake_case(key: &str) -> bool {
    key.contains('.')
        && key.split('.').all(|segment| {
            segment.starts_with(|first: char| first.is_ascii_lowercase())
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        })
}
