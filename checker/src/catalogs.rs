use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use embedded_i18n_catalog::{Translations, config::Config, locale};

use crate::{Location, Options, Reporter, Severity, canonical, messages, source::CallSite, style};

pub struct Catalog {
    pub locale: String,
    pub path: PathBuf,
    pub translations: Translations,
}

impl Catalog {
    pub fn report<'a>(
        &self,
        reporter: &'a mut Reporter<'_>,
        code: &'static str,
        severity: Severity,
        key: Option<&str>,
        text: String,
    ) -> &'a mut crate::Diagnostic {
        let diagnostic = reporter.report(code, severity, Location::file(&self.path), text);
        diagnostic.locale = Some(self.locale.clone());
        diagnostic.key = key.map(str::to_owned);
        diagnostic
    }
}

pub fn check(
    directory: &Path,
    configurations: &[Config],
    calls: &[CallSite],
    unused_allow_list: &[String],
    options: &Options,
    reporter: &mut Reporter<'_>,
) {
    let files = match paths(directory) {
        Ok(files) => files,
        Err(error) => {
            reporter.report(
                "catalog-format",
                Severity::Error,
                Location::file(directory),
                error.to_string(),
            );
            return;
        }
    };
    let mut catalogs = BTreeMap::new();
    for path in files {
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .unwrap_or_default();
        let name = path
            .file_stem()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if locale::normalize(name).is_empty() {
            reporter.report(
                "catalog-format",
                Severity::Error,
                Location::file(&path),
                "catalog file needs a locale name",
            );
            continue;
        }
        match embedded_i18n_catalog::load_file(&path) {
            Ok(translations) => {
                let catalog = Catalog {
                    locale: locale::normalize(name),
                    path: path.clone(),
                    translations,
                };
                if matches!(extension, "json" | "yaml" | "yml" | "toml") {
                    normalize(&catalog, extension, options.fix, reporter);
                }
                style::check(&catalog, options, reporter);
                catalogs.insert(path, catalog);
            }
            Err(error) => {
                reporter
                    .report(
                        "catalog-format",
                        Severity::Error,
                        Location::file(&path),
                        error,
                    )
                    .locale = Some(locale::normalize(name));
            }
        }
    }

    let shapes = messages::Shapes::collect(calls, unused_allow_list, catalogs.values());
    let mut translations = BTreeMap::new();
    for (path, catalog) in &catalogs {
        translations.insert(path.clone(), shapes.analyze(catalog, reporter));
    }

    for configuration in configurations {
        let source = locale::chain(
            &configuration.default_locale,
            &configuration.fallback.join(","),
        )
        .into_iter()
        .filter(|locale| locale != "pseudo")
        .find_map(|locale| preferred(&catalogs, &locale));
        let Some(source) = source else {
            reporter.report(
                "source-catalog",
                Severity::Error,
                Location::file(directory),
                format!(
                    "no source catalog for {:?} or its fallback chain",
                    configuration.default_locale
                ),
            );
            continue;
        };
        let reference = &translations[&source.path];
        shapes.check_calls(calls, source, reference, reporter);
        let severity = if configuration.strict {
            Severity::Error
        } else {
            Severity::Warning
        };
        for catalog in catalogs.values() {
            let current = &translations[&catalog.path];
            if catalog.path != source.path {
                shapes.compare(source, reference, catalog, current, severity, reporter);
            }
            shapes.check_forms(reference, catalog, current, reporter);
            shapes.check_arguments(calls, catalog, current, reporter);
        }

        let configured: BTreeSet<_> = configuration
            .available_locales
            .iter()
            .map(|name| locale::normalize(name))
            .collect();
        for name in configured {
            if name != "pseudo"
                && !locale::chain(&name, "")
                    .iter()
                    .any(|name| preferred(&catalogs, name).is_some())
            {
                let message = format!("no catalog for configured locale {name:?}");
                reporter
                    .report(
                        "missing-catalog",
                        severity,
                        Location::file(directory),
                        message,
                    )
                    .locale = Some(name);
            }
        }
    }
}

fn paths(directory: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(directory)? {
        let path = entry?.path();
        if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(embedded_i18n_catalog::supports)
            && path.is_file()
        {
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn preferred<'a>(catalogs: &'a BTreeMap<PathBuf, Catalog>, name: &str) -> Option<&'a Catalog> {
    for stem in locale::file_stems(name) {
        for extension in embedded_i18n_catalog::extensions() {
            let file = format!("{stem}.{extension}");
            if let Some(catalog) = catalogs.values().find(|catalog| {
                catalog
                    .path
                    .file_name()
                    .is_some_and(|name| name == file.as_str())
            }) {
                return Some(catalog);
            }
        }
    }
    // Still validate files whose spelling the compiler will not pick.
    catalogs.values().find(|catalog| catalog.locale == name)
}

fn normalize(catalog: &Catalog, extension: &str, fix: bool, reporter: &mut Reporter<'_>) {
    let result =
        canonical::render(extension, &catalog.translations.messages).and_then(|canonical| {
            let actual =
                std::fs::read_to_string(&catalog.path).map_err(|error| error.to_string())?;
            if actual == canonical {
                return Ok(());
            }
            let round_trip = embedded_i18n_catalog::parse_structured(extension, &canonical)?;
            if round_trip != catalog.translations.messages {
                return Err("canonical layout would change catalog messages".into());
            }
            if fix {
                canonical::replace(&catalog.path, &canonical).map_err(|error| error.to_string())?;
            } else {
                catalog.report(
                    reporter,
                    "noncanonical",
                    Severity::Warning,
                    None,
                    "catalog layout differs from the canonical layout. Run with --fix".into(),
                );
            }
            Ok(())
        });
    if let Err(error) = result {
        catalog.report(reporter, "catalog-format", Severity::Error, None, error);
    }
}
