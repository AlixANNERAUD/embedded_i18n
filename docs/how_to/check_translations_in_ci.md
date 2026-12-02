# Check translations in CI

Install the checker on the host that runs your CI job. Use a release that includes the checker, or install it from a checkout of this repository.

```sh
cargo install --locked --path checker
```

From your project's crate or workspace directory, run the checker before your build.

```sh
cargo i18n check
```

Use `--deny warnings` when warnings must fail the CI job. Use `--deny unused-key` to fail only for unused catalog keys.

To make incomplete locale coverage fail the job, set strict mode in your package manifest. If your `i18n!` invocation supplies `strict`, that argument takes precedence.

```toml
[package.metadata.i18n]
strict = true
```

If other crates use keys from your catalogs, add those keys to `unused-allow-list` in the same table. Use dotted names for contextual keys, such as `menu.open`.

Run `cargo i18n check --fix` locally to apply the canonical layout. Review the diff before you commit. The rewrite removes comments from YAML and TOML.

See the [checker reference](../reference/catalog_checker.md) for all diagnostics and exit codes.
