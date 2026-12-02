# How the checker complements the build

A build validates the translations that macro expansion uses for the selected targets, features and locales. It checks the calls after Rust applies conditional compilation and expands macros. It also type-checks the argument expressions.

The checker parses catalog files and scans source code without compiling the project. It checks locale coverage, extra keys, unused keys and variant consistency across all catalog files. This finds catalog problems before you add a locale to a build. Both the checker and the macros use the same catalog, call, configuration, placeholder and plural rule parsers. The checker runs on the host as a separate executable.

The source scan follows Cargo targets, ordinary module declarations and literal `#[path]` attributes. It reads conditional branches present in source. It cannot evaluate `cfg` or `cfg_attr`, expand macros, or discover generated files and `include!` output. It looks for the names `t!` and `i18n!` without resolving imports. Calls renamed through an import can be missed, and unrelated macros with the same names can be reported.

The checker uses scanned calls to recognize structured plural and select groups. Without a matching call, a dotted catalog key can be an ordinary key or a variant. Gettext files encode plural messages explicitly. If a target has several `i18n!` configurations, the checker considers the target's calls for each configuration because the scan cannot resolve macro scope.

Keep the checker and the build in your CI job. Each checks information available at a different stage.
