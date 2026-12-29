use std::collections::{BTreeSet, HashSet};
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

/// The macros of a target. A path can only be judged when the whole target is
/// read, because `i18n!` can follow the module that uses it.
#[derive(Default)]
struct Macros {
    configurations: Vec<(TokenStream, Location)>,
    /// The `t!` invocations.
    invocations: Vec<Invocation>,
    /// The paths before the `i18n!` calls, `None` for a bare call.
    i18n_paths: Vec<Option<String>>,
}

struct Invocation {
    path: Option<String>,
    tokens: TokenStream,
    location: Location,
}

pub fn scan(path: &Path, reporter: &mut Reporter<'_>, macro_roots: &[String]) -> Source {
    let mut macros = Macros::default();
    let mut visited = HashSet::new();
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    Scanner {
        macros: &mut macros,
        reporter,
        visited: &mut visited,
        file: path,
        directory: directory.to_owned(),
        path_directory: directory.to_owned(),
        local_t_macro: false,
    }
    .file();

    let in_library = |path: &str| {
        let root = path.split("::").next();
        macro_roots.iter().any(|name| Some(name.as_str()) == root)
    };
    // A crate calls the `i18n!` of this library once. A target that calls it
    // bare or by a name of the library thus has no other path to it, such as a
    // re-export, and another `i18n!` belongs to another library.
    let direct = macros
        .i18n_paths
        .iter()
        .any(|path| path.as_deref().is_none_or(in_library));
    let reexports: BTreeSet<_> = macros
        .i18n_paths
        .into_iter()
        .filter(|_| !direct)
        .flatten()
        .collect();
    let calls = macros
        .invocations
        .into_iter()
        .filter(|invocation| {
            invocation
                .path
                .as_ref()
                .is_none_or(|path| in_library(path) || reexports.contains(path))
        })
        .filter_map(|invocation| call(invocation, reporter))
        .collect();
    Source {
        configurations: macros.configurations,
        calls,
    }
}

fn call(invocation: Invocation, reporter: &mut Reporter<'_>) -> Option<CallSite> {
    let Invocation {
        tokens, location, ..
    } = invocation;
    let literal_first = matches!(
        tokens.clone().into_iter().next(),
        Some(TokenTree::Literal(_))
    );
    let (error, code, severity) = match syn::parse2::<Call>(tokens) {
        Ok(call) => match call.key.value() {
            Ok(key) => {
                return Some(CallSite {
                    location,
                    key,
                    call: Rc::new(call),
                });
            }
            Err(error) => (error, "invalid-call", Severity::Error),
        },
        // A literal that is not a string can never become a key; only an
        // expression key is dynamic.
        Err(error) if error.to_string() == EXPECTED_KEY && !literal_first => {
            (error, "dynamic-key", Severity::Warning)
        }
        Err(error) => (error, "invalid-call", Severity::Error),
    };
    reporter.report(
        code,
        severity,
        Location::span(&location.path, error.span()),
        error.to_string(),
    );
    None
}

struct Scanner<'a, 'b> {
    macros: &'a mut Macros,
    reporter: &'a mut Reporter<'b>,
    visited: &'a mut HashSet<PathBuf>,
    file: &'a Path,
    directory: PathBuf,
    path_directory: PathBuf,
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

    fn record(&mut self, path: Option<String>, tokens: TokenStream, location: Location) {
        if path.is_none() && self.local_t_macro {
            return;
        }
        self.macros.invocations.push(Invocation {
            path,
            tokens,
            location,
        });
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
                if name == "t" && bang {
                    if let Some(TokenTree::Group(group)) = group {
                        let location = Location::span(self.file, name.span());
                        self.record(path_before(&trees, index), group.stream(), location);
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
}

/// The path before the identifier at `index`, such as `a::b` in `a::b::t`.
fn path_before(trees: &[TokenTree], index: usize) -> Option<String> {
    let colon =
        |index: usize| matches!(&trees[index], TokenTree::Punct(punct) if punct.as_char() == ':');
    let mut segments = Vec::new();
    let mut end = index;
    while end >= 3 && colon(end - 1) && colon(end - 2) {
        let TokenTree::Ident(segment) = &trees[end - 3] else {
            break;
        };
        segments.push(segment.to_string());
        end -= 3;
    }
    segments.reverse();
    (!segments.is_empty()).then(|| segments.join("::"))
}

impl<'syntax> Visit<'syntax> for Scanner<'_, '_> {
    fn visit_macro(&mut self, node: &'syntax Macro) {
        let Some(name) = node.path.segments.last() else {
            return;
        };
        let location = Location::span(self.file, node.path.span());
        let segments = node.path.segments.iter().rev().skip(1).rev();
        let path: Vec<_> = segments.map(|segment| segment.ident.to_string()).collect();
        let path = (!path.is_empty()).then(|| path.join("::"));
        if name.ident == "i18n" {
            self.macros.i18n_paths.push(path);
            self.macros
                .configurations
                .push((node.tokens.clone(), location));
        } else if name.ident == "t" {
            self.record(path, node.tokens.clone(), location);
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
                macros: self.macros,
                reporter: self.reporter,
                visited: self.visited,
                file: &path,
                directory,
                path_directory: parent.to_owned(),
                local_t_macro: false,
            }
            .file();
        }
    }
}

fn is_local_t_macro(item: &syn::Item) -> bool {
    matches!(item, syn::Item::Macro(item) if item.mac.path.is_ident("macro_rules") && item.ident.as_ref().is_some_and(|name| name == "t"))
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
