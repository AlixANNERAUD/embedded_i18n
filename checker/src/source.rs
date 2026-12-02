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

pub fn scan(path: &Path, reporter: &mut Reporter<'_>, macro_roots: &[String]) -> Source {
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
        macro_roots,
        local_t_macro: false,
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
    macro_roots: &'a [String],
    local_t_macro: bool,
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
                Ok(file) => {
                    self.local_t_macro = file.items.iter().any(is_local_t_macro);
                    self.visit_file(&file);
                }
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
        let literal_first = matches!(
            tokens.clone().into_iter().next(),
            Some(TokenTree::Literal(_))
        );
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
                // A literal that is not a string can never become a key; only an
                // expression key is dynamic.
                let (code, severity) = if error.to_string() == EXPECTED_KEY && !literal_first {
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
        let trees: Vec<_> = tokens.into_iter().collect();
        let mut index = 0;
        while index < trees.len() {
            if let TokenTree::Ident(name) = &trees[index] {
                let bang = matches!(
                    trees.get(index + 1),
                    Some(TokenTree::Punct(bang)) if bang.as_char() == '!'
                );
                let group = trees.get(index + 2).filter(|tree| {
                    matches!(tree, TokenTree::Group(group) if group.delimiter() != Delimiter::None)
                });
                if name == "t" && self.allowed_path(&trees, index) && bang {
                    if let Some(TokenTree::Group(group)) = group {
                        self.translation(group.stream(), Location::span(self.file, name.span()));
                        self.nested_macros(group.stream());
                        index += 3;
                        continue;
                    }
                }
            }
            if let TokenTree::Group(group) = &trees[index] {
                self.nested_macros(group.stream());
            }
            index += 1;
        }
    }

    fn allowed_path(&self, trees: &[TokenTree], index: usize) -> bool {
        let Some(previous) = index.checked_sub(1).and_then(|index| trees.get(index)) else {
            return !self.local_t_macro;
        };
        if !matches!(previous, TokenTree::Punct(punct) if punct.as_char() == ':') {
            return !self.local_t_macro;
        }
        let mut first = index;
        while first >= 2
            && matches!(trees.get(first - 1), Some(TokenTree::Punct(punct)) if punct.as_char() == ':')
            && matches!(trees.get(first - 2), Some(TokenTree::Punct(punct)) if punct.as_char() == ':')
        {
            first -= 2;
        }
        first.checked_sub(1).and_then(|index| trees.get(index)).is_some_and(
            |tree| matches!(tree, TokenTree::Ident(root) if self.macro_roots.iter().any(|name| name == &root.to_string())),
        )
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
        } else if name.ident == "t" && self.allowed_macro_path(&node.path.segments) {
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
                macro_roots: self.macro_roots,
                local_t_macro: false,
            }
            .file();
        }
    }
}

fn is_local_t_macro(item: &syn::Item) -> bool {
    matches!(item, syn::Item::Macro(item) if item.mac.path.is_ident("macro_rules") && item.ident.as_ref().is_some_and(|name| name == "t"))
}

impl Scanner<'_, '_> {
    fn allowed_macro_path(
        &self,
        path: &syn::punctuated::Punctuated<syn::PathSegment, syn::Token![::]>,
    ) -> bool {
        if path.len() == 1 {
            return !self.local_t_macro;
        }
        path.first().is_some_and(|root| {
            self.macro_roots
                .iter()
                .any(|name| name == &root.ident.to_string())
        })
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
