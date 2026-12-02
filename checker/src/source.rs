use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use embedded_i18n_catalog::call::{Call, EXPECTED_KEY};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Expr, ItemMod, Lit, Macro, Meta};

use crate::{Location, Reporter, Severity};

#[derive(Clone)]
pub struct CallSite {
    pub call: Rc<Call>,
    pub key: String,
    pub location: Location,
}

#[derive(Default)]
pub struct Source {
    pub configurations: Vec<(TokenStream, Location)>,
    pub calls: Vec<CallSite>,
}

pub fn scan(path: &Path, reporter: &mut Reporter<'_>) -> Source {
    let mut source = Source::default();
    let mut visited = HashSet::new();
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    Scanner {
        source: &mut source,
        reporter,
        visited: &mut visited,
        file: path,
        directory: directory.to_owned(),
        path_directory: directory.to_owned(),
    }
    .file();
    source
}

struct Scanner<'a, 'b> {
    source: &'a mut Source,
    reporter: &'a mut Reporter<'b>,
    visited: &'a mut HashSet<PathBuf>,
    file: &'a Path,
    directory: PathBuf,
    path_directory: PathBuf,
}

impl Scanner<'_, '_> {
    fn file(&mut self) {
        let identity = self
            .file
            .canonicalize()
            .unwrap_or_else(|_| self.file.to_owned());
        if !self.visited.insert(identity) {
            return;
        }
        match std::fs::read_to_string(self.file) {
            Ok(text) => match syn::parse_file(&text) {
                Ok(file) => self.visit_file(&file),
                Err(error) => {
                    self.reporter.report(
                        "source-format",
                        Severity::Error,
                        Location::span(self.file, error.span()),
                        error.to_string(),
                    );
                }
            },
            Err(error) => {
                self.reporter.report(
                    "source-format",
                    Severity::Error,
                    Location::file(self.file),
                    error.to_string(),
                );
            }
        }
    }

    fn translation(&mut self, tokens: TokenStream, location: Location) {
        match syn::parse2::<Call>(tokens) {
            Ok(call) => match call.key.value() {
                Ok(key) => self.source.calls.push(CallSite {
                    location,
                    key,
                    call: Rc::new(call),
                }),
                Err(error) => {
                    self.reporter.report(
                        "invalid-call",
                        Severity::Error,
                        Location::span(self.file, error.span()),
                        error.to_string(),
                    );
                }
            },
            Err(error) => {
                let (code, severity) = if error.to_string() == EXPECTED_KEY {
                    ("dynamic-key", Severity::Warning)
                } else {
                    ("invalid-call", Severity::Error)
                };
                self.reporter.report(
                    code,
                    severity,
                    Location::span(self.file, error.span()),
                    error.to_string(),
                );
            }
        }
    }

    // The Rust syntax tree treats the contents of other macros as opaque tokens.
    fn nested_macros(&mut self, tokens: TokenStream) {
        let mut trees = tokens.into_iter().peekable();
        while let Some(tree) = trees.next() {
            match tree {
                TokenTree::Ident(name) if name == "t" => {
                    let mut probe = trees.clone();
                    if !matches!(probe.next(), Some(TokenTree::Punct(bang)) if bang.as_char() == '!')
                    {
                        continue;
                    }
                    if let Some(TokenTree::Group(group)) = probe.next().filter(|tree| {
                        matches!(tree, TokenTree::Group(group) if group.delimiter() != Delimiter::None)
                    }) {
                        trees = probe;
                        self.translation(group.stream(), Location::span(self.file, name.span()));
                        self.nested_macros(group.stream());
                    }
                }
                TokenTree::Group(group) => self.nested_macros(group.stream()),
                _ => {}
            }
        }
    }
}

impl<'syntax> Visit<'syntax> for Scanner<'_, '_> {
    fn visit_macro(&mut self, node: &'syntax Macro) {
        let Some(name) = node.path.segments.last() else {
            return;
        };
        let location = Location::span(self.file, node.path.span());
        if name.ident == "i18n" {
            self.source
                .configurations
                .push((node.tokens.clone(), location));
        } else if name.ident == "t" {
            self.translation(node.tokens.clone(), location);
        }
        self.nested_macros(node.tokens.clone());
    }

    fn visit_item_mod(&mut self, module: &'syntax ItemMod) {
        let explicit = path_attribute(&module.attrs);
        let name = module.ident.to_string();
        let name = name.strip_prefix("r#").unwrap_or(&name);
        if module.content.is_some() {
            let directory = explicit.as_ref().map_or_else(
                || self.directory.join(name),
                |path| self.path_directory.join(path),
            );
            let original_directory = std::mem::replace(&mut self.directory, directory.clone());
            let original_path_directory = std::mem::replace(&mut self.path_directory, directory);
            visit::visit_item_mod(self, module);
            self.directory = original_directory;
            self.path_directory = original_path_directory;
            return;
        }

        let paths = explicit.as_ref().map_or_else(
            || {
                vec![
                    self.directory.join(format!("{name}.rs")),
                    self.directory.join(name).join("mod.rs"),
                ]
            },
            |path| vec![self.path_directory.join(path)],
        );
        for path in paths.into_iter().filter(|path| path.is_file()) {
            let parent = path.parent().expect("module file has a parent");
            let directory = if path.ends_with("mod.rs") || explicit.is_some() {
                parent.to_owned()
            } else {
                parent.join(name)
            };
            Scanner {
                source: self.source,
                reporter: self.reporter,
                visited: self.visited,
                file: &path,
                directory,
                path_directory: parent.to_owned(),
            }
            .file();
        }
    }
}

fn path_attribute(attributes: &[Attribute]) -> Option<PathBuf> {
    attributes
        .iter()
        .find_map(|attribute| match &attribute.meta {
            Meta::NameValue(value) if value.path.is_ident("path") => match &value.value {
                Expr::Lit(expression) => match &expression.lit {
                    Lit::Str(path) => Some(PathBuf::from(path.value())),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        })
}
