# Catalog checker

The `embedded-i18n-cli` package builds the `cargo-i18n` executable. It requires Rust 1.85 or later.

```text
cargo i18n check [--manifest-path PATH] [--format human|json] [--fix] [--enable CODE] [--deny warnings|CODE]
```

| Option | Effect |
| --- | --- |
| `--manifest-path PATH` | Select a Cargo manifest. By default, Cargo finds the manifest from the current directory. |
| `--format human\|json` | Write one line per diagnostic by default, or write a JSON array to standard output. |
| `--fix` | Rewrite valid JSON, YAML and TOML catalogs with sorted keys, nested objects where possible, and a final newline. |
| `--enable CODE` | Run an [optional check](#optional-checks). Repeat the option to select several checks. |
| `--deny warnings\|CODE` | Return exit code 1 when any warning, or a selected diagnostic code, is reported. Repeat the option to select several codes. |
| `--help` | Print usage. |

The checker uses Cargo target information to find the Rust source files for workspace members that depend on `embedded-i18n`. It reads `i18n!` arguments and the [package configuration](configuration.md). It scans all supported catalog files in each configured directory, including locales outside `available-locales`. It ignores the environment overrides that select locales for individual builds.

The source scan follows these `t!` calls:

- a bare `t!`, except in a file that defines a local `macro_rules! t`;
- a path whose first segment is the package name or a renamed `embedded-i18n` dependency;
- a path that the same target writes before `i18n!`, if the target calls `i18n!` neither bare nor by a name of the library. A crate that uses a re-export, such as `library::text::i18n!` and `library::text::t!`, thus needs no configuration.

It skips other paths, which can belong to another library. It cannot resolve conditional compilation or macro-generated source, so those calls can produce warnings or remain unchecked.

The source locale supplies the reference keys and placeholders. The checker uses the first catalog it finds in the default locale's lookup chain, including configured fallbacks. For this lookup, it enables all catalog formats.

| Diagnostic code | Severity | Condition |
| --- | --- | --- |
| `missing-source-key` | Error | The source locale lacks a message required by a call. |
| `missing-key`, `missing-catalog` | Error in strict mode, warning otherwise | A locale lacks a source key, or a configured locale has no catalog. |
| `extra-key` | Error | A locale contains a key absent from the source catalog. |
| `unused-key` | Warning | No scanned call uses the key and the key is outside `unused-allow-list`. |
| `placeholders` | Error | Placeholder names differ from the source, or a formatted call lacks a required argument or uses an invalid template. |
| `plural-forms` | Error | A call with a count uses missing or unsupported plural categories, or a gettext message has an invalid form count. |
| `variants` | Error | A select message lacks `other`, variants differ from the source, or multiple entries match the same key. |
| `dynamic-key` | Warning | The checker cannot extract a string or C string key from a call. |
| `noncanonical` | Warning | A structured catalog uses a different layout. |
| `catalog-format`, `source-format`, `configuration`, `source-catalog`, `invalid-call` | Error | The checker cannot read or validate the input. |
| `workspace` | Error | Cargo could not provide workspace information. |

Plural checks use the same required categories, optional categories and explicit `zero` form as the macros. The checker compares named placeholders within matching select variants. It compares each plural form with the `other` form of the source locale, including the forms of the source locale itself. A form can leave out or add `{count}`, because the wording can state the number. It must use each other placeholder. A `zero` form, such as "No files", can leave out each placeholder, but cannot use one that the source `other` form does not have. Gettext form indices can have different meanings in different locales. The checker compares their placeholder names as a group, without `count`, and checks the number of forms against `nplurals`. When the header is absent, it expects two forms.

Set `unused-allow-list` to an array of exact keys in `[package.metadata.i18n]`. The list suppresses unused warnings only. Use `context.key` for context entries and the message key for recognized plural or select groups.

The rewrite reparses each output file before replacing the original. It preserves message keys and values. It discards comments and formatting. PO, MO and Fluent files keep their original layout.

## Optional checks

The checker runs these checks only with `--enable`. Each one reports a warning. Add `--deny warnings` to make it fail.

| Code | Condition |
| --- | --- |
| `french-typography` | A text of a `fr` or `fr-FR` catalog breaks a French typography rule: U+00A0 before `: ; ! ?` and inside `« »`, the apostrophe `’`, and no `"`. U+202F is not accepted, because many embedded fonts have no glyph for it. A placeholder, a backtick code span and a URL count as one word. |
| `key-style` | A key is not dotted lowercase snake_case, such as `menu.open_file`: two segments or more, each `[a-z][a-z0-9_]*`. Or a key is both a message and a group, such as `menu.open` with `menu.open.title`. |

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | The check completed with zero errors. Warnings can be present. |
| `1` | At least one check reported an error, or a warning matched `--deny`. |
| `2` | Invalid command-line arguments or a failure to read workspace information. |

## JSON output

Each array element has `severity` (`error` or `warning`), `code`, `package`, `path`, `line`, `column`, `locale`, `key` and `message`. The workspace error uses an empty package name. Line and column are one-based integers where the source position is known. Missing line, column, locale and key values are `null`. Invalid command-line arguments produce usage text on standard error.
