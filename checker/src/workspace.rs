use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use embedded_i18n_catalog::config::{Config, Environment};
use serde::Deserialize;

use crate::{Diagnostic, Location, Options, Reporter, Severity, catalogs, source};

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: Vec<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    manifest_path: PathBuf,
    dependencies: Vec<Dependency>,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Dependency {
    name: String,
    rename: Option<String>,
}

#[derive(Deserialize)]
struct Target {
    src_path: PathBuf,
}

pub fn check(options: &Options, diagnostics: &mut Vec<Diagnostic>) -> Result<(), String> {
    let mut cargo = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    cargo.args([
        "metadata",
        "--no-deps",
        "--format-version",
        "1",
        "--offline",
    ]);
    if let Some(path) = &options.manifest {
        cargo.arg("--manifest-path").arg(path);
    }
    let output = cargo.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let metadata: Metadata =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    for package in metadata.packages {
        if metadata.workspace_members.contains(&package.id)
            && (package.name == "embedded-i18n"
                || package
                    .dependencies
                    .iter()
                    .any(|dependency| dependency.name == "embedded-i18n"))
        {
            let mut macro_roots = vec![package.name.replace('-', "_")];
            for dependency in &package.dependencies {
                if dependency.name == "embedded-i18n" {
                    macro_roots.push(
                        dependency
                            .rename
                            .as_deref()
                            .unwrap_or(&dependency.name)
                            .replace('-', "_"),
                    );
                }
            }
            check_package(package, &macro_roots, options, diagnostics);
        }
    }
    Ok(())
}

#[derive(Default)]
struct Directory {
    configurations: Vec<Config>,
    calls: Vec<source::CallSite>,
}

fn check_package(
    package: Package,
    macro_roots: &[String],
    options: &Options,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut reporter = Reporter {
        package: &package.name,
        diagnostics,
    };
    let manifest = &package.manifest_path;
    let Some(directory) = manifest.parent() else {
        return;
    };
    let unused_allow_list = match Config::unused_allow_list(directory) {
        Ok(keys) => keys,
        Err(error) => {
            reporter.report(
                "configuration",
                Severity::Error,
                Location::file(manifest),
                error.to_string(),
            );
            return;
        }
    };

    let mut catalogs_by_directory = BTreeMap::<PathBuf, Directory>::new();
    for target in package.targets {
        let scanned = source::scan(&target.src_path, &mut reporter, macro_roots);
        let mut configurations = scanned.configurations;
        if configurations.is_empty() {
            if scanned.calls.is_empty() {
                continue;
            }
            configurations.push((Default::default(), Location::file(manifest)));
        }
        for (tokens, location) in configurations {
            match Config::from_i18n_args(tokens, directory, &Environment::default()) {
                Ok(configuration) => {
                    let path = configuration
                        .path
                        .canonicalize()
                        .unwrap_or_else(|_| configuration.path.clone());
                    let group = catalogs_by_directory.entry(path).or_default();
                    if !group.configurations.contains(&configuration) {
                        group.configurations.push(configuration);
                    }
                    group.calls.extend(scanned.calls.iter().cloned());
                }
                Err(error) => {
                    reporter.report(
                        "configuration",
                        Severity::Error,
                        location,
                        error.to_string(),
                    );
                }
            }
        }
    }
    for (path, group) in catalogs_by_directory {
        catalogs::check(
            &path,
            &group.configurations,
            &group.calls,
            &unused_allow_list,
            options.fix,
            &mut reporter,
        );
    }
}
