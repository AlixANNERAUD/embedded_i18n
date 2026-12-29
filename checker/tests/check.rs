use std::fs;
use std::path::Path;
use std::process::{Command, Output};

fn write(directory: &Path, path: &str, content: &str) {
    let path = directory.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn fixture(directory: &Path, metadata: &str, source: &str, catalogs: &[(&str, &str)]) {
    write(
        directory,
        "Cargo.toml",
        &format!(
            "[package]\nname = \"example\"\nversion = \"0.0.0\"\n\
             [dependencies]\nlocalization = {{ package = \"embedded-i18n\", version = \"0.2\" }}\n\
             [package.metadata.i18n]\n{metadata}"
        ),
    );
    write(directory, "src/lib.rs", source);
    for (name, content) in catalogs {
        write(directory, &format!("locales/{name}"), content);
    }
}

fn check(directory: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-i18n"))
        .current_dir(directory)
        .env("EMBEDDED_I18N_LOCALE", "de")
        .args(["i18n", "check", "--format", "json"])
        .args(options)
        .output()
        .unwrap()
}

fn check_with_arguments(directory: &Path, options: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-i18n"))
        .current_dir(directory)
        .env("EMBEDDED_I18N_LOCALE", "de")
        .args(options)
        .output()
        .unwrap()
}

fn diagnostics(output: &Output) -> Vec<serde_json::Value> {
    serde_json::from_slice::<Vec<serde_json::Value>>(&output.stdout)
        .unwrap_or_else(|error| panic!("{error}: {output:?}"))
}

fn codes(output: &Output) -> Vec<String> {
    diagnostics(output)
        .iter()
        .map(|entry| entry["code"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn checks_source_coverage_and_reports_locations() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "unused-allow-list = [\"external\"]\n",
        "localization::i18n!(strict = true);\nfn sample() { println!(\"{}\", t!(\"hello\")); t!(KEY); t!(\"missing\"); }\n",
        &[
            (
                "en.json",
                "{\n  \"external\": \"External\",\n  \"hello\": \"Hello\",\n  \"unused\": \"Unused\"\n}\n",
            ),
            (
                "fr.json",
                "{\n  \"external\": \"Externe\",\n  \"extra\": \"En plus\",\n  \"unused\": \"Non utilisé\"\n}\n",
            ),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let diagnostics = diagnostics(&output);
    for (code, severity) in [
        ("missing-source-key", "error"),
        ("missing-key", "error"),
        ("extra-key", "error"),
        ("unused-key", "warning"),
        ("dynamic-key", "warning"),
    ] {
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic["code"] == code)
            .unwrap_or_else(|| panic!("{code}: {diagnostics:?}"));
        assert_eq!(diagnostic["severity"], severity);
        assert!(diagnostic["package"].is_string());
        assert!(diagnostic["path"].is_string());
        assert!(diagnostic["message"].is_string());
        if code == "dynamic-key" {
            assert_eq!(diagnostic["line"], 2);
            assert!(diagnostic["column"].as_u64().unwrap() > 0);
        }
    }
}

#[test]
fn checks_plain_placeholders_and_select_variants() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"greeting\", name = user : {:>10}); t!(context = \"menu\", \"label\", select = mode); }",
        &[
            (
                "en.json",
                r#"{"greeting":"Hello %{name}","menu":{"label":{"short":"Open","other":"Open file"}}}"#,
            ),
            (
                "fr.json",
                r#"{"greeting":"Bonjour {person}","menu":{"label":{"long":"Ouvrir","other":"Ouvrir le fichier"}}}"#,
            ),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let codes = codes(&output);
    assert!(codes.contains(&"placeholders".to_string()));
    assert!(codes.contains(&"variants".to_string()));
}

#[test]
fn validates_each_locales_plural_forms() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"items\", count = number); }",
        &[
            (
                "en.json",
                r#"{"items":{"one":"One","other":"{count} items"}}"#,
            ),
            (
                "ru.json",
                r#"{"items":{"one":"One","other":"{count} items"}}"#,
            ),
            (
                "de.po",
                "msgid \"\"\nmsgstr \"Plural-Forms: nplurals=3; plural=n != 1;\\n\"\n\nmsgid \"items\"\nmsgid_plural \"items\"\nmsgstr[0] \"One\"\nmsgstr[1] \"{count} items\"\n",
            ),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        diagnostics(&output)
            .iter()
            .filter(|entry| entry["code"] == "plural-forms")
            .count(),
        2
    );
}

#[test]
fn compares_each_plural_form_with_the_source_other_form() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        r#"i18n!(); fn sample() { t!("files", count = number, place = here); }"#,
        &[
            (
                "en.json",
                r#"{"files":{"zero":"No files","one":"One file","other":"{count} files in {place}"}}"#,
            ),
            (
                "ja.json",
                r#"{"files":{"zero":"{count} {folder}","other":"{place}"}}"#,
            ),
            (
                "ru.json",
                r#"{"files":{"one":"{count} {place}","few":"{count}","many":"{count} {place}","other":"{count} {place}"}}"#,
            ),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let keys: Vec<_> = diagnostics(&output)
        .into_iter()
        .filter(|entry| entry["code"] == "placeholders")
        .map(|entry| (entry["locale"].clone(), entry["key"].clone()))
        .collect();
    assert_eq!(
        keys,
        [
            ("en".into(), "files.one".into()),
            ("ja".into(), "files.zero".into()),
            ("ru".into(), "files.few".into()),
            // `{folder}` is no argument of the call either.
            ("ja".into(), "files".into())
        ]
    );
}

#[test]
fn checks_workspace_and_normalizes_catalogs_once() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(
        root,
        "Cargo.toml",
        "[workspace]\nmembers = [\"example\", \"unrelated\"]\nresolver = \"2\"\n",
    );
    fixture(
        &root.join("example"),
        "",
        "i18n!(\"translations\", default_locale = \"en\"); mod messages;",
        &[],
    );
    write(
        root,
        "example/src/messages.rs",
        "pub fn message() { t!(c\"menu.open\"); }",
    );
    write(
        root,
        "example/translations/en.json",
        r#"{"menu.open":"Open"}"#,
    );
    write(root, "example/translations/fr.yml", "menu.open: Ouvrir");
    write(
        root,
        "example/translations/de.toml",
        "\"menu.open\" = \"Öffnen\"",
    );
    write(
        root,
        "unrelated/Cargo.toml",
        "[package]\nname = \"unrelated\"\nversion = \"0.0.0\"\n",
    );
    write(
        root,
        "unrelated/src/lib.rs",
        "fn sample() { t!(\"irrelevant\"); }",
    );
    let before = check(root, &[]);
    assert!(before.status.success(), "{before:?}");
    assert_eq!(codes(&before), ["noncanonical"; 3]);
    let first = check(root, &["--fix"]);
    assert!(first.status.success(), "{first:?}");
    assert!(codes(&first).is_empty());
    assert_eq!(
        fs::read_to_string(root.join("example/translations/en.json")).unwrap(),
        "{\n  \"menu\": {\n    \"open\": \"Open\"\n  }\n}\n"
    );
    let second = check(root, &["--fix"]);
    assert!(second.status.success(), "{second:?}");
    assert!(codes(&second).is_empty());

    write(root, "example/translations/it.json", "{");
    let broken = check(root, &["--fix"]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(codes(&broken).contains(&"catalog-format".to_string()));
    assert_eq!(
        fs::read_to_string(root.join("example/translations/it.json")).unwrap(),
        "{"
    );
}

#[test]
fn compares_select_variants_named_like_plural_categories() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        r#"i18n!(); fn sample() { t!("label", select = value); }"#,
        &[
            ("en.json", r#"{"label":{"one":"Single","other":"Default"}}"#),
            (
                "fr.json",
                r#"{"label":{"two":"Double","other":"Par défaut"}}"#,
            ),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(codes(&output).iter().any(|code| code == "variants"));
}

#[test]
fn accepts_empty_plain_messages() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "strict = true\n",
        r#"i18n!(); fn sample() { t!("blank"); }"#,
        &[("en.json", "{\n  \"blank\": \"\"\n}\n")],
    );
    let output = check(directory.path(), &[]);
    assert!(output.status.success(), "{output:?}");
    assert!(!codes(&output).contains(&"missing-source-key".to_string()));
}

#[test]
fn recognizes_dependency_aliases_and_skips_other_macro_paths() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { localization::t!(\"hello\"); other_crate::t!(\"missing\"); }",
        &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
    );
    let output = check(directory.path(), &[]);
    assert!(
        output.status.success(),
        "{output:?} {:?}",
        diagnostics(&output)
    );
    assert!(
        diagnostics(&output).is_empty(),
        "{:?}",
        diagnostics(&output)
    );
}

#[test]
fn skips_bare_translation_macro_when_file_defines_local_macro() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); macro_rules! t { ($key:literal) => {}; } fn sample() { t!(\"missing\"); }",
        &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
    );
    let output = check(directory.path(), &[]);
    assert!(
        output.status.success(),
        "{output:?} {:?}",
        diagnostics(&output)
    );
    assert!(!codes(&output).contains(&"missing-source-key".to_string()));
}

#[test]
fn deny_warnings_turns_unused_keys_into_failure() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[("en.json", r#"{"hello":"Hello","unused":"Unused"}"#)],
    );
    let output = check(directory.path(), &["--deny", "warnings"]);
    assert_eq!(output.status.code(), Some(1));
    let unused = diagnostics(&output)
        .into_iter()
        .find(|diagnostic| diagnostic["code"] == "unused-key")
        .unwrap();
    assert_eq!(unused["severity"], "warning");
}

#[test]
fn checks_the_key_style_only_on_request() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"menu.open\"); t!(\"Title\"); t!(\"menu.File\"); t!(\"menu\"); t!(\"menu.File.open\"); }",
        &[(
            "en.json",
            r#"{"Title":"T","menu":"M","menu.File":"F","menu.File.open":"O","menu.open":"Open"}"#,
        )],
    );
    let output = check(directory.path(), &[]);
    assert!(!codes(&output).contains(&"key-style".to_string()));

    let output = check(directory.path(), &["--enable", "key-style"]);
    assert_eq!(output.status.code(), Some(0));
    let keys: Vec<_> = diagnostics(&output)
        .into_iter()
        .filter(|entry| entry["code"] == "key-style")
        .map(|entry| entry["key"].as_str().unwrap().to_owned())
        .collect();
    // `menu` is one segment and a group. `menu.File` is a group too.
    assert_eq!(
        keys,
        [
            "Title",
            "menu",
            "menu",
            "menu.File",
            "menu.File",
            "menu.File.open"
        ]
    );

    let output = check(
        directory.path(),
        &["--enable", "key-style", "--deny", "key-style"],
    );
    assert_eq!(output.status.code(), Some(1));
    let output = check(directory.path(), &["--enable", "unknown"]);
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn checks_french_typography_only_on_request() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"error\"); }",
        &[
            ("en.json", "{\n  \"error\": \"It's wrong: stop\"\n}\n"),
            ("fr.json", "{\n  \"error\": \"L'erreur : stop\"\n}\n"),
            ("fr-CA.json", "{\n  \"error\": \"L'erreur\"\n}\n"),
        ],
    );
    let output = check(directory.path(), &[]);
    assert!(diagnostics(&output).is_empty(), "{output:?}");

    let output = check(directory.path(), &["--enable", "french-typography"]);
    assert_eq!(output.status.code(), Some(0));
    let diagnostics = diagnostics(&output);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    for entry in diagnostics {
        assert_eq!(entry["code"], "french-typography");
        assert_eq!(entry["locale"], "fr");
        assert_eq!(entry["key"], "error");
    }
}

#[test]
fn reports_missing_keys_and_scans_nested_translation_calls() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); macro_rules! wrapper { ($value:expr) => { $value }; } fn sample() { wrapper!(t!(\"hello\")); wrapper!(localization::t!(\"hello\")); wrapper!(other_crate::t!(\"ignored\")); t!(context = \"menu\"); }",
        &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
    );
    let output = check(directory.path(), &[]);
    let diagnostics = diagnostics(&output);
    assert!(
        diagnostics
            .iter()
            .any(|entry| entry["code"] == "invalid-call")
    );
    assert!(
        !diagnostics
            .iter()
            .any(|entry| entry["code"] == "missing-source-key")
    );
}

#[test]
fn supports_human_output_manifest_paths_and_code_denials() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[(
            "en.json",
            "{\n  \"hello\": \"Hello\",\n  \"unused\": \"Unused\"\n}\n",
        )],
    );
    let manifest = directory.path().join("Cargo.toml");
    let manifest = manifest.to_str().unwrap();
    let output = check_with_arguments(
        directory.path(),
        &[
            "i18n",
            "check",
            "--format",
            "human",
            "--manifest-path",
            manifest,
            "--deny",
            "unused-key",
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("warning[unused-key]"));
}

#[test]
fn keeps_a_catalog_with_a_member_given_twice() {
    let directory = tempfile::tempdir().unwrap();
    let catalog = r#"{"hello":"Hello","hello":"Hi"}"#;
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[("en.json", catalog)],
    );
    let output = check(directory.path(), &["--fix"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(codes(&output).contains(&"catalog-format".to_string()));
    let kept = fs::read_to_string(directory.path().join("locales/en.json")).unwrap();
    assert_eq!(kept, catalog);
}

#[test]
fn reports_source_parse_errors() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
    );
    write(directory.path(), "src/lib.rs", "fn sample( {");
    let output = check(directory.path(), &[]);
    assert!(codes(&output).contains(&"source-format".to_string()));
}

#[test]
fn reports_cargo_metadata_failures() {
    let directory = tempfile::tempdir().unwrap();
    let manifest = directory.path().join("missing-Cargo.toml");
    let manifest = manifest.to_string_lossy().into_owned();
    let output = check_with_arguments(
        directory.path(),
        &["i18n", "check", "--manifest-path", &manifest],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stdout).contains("error[workspace]"));
}

#[test]
fn reports_missing_catalog_directory_and_invalid_metadata() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "load-path = \"missing\"\n",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[],
    );
    let output = check(directory.path(), &[]);
    assert!(codes(&output).contains(&"catalog-format".to_string()));

    let invalid = tempfile::tempdir().unwrap();
    fixture(
        invalid.path(),
        "unknown = true\n",
        "i18n!(); fn sample() { t!(\"hello\"); }",
        &[("en.json", "{}\n")],
    );
    let output = check(invalid.path(), &[]);
    assert!(codes(&output).contains(&"configuration".to_string()));
}

#[test]
fn uses_first_fallback_catalog_and_warns_about_missing_keys() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "default-locale = \"fr-CA\"\nfallback = [\"en\", \"de\"]\n",
        r#"i18n!(); fn sample() { t!("hello"); }"#,
        &[
            ("en.json", "{\n  \"hello\": \"Hello\"\n}\n"),
            ("de.json", "{}\n"),
        ],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(0));
    let diagnostics = diagnostics(&output);
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().any(|entry| {
        entry["code"] == "missing-catalog"
            && entry["locale"] == "fr-CA"
            && entry["severity"] == "warning"
    }));
    let diagnostic = diagnostics
        .iter()
        .find(|entry| entry["code"] == "missing-key")
        .unwrap();
    assert_eq!(diagnostic["severity"], "warning");
    assert_eq!(diagnostic["locale"], "de");
    assert_eq!(diagnostic["key"], "hello");
    assert!(diagnostic["line"].is_null());
    assert!(diagnostic["column"].is_null());
}

#[test]
fn rejects_literal_keys_that_are_not_strings() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { t!(5); }",
        &[("en.json", "{}\n")],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let codes = codes(&output);
    assert!(codes.contains(&"invalid-call".to_string()), "{codes:?}");
    assert!(!codes.contains(&"dynamic-key".to_string()), "{codes:?}");
}

#[test]
fn scans_bare_calls_after_other_tokens_in_nested_macros() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { wrap!(0, t!(\"missing\")); wrap!(t!(\"hello\") + t!(\"world\")); }",
        &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
    );
    let output = check(directory.path(), &[]);
    assert_eq!(output.status.code(), Some(1));
    let messages: Vec<String> = diagnostics(&output)
        .iter()
        .filter(|diagnostic| diagnostic["code"] == "missing-source-key")
        .map(|diagnostic| diagnostic["message"].as_str().unwrap().to_string())
        .collect();
    assert!(
        messages.iter().any(|message| message.contains("missing")),
        "{messages:?}"
    );
    assert!(
        messages.iter().any(|message| message.contains("world")),
        "{messages:?}"
    );
    assert!(!codes(&output).contains(&"unused-key".to_string()));
}

#[test]
fn follows_the_path_that_declares_a_reexport() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "mod messages; library::text::i18n!(); fn sample() { library::text::t!(\"items\", count = 1); other::text::t!(\"ignored\"); }",
        &[
            (
                "en.json",
                "{\n  \"items\": {\n    \"one\": \"{count}\",\n    \"other\": \"{count}\"\n  },\n  \"nested\": \"Nested\"\n}\n",
            ),
            (
                "pl.json",
                "{\n  \"items\": {\n    \"few\": \"{count}\",\n    \"many\": \"{count}\",\n    \"one\": \"{count}\",\n    \"other\": \"{count}\"\n  },\n  \"nested\": \"Nested\"\n}\n",
            ),
        ],
    );
    write(
        directory.path(),
        "src/messages.rs",
        "fn message() { wrap!(value: library::text::t!(\"nested\")); }",
    );
    let output = check(directory.path(), &[]);
    assert!(diagnostics(&output).is_empty(), "{output:?}");
}

#[test]
fn takes_no_path_of_another_library_beside_a_direct_one() {
    for declaration in ["i18n!();", "localization::i18n!();"] {
        let directory = tempfile::tempdir().unwrap();
        fixture(
            directory.path(),
            "",
            &format!(
                "{declaration} rust_i18n::i18n!(); fn sample() {{ localization::t!(\"hello\"); rust_i18n::t!(\"legacy.key\"); }}"
            ),
            &[("en.json", "{\n  \"hello\": \"Hello\"\n}\n")],
        );
        let output = check(directory.path(), &[]);
        assert!(diagnostics(&output).is_empty(), "{output:?}");
    }
}

#[test]
fn scans_calls_after_a_field_colon_in_nested_macros() {
    let directory = tempfile::tempdir().unwrap();
    fixture(
        directory.path(),
        "",
        "i18n!(); fn sample() { wrap!(Label { text: t!(\"bare\"), localization: localization::t!(\"path\") }); }",
        &[(
            "en.json",
            "{\n  \"bare\": \"Bare\",\n  \"path\": \"Path\"\n}\n",
        )],
    );
    let output = check(directory.path(), &[]);
    assert!(diagnostics(&output).is_empty(), "{output:?}");
}
