use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;

mod canonical;
mod catalogs;
mod french;
mod messages;
mod source;
mod style;
mod workspace;

const USAGE: &str = "Usage: cargo i18n check [--manifest-path PATH] [--format human|json] [--fix] [--enable CODE] [--deny warnings|CODE]";

#[derive(Default)]
struct Options {
    manifest: Option<PathBuf>,
    json: bool,
    fix: bool,
    enable: BTreeSet<String>,
    deny: BTreeSet<String>,
}

impl Options {
    fn parse() -> Result<Option<Self>, String> {
        let mut arguments = std::env::args_os().skip(1).peekable();
        if arguments.peek().is_some_and(|argument| argument == "i18n") {
            arguments.next();
        }
        let command = arguments.next();
        if command
            .as_deref()
            .is_some_and(|argument| argument == "check")
        {
            let mut options = Self::default();
            while let Some(argument) = arguments.next() {
                match argument.to_str() {
                    Some("--help" | "-h") => return Ok(None),
                    Some("--fix") => options.fix = true,
                    Some("--deny") => {
                        let code = arguments
                            .next()
                            .ok_or("--deny requires warnings or a diagnostic code")?
                            .to_string_lossy()
                            .into_owned();
                        if code != "warnings" && code.is_empty() {
                            return Err("--deny requires warnings or a diagnostic code".into());
                        }
                        options.deny.insert(code);
                    }
                    Some("--enable") => {
                        let code = arguments.next();
                        let code = code
                            .as_deref()
                            .and_then(|value| value.to_str())
                            .filter(|code| style::OPTIONAL.contains(code))
                            .ok_or_else(|| {
                                format!("--enable requires one of {}", style::OPTIONAL.join(", "))
                            })?;
                        options.enable.insert(code.to_owned());
                    }
                    Some("--format") => {
                        match arguments.next().as_deref().and_then(|value| value.to_str()) {
                            Some("json") => options.json = true,
                            Some("human") => options.json = false,
                            _ => return Err("--format requires human or json".into()),
                        }
                    }
                    Some("--manifest-path") => {
                        options.manifest = Some(
                            arguments
                                .next()
                                .ok_or("--manifest-path requires a path")?
                                .into(),
                        );
                    }
                    _ => return Err(format!("unknown option {:?}", argument)),
                }
            }
            Ok(Some(options))
        } else if command
            .as_deref()
            .is_some_and(|argument| argument == "--help" || argument == "-h")
        {
            Ok(None)
        } else {
            Err("expected the check command".into())
        }
    }

    fn denies(&self, diagnostic: &Diagnostic) -> bool {
        diagnostic.severity == Severity::Warning
            && (self.deny.contains("warnings") || self.deny.contains(diagnostic.code))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Serialize)]
struct Location {
    path: PathBuf,
    line: Option<usize>,
    column: Option<usize>,
}

impl Location {
    fn file(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            line: None,
            column: None,
        }
    }

    fn span(path: &Path, span: proc_macro2::Span) -> Self {
        let start = span.start();
        Self {
            path: path.to_owned(),
            line: Some(start.line),
            column: Some(start.column + 1),
        }
    }
}

#[derive(Serialize)]
struct Diagnostic {
    severity: Severity,
    code: &'static str,
    package: String,
    #[serde(flatten)]
    location: Location,
    locale: Option<String>,
    key: Option<String>,
    message: String,
}

struct Reporter<'a> {
    package: &'a str,
    diagnostics: &'a mut Vec<Diagnostic>,
}

impl Reporter<'_> {
    fn report(
        &mut self,
        code: &'static str,
        severity: Severity,
        location: Location,
        message: impl Into<String>,
    ) -> &mut Diagnostic {
        self.diagnostics.push(Diagnostic {
            severity,
            code,
            package: self.package.to_owned(),
            location,
            locale: None,
            key: None,
            message: message.into(),
        });
        self.diagnostics
            .last_mut()
            .expect("a diagnostic was inserted")
    }
}

fn main() -> ExitCode {
    let options = match Options::parse() {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("{error}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mut diagnostics = Vec::new();
    if let Err(error) = workspace::check(&options, &mut diagnostics) {
        Reporter {
            package: "",
            diagnostics: &mut diagnostics,
        }
        .report(
            "workspace",
            Severity::Error,
            Location::file(
                options
                    .manifest
                    .as_deref()
                    .unwrap_or_else(|| Path::new("Cargo.toml")),
            ),
            error,
        );
        print_diagnostics(&diagnostics, options.json);
        return ExitCode::from(2);
    }
    diagnostics.sort_by(|left, right| {
        let left_location = &left.location;
        let right_location = &right.location;
        (
            &left.package,
            &left_location.path,
            left_location.line,
            left_location.column,
            left.code,
            &left.locale,
            &left.key,
            &left.message,
        )
            .cmp(&(
                &right.package,
                &right_location.path,
                right_location.line,
                right_location.column,
                right.code,
                &right.locale,
                &right.key,
                &right.message,
            ))
    });
    diagnostics.dedup_by(|left, right| {
        left.package == right.package
            && left.location.path == right.location.path
            && left.location.line == right.location.line
            && left.location.column == right.location.column
            && left.code == right.code
            && left.severity == right.severity
            && left.locale == right.locale
            && left.key == right.key
            && left.message == right.message
    });
    print_diagnostics(&diagnostics, options.json);
    ExitCode::from(u8::from(diagnostics.iter().any(|entry| {
        entry.severity == Severity::Error || options.denies(entry)
    })))
}

fn print_diagnostics(diagnostics: &[Diagnostic], json: bool) {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(diagnostics).expect("serializable diagnostics")
        );
        return;
    }
    for entry in diagnostics {
        let location = &entry.location;
        let position = location
            .line
            .zip(location.column)
            .map_or_else(String::new, |(line, column)| format!(":{line}:{column}"));
        let severity = match entry.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        println!(
            "{}{position}: {severity}[{}]: {}",
            location.path.display(),
            entry.code,
            entry.message
        );
    }
}
