use std::collections::{BTreeMap, BTreeSet};

use embedded_i18n_catalog::{
    CONTEXT_SEPARATOR, placeholder,
    plural::{self, Category},
};

use crate::{Reporter, Severity, catalogs::Catalog, source::CallSite};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Plural,
    Select,
}

#[derive(Default)]
pub struct Shapes {
    kinds: BTreeMap<String, Kind>,
    used: BTreeSet<String>,
    formatted: BTreeSet<String>,
    allowed: BTreeSet<String>,
}

#[derive(Default)]
pub struct Message<'a> {
    text: Option<&'a str>,
    variants: BTreeMap<&'a str, &'a str>,
    indexed: Option<&'a [String]>,
}

pub type Messages<'a> = BTreeMap<String, Message<'a>>;
type Names = BTreeSet<String>;

impl Shapes {
    pub fn collect<'a>(
        calls: &[CallSite],
        allow_list: &[String],
        catalogs: impl Iterator<Item = &'a Catalog> + Clone,
    ) -> Self {
        let mut shapes = Self {
            allowed: allow_list.iter().cloned().collect(),
            ..Self::default()
        };
        let plural_keys: BTreeSet<_> = catalogs
            .clone()
            .flat_map(|catalog| {
                catalog
                    .translations
                    .plurals
                    .keys()
                    .map(|key| logical_key(key))
            })
            .collect();

        for site in calls {
            let key = call_key(site);
            let kind = if site.call.select.is_some() {
                Kind::Select
            } else if site.call.count.is_some()
                && (plural_keys.contains(&key)
                    || catalogs.clone().any(|catalog| {
                        let prefix = format!("{key}.");
                        catalog.translations.messages.keys().any(|candidate| {
                            logical_key(candidate)
                                .strip_prefix(&prefix)
                                .is_some_and(is_category)
                        })
                    }))
            {
                Kind::Plural
            } else {
                Kind::Plain
            };
            let entry = shapes.kinds.entry(key.clone()).or_insert(kind);
            if *entry == Kind::Plain || kind == Kind::Select {
                *entry = kind;
            }
            if !site.call.returns_str() {
                shapes.formatted.insert(key.clone());
            }
            shapes.used.insert(key);
        }
        shapes
    }

    pub fn analyze<'a>(&self, catalog: &'a Catalog, reporter: &mut Reporter<'_>) -> Messages<'a> {
        let mut messages = Messages::new();
        if let Some(Err(error)) = &catalog.translations.plural_count {
            catalog.report(
                reporter,
                "plural-forms",
                Severity::Error,
                None,
                error.clone(),
            );
        }
        for (raw, forms) in &catalog.translations.plurals {
            let key = logical_key(raw);
            let count = match catalog.translations.plural_count {
                Some(Ok(count)) => Some(count),
                None => Some(2),
                Some(Err(_)) => None,
            };
            if let Some(count) = count.filter(|count| *count != forms.len()) {
                catalog.report(
                    reporter,
                    "plural-forms",
                    Severity::Error,
                    Some(&key),
                    format!(
                        "{key:?} has {} gettext forms, expected {count}",
                        forms.len()
                    ),
                );
            }
            messages.entry(key).or_default().indexed = Some(forms);
        }

        let mut entries: Vec<_> = catalog.translations.messages.iter().collect();
        entries.sort_by_key(|(key, _)| *key);
        for (raw, text) in entries {
            let key = logical_key(raw);
            if let (Some((parent, _)), Some((_, variant))) =
                (key.rsplit_once('.'), raw.rsplit_once('.'))
            {
                let kind = self.kinds.get(parent);
                if kind == Some(&Kind::Select)
                    || (kind == Some(&Kind::Plural) && is_category(variant))
                {
                    if text.is_empty() || variant.is_empty() {
                        continue;
                    }
                    let previous = messages
                        .entry(parent.to_owned())
                        .or_default()
                        .variants
                        .insert(variant, text);
                    if previous.is_some() {
                        duplicate(catalog, &key, reporter);
                    }
                    continue;
                }
            }
            if messages
                .entry(key.clone())
                .or_default()
                .text
                .replace(text)
                .is_some()
            {
                duplicate(catalog, &key, reporter);
            }
        }

        for (key, message) in &messages {
            if !self.used.contains(key) && !self.allowed.contains(key) {
                catalog.report(
                    reporter,
                    "unused-key",
                    Severity::Warning,
                    Some(key),
                    format!("{key:?} has no translation call"),
                );
            }
            let kind = self.kinds.get(key);
            match kind {
                Some(Kind::Select) if !message.variants.contains_key("other") => {
                    catalog.report(
                        reporter,
                        "variants",
                        Severity::Error,
                        Some(key),
                        format!("select message {key:?} needs an \"other\" variant"),
                    );
                }
                Some(Kind::Plural) if message.indexed.is_none() => {
                    check_categories(catalog, key, message, reporter);
                }
                _ => {}
            }
            if self.formatted.contains(key) {
                for text in message.texts() {
                    if let Err(error) = placeholder::template(text) {
                        catalog.report(
                            reporter,
                            "placeholders",
                            Severity::Error,
                            Some(key),
                            format!("invalid template for {key:?}: {error}"),
                        );
                    }
                }
            }
        }
        messages
    }

    pub fn check_calls(
        &self,
        calls: &[CallSite],
        source: &Catalog,
        reference: &Messages<'_>,
        reporter: &mut Reporter<'_>,
    ) {
        for site in calls {
            let key = call_key(site);
            let kind = self.call_kind(site, &key);
            if !reference.get(&key).is_some_and(|message| message.has(kind)) {
                let diagnostic = reporter.report(
                    "missing-source-key",
                    Severity::Error,
                    site.location.clone(),
                    format!(
                        "{} is missing in source locale {:?}",
                        site.call.describe(&site.key),
                        source.locale
                    ),
                );
                diagnostic.locale = Some(source.locale.clone());
                diagnostic.key = Some(key);
            }
        }
    }

    pub fn check_arguments(
        &self,
        calls: &[CallSite],
        catalog: &Catalog,
        messages: &Messages<'_>,
        reporter: &mut Reporter<'_>,
    ) {
        for site in calls.iter().filter(|site| !site.call.returns_str()) {
            let key = call_key(site);
            let Some(message) = messages.get(&key) else {
                continue;
            };
            let mut arguments: Vec<_> = site
                .call
                .arguments
                .iter()
                .map(|argument| argument.name.as_str())
                .collect();
            if site.call.count.is_some() {
                arguments.push("count");
            }
            for text in message.values_for(self.call_kind(site, &key)) {
                let Ok(template) = placeholder::template(text) else {
                    continue;
                };
                if let Err(error) = placeholder::check(&template, &arguments, &key, &catalog.locale)
                {
                    let diagnostic = reporter.report(
                        "placeholders",
                        Severity::Error,
                        site.location.clone(),
                        error,
                    );
                    diagnostic.locale = Some(catalog.locale.clone());
                    diagnostic.key = Some(key.clone());
                }
            }
        }
    }

    /// Checks each form of a plural message against the `other` form of the
    /// source locale. A form can leave out or add `count`, because the wording
    /// can state the number. A `zero` form can leave out each name.
    pub fn check_forms(
        &self,
        reference: &Messages<'_>,
        catalog: &Catalog,
        current: &Messages<'_>,
        reporter: &mut Reporter<'_>,
    ) {
        for (key, message) in current {
            if self.kinds.get(key) != Some(&Kind::Plural) {
                continue;
            }
            let Some(other) = reference
                .get(key)
                .and_then(|source| source.variants.get("other"))
            else {
                continue;
            };
            for (variant, text) in &message.variants {
                let mut expected = without_count(names([*other]));
                let actual = without_count(names([*text]));
                // "No files" often says less than the other forms.
                if *variant == "zero" {
                    if let Some((expected, actual)) = expected.as_mut().zip(actual.as_ref()) {
                        expected.retain(|name| actual.contains(name));
                    }
                }
                compare_names(
                    catalog,
                    &format!("{key}.{variant}"),
                    expected,
                    actual,
                    reporter,
                );
            }
        }
    }

    pub fn compare(
        &self,
        source: &Catalog,
        reference: &Messages<'_>,
        catalog: &Catalog,
        current: &Messages<'_>,
        missing: Severity,
        reporter: &mut Reporter<'_>,
    ) {
        for (key, message) in reference {
            if let Some(translation) = current.get(key) {
                compare_message(
                    source,
                    catalog,
                    key,
                    self.kinds.get(key).copied(),
                    message,
                    translation,
                    reporter,
                );
            } else {
                catalog.report(
                    reporter,
                    "missing-key",
                    missing,
                    Some(key),
                    format!(
                        "{key:?} is missing from {:?}, compared with {:?}",
                        catalog.locale, source.locale
                    ),
                );
            }
        }
        for key in current.keys().filter(|key| !reference.contains_key(*key)) {
            catalog.report(
                reporter,
                "extra-key",
                Severity::Error,
                Some(key),
                format!(
                    "{key:?} is present in {:?} but missing from source locale {:?}",
                    catalog.locale, source.locale
                ),
            );
        }
    }

    fn call_kind(&self, site: &CallSite, key: &str) -> Kind {
        if site.call.select.is_some() {
            Kind::Select
        } else if site.call.count.is_some() && self.kinds.get(key) == Some(&Kind::Plural) {
            Kind::Plural
        } else {
            Kind::Plain
        }
    }
}

impl<'a> Message<'a> {
    fn has(&self, kind: Kind) -> bool {
        match kind {
            Kind::Plain => self.text.is_some(),
            Kind::Plural => self.indexed.is_some() || !self.variants.is_empty(),
            Kind::Select => self.variants.contains_key("other"),
        }
    }

    fn values_for(&self, kind: Kind) -> Vec<&'a str> {
        match kind {
            Kind::Plain => self.text.into_iter().collect(),
            Kind::Plural if self.indexed.is_some() => self
                .indexed
                .iter()
                .flat_map(|forms| forms.iter().map(String::as_str))
                .collect(),
            Kind::Plural | Kind::Select => self.variants.values().copied().collect(),
        }
    }

    fn texts(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.text
            .into_iter()
            .chain(self.variants.values().copied())
            .chain(self.indexed.into_iter().flatten().map(String::as_str))
    }
}

fn logical_key(key: &str) -> String {
    key.replace(CONTEXT_SEPARATOR, ".")
}

fn call_key(site: &CallSite) -> String {
    logical_key(&site.call.keys(&site.key)[0])
}

fn is_category(name: &str) -> bool {
    Category::ALL.iter().any(|category| category.name() == name)
}

fn duplicate(catalog: &Catalog, key: &str, reporter: &mut Reporter<'_>) {
    catalog.report(
        reporter,
        "variants",
        Severity::Error,
        Some(key),
        format!("more than one translation matches {key:?}"),
    );
}

fn check_categories(
    catalog: &Catalog,
    key: &str,
    message: &Message<'_>,
    reporter: &mut Reporter<'_>,
) {
    let Some(rules) = plural::rules(&catalog.locale) else {
        catalog.report(
            reporter,
            "plural-forms",
            Severity::Error,
            Some(key),
            format!(
                "no plural rules for {:?}. Use a gettext catalog with a Plural-Forms header",
                catalog.locale
            ),
        );
        return;
    };
    let required: BTreeSet<_> = rules.required().map(Category::name).collect();
    let allowed: BTreeSet<_> = required
        .iter()
        .copied()
        .chain(rules.optional.iter().map(|category| category.name()))
        .chain(["zero"])
        .collect();
    let present: BTreeSet<_> = message.variants.keys().copied().collect();
    let missing: Vec<_> = required.difference(&present).copied().collect();
    let unexpected: Vec<_> = present.difference(&allowed).copied().collect();
    if !missing.is_empty() || !unexpected.is_empty() {
        catalog.report(reporter, "plural-forms", Severity::Error, Some(key),
            format!("{key:?} has missing categories {missing:?} and unexpected categories {unexpected:?}"));
    }
}

fn compare_message(
    source: &Catalog,
    catalog: &Catalog,
    key: &str,
    kind: Option<Kind>,
    reference: &Message<'_>,
    current: &Message<'_>,
    reporter: &mut Reporter<'_>,
) {
    let plural = kind != Some(Kind::Select)
        && (kind == Some(Kind::Plural) || reference.indexed.is_some() || current.indexed.is_some());
    if !plural
        && (reference.text.is_some() != current.text.is_some()
            || reference.variants.keys().ne(current.variants.keys()))
    {
        catalog.report(
            reporter,
            "variants",
            Severity::Error,
            Some(key),
            format!(
                "message shape for {key:?} differs from source locale {:?}",
                source.locale
            ),
        );
    }
    if let Some((expected, actual)) = reference.text.zip(current.text) {
        if reference.indexed.is_none() && current.indexed.is_none() {
            compare_names(catalog, key, names([expected]), names([actual]), reporter);
        }
    }
    if plural {
        // Indexed gettext forms can appear in different orders in different locales.
        let expected = reference.values_for(Kind::Plural);
        let actual = current.values_for(Kind::Plural);
        if expected.is_empty() != actual.is_empty() {
            catalog.report(
                reporter,
                "variants",
                Severity::Error,
                Some(key),
                format!(
                    "plural message shape for {key:?} differs from source locale {:?}",
                    source.locale
                ),
            );
        }
        // `check_forms` compares named forms one by one.
        if reference.indexed.is_some() || current.indexed.is_some() {
            compare_names(
                catalog,
                key,
                without_count(names(expected)),
                without_count(names(actual)),
                reporter,
            );
        }
    } else {
        for (variant, expected) in &reference.variants {
            if let Some(actual) = current.variants.get(variant) {
                compare_names(
                    catalog,
                    &format!("{key}.{variant}"),
                    names([*expected]),
                    names([*actual]),
                    reporter,
                );
            }
        }
    }
}

fn names<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<Names> {
    let mut names = Names::new();
    for text in texts {
        names.extend(placeholder::template(text).ok()?.placeholders);
    }
    Some(names)
}

fn without_count(names: Option<Names>) -> Option<Names> {
    names.map(|mut names| {
        names.remove("count");
        names
    })
}

fn compare_names(
    catalog: &Catalog,
    key: &str,
    expected: Option<Names>,
    actual: Option<Names>,
    reporter: &mut Reporter<'_>,
) {
    if let Some((expected, actual)) = expected
        .zip(actual)
        .filter(|(expected, actual)| expected != actual)
    {
        catalog.report(
            reporter,
            "placeholders",
            Severity::Error,
            Some(key),
            format!("{key:?} uses placeholders {actual:?}, expected {expected:?}"),
        );
    }
}
