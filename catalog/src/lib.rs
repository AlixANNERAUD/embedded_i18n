//! Shared parsers for the translation macros and the catalog checker.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

pub mod call;
pub mod config;
#[cfg(feature = "backend-fluent")]
mod fluent;
#[cfg(feature = "backend-json")]
mod json;
pub mod locale;
pub mod locale_id;
#[cfg(feature = "backend-mo")]
mod mo;
pub mod placeholder;
#[cfg_attr(
    not(any(feature = "backend-po", feature = "backend-mo")),
    allow(dead_code)
)]
pub mod plural;
#[cfg(feature = "backend-po")]
mod po;
#[cfg(feature = "backend-toml")]
mod toml;
#[cfg(any(
    feature = "backend-json",
    feature = "backend-yaml",
    feature = "backend-toml"
))]
mod tree;
#[cfg(feature = "backend-yaml")]
mod yaml;

pub const CONTEXT_SEPARATOR: char = '\u{4}';

#[derive(Default)]
pub struct Translations {
    pub messages: HashMap<String, String>,
    pub plurals: HashMap<String, Vec<String>>,
    pub plural_count: Option<Result<usize, String>>,
    pub plural_rule: Option<plural::Expression>,
}

impl Translations {
    pub fn map_values(&mut self, transform: impl Fn(&str) -> String) {
        for value in self.messages.values_mut() {
            *value = transform(value);
        }
        for forms in self.plurals.values_mut() {
            for form in forms {
                *form = transform(form);
            }
        }
    }
}

impl From<HashMap<String, String>> for Translations {
    fn from(messages: HashMap<String, String>) -> Self {
        Translations {
            messages,
            ..Translations::default()
        }
    }
}

type Loader = fn(&Path) -> Result<Translations, String>;

const BACKENDS: &[(&[&str], Loader)] = &[
    #[cfg(feature = "backend-json")]
    (json::EXTENSIONS, |path| {
        json::load(path).map(Translations::from)
    }),
    #[cfg(feature = "backend-yaml")]
    (yaml::EXTENSIONS, |path| {
        yaml::load(path).map(Translations::from)
    }),
    #[cfg(feature = "backend-toml")]
    (toml::EXTENSIONS, |path| {
        toml::load(path).map(Translations::from)
    }),
    #[cfg(feature = "backend-po")]
    (po::EXTENSIONS, po::load),
    #[cfg(feature = "backend-mo")]
    (mo::EXTENSIONS, mo::load),
    #[cfg(feature = "backend-fluent")]
    (fluent::EXTENSIONS, |path| {
        fluent::load(path).map(Translations::from)
    }),
];

/// Enabled catalog extensions, in compiler lookup order.
pub fn extensions() -> impl Iterator<Item = &'static str> {
    BACKENDS
        .iter()
        .flat_map(|(extensions, _)| extensions.iter().copied())
}

/// Parse structured catalog text without opening a file.
pub fn parse_structured(extension: &str, text: &str) -> Result<HashMap<String, String>, String> {
    match (extension, text) {
        #[cfg(feature = "backend-json")]
        ("json", text) => json::parse(text),
        #[cfg(feature = "backend-yaml")]
        ("yaml" | "yml", text) => yaml::parse(text),
        #[cfg(feature = "backend-toml")]
        ("toml", text) => toml::parse(text),
        _ => Err(format!(
            "unsupported structured catalog extension: {extension}"
        )),
    }
}

/// Whether a file extension identifies an enabled catalog backend.
pub fn supports(extension: &str) -> bool {
    BACKENDS
        .iter()
        .any(|(extensions, _)| extensions.contains(&extension))
}

/// Parse a catalog with the backend selected by its extension.
pub fn load_file(path: &Path) -> Result<Translations, String> {
    let extension = path.extension().and_then(|extension| extension.to_str());
    for (extensions, load) in BACKENDS {
        if extension.is_some_and(|extension| extensions.contains(&extension)) {
            return load(path);
        }
    }
    Err(format!("unsupported catalog extension: {}", path.display()))
}

pub fn load_locale(path: &Path, locale: &str) -> Result<Option<(PathBuf, Translations)>, String> {
    for stem in locale::file_stems(locale) {
        for (extensions, load) in BACKENDS {
            for extension in *extensions {
                let file = path.join(format!("{}.{}", stem, extension));
                if file.is_file() {
                    return load(&file)
                        .map(|entries| Some((file.clone(), entries)))
                        .map_err(|e| format!("{}: {}", file.display(), e));
                }
            }
        }
    }

    Ok(None)
}
