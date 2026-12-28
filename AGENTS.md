# sAst agent instructions

## Scope and entry points

These instructions apply to the entire Cargo workspace. Run commands from the repository root.

sAst performs static analysis of SAS source. It does not execute SAS programs or require a SAS installation. The shared Rust libraries serve the `sast` CLI, language server, and browser Playground. Keep behavior shared across these consumers where their inputs and options agree.

## Repository map

`Cargo.toml` defines workspace membership, edition, and version. Each member has its own `Cargo.toml`, implementation in `src/`, and integration tests in `tests/`. Paths in the second column are relative to the crate's `src/`.

| Crate under `crates/` | Responsibilities and entry points |
| --- | --- |
| `sast-source` | File identity and offsets in `source.rs` and `span.rs`, expansion provenance in `source_map.rs`, diagnostics and rendering in `diagnostic.rs` and `render.rs`. |
| `sast-macro` | Macro definitions and scope in `table.rs`, expansion in `expander.rs`, limits and policies in `options.rs`, evaluation in `eval.rs`, `builtins.rs`, and `sysfunc.rs`. |
| `sast-syntax` | `lexer.rs` and `token.rs` tokenize source. `parser/` builds the lossless tree in `cst.rs`. `lower.rs` maps it to the types in `ast.rs`. See `sql.rs` for SQL and `codes.rs` for syntax diagnostics. |
| `sast-analysis` | Semantic analysis, including `symbols.rs`, `def_use.rs`, `schema.rs`, `lineage.rs`, and `row_deps.rs`. |
| `sast-lint` | Rule definitions and dispatch in `rules/mod.rs`, checks in `rules/<category>.rs`, execution in `engine.rs`, cross-file macro indexing in `workspace.rs`, formatting in `formatter/`, and edit application in `fixer.rs`. |
| `sast-cli` | Binary `sast`. Arguments in `cli.rs`, command dispatch in `main.rs`, TOML loading in `config_loader.rs`, output in `ast_json.rs`, `sarif.rs`, and `diff.rs`, updates in `self_update.rs`. |
| `sast-lsp` | Language server state in `state.rs`, editor features in `features.rs`, and protocol conversions in `convert.rs`. |
| `sast-wasm` | Browser API and option validation in `lib.rs`, compact and standard parse output in `compact_json.rs`. |

- `README.md` introduces the public preview. `docs/` contains the English user guide. `docs/SUMMARY.md` controls navigation and `book.toml` configures mdBook.
- `playground/` contains the browser UI (`index.html`, `style.css`), samples, WASM calls, and TOML export (`app.js`). Node tests live in `playground/tests/`.
- `.github/workflows/pages.yml` builds the book and Playground on pushes to `main`. `release.yml` builds CLI archives on `v*` tags and checks the tag against `sast --version`.
- `target/`, `book/`, and `playground/pkg/` are generated outputs. Edit their sources.

## Architecture and invariants

- Keep `sast-source`, `sast-macro`, `sast-syntax`, and `sast-analysis` pure Rust and independent of application crates. Do not add Arrow, Polars, PyO3, the Python runtime, or `ariadne` to these crates. Keep `serde` optional and disabled by default in the core.
- Preserve the handwritten lexer, recursive-descent statement parser, and Pratt expression parser. For arbitrary input, including malformed and incomplete programs, parsing must never panic and `cst.text() == original_source` must hold. Exercise `crates/sast-syntax/tests/invariants.rs` when changing token consumption or recovery.
- Keep raw and expanded source locations distinct. Never apply expanded offsets directly to the original file. Preserve edit bounds, overlap checks, and safe-fix eligibility. Reuse `sast-lint::formatter` across CLI, LSP, and WASM.
- Keep `--strict-macros` (undefined references during expansion) separate from `--strict-macro-syntax` (syntax inside macro definitions). Test the default behavior as well as the affected option.

## Change checklist

- For a lint rule, check metadata and help in `rules/mod.rs`, category logic, `registry.rs`, `config.rs`, `presets.rs`, and `docs/rules.md`. Keep rule IDs, default severity, preset membership, and fix support consistent. The CLI catalog test compares the rule table with the registry.
- For configuration changes, trace the option through CLI loading, WASM validation, and Playground controls and `sast.toml` export. Verify the exported value works in the CLI. For parse output changes, compare CLI and WASM JSON at the affected detail levels.
- Document `SAS-` diagnostics in `docs/diagnostics.md` and lint rules in `docs/rules.md`. Keep examples runnable and public explanations accessible to SAS users unfamiliar with linting.
- Add a focused regression test for changed behavior. For fixes, cover unchanged input and verify a second pass introduces no further edits.

## Build and verification

Use stable Rust with edition 2024 support. Build the CLI and inspect its available commands.

```console
cargo build --release --locked -p sast-cli
./target/release/sast --help
```

On Windows the binary is `target/release/sast.exe`. Add `--no-default-features` to the build command to omit `self-update` and its network dependencies.

Run focused tests during development, then the workspace checks for Rust changes.

```console
cargo test -p sast-syntax --test invariants
cargo test -p sast-cli --test lint_cli lint_list_rules_matches_rules_md_catalog
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all -- --check
```

For documentation and Playground changes, run the relevant checks below. Rebuild the WASM package after changing Rust code used by the Playground. The Node tests alone do not load the compiled WASM module.

```console
mdbook build
node --test playground/tests/*.cjs
wasm-pack build crates/sast-wasm --target web --release --out-dir ../../playground/pkg
```

For a combined local preview, follow `.github/workflows/pages.yml` to copy `playground/` into `book/playground/` after building both. Serve `book/` over HTTP. Check the affected samples and links in the generated site.
