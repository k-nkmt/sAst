# sAst

**Modern static code analysis for the SAS language**

sAst helps you inspect SAS code, catch potential bugs, and keep your coding style consistent across projects.

sAst reads your code without executing it. You can check a program before it's ready to run, even without a runtime environment or access to the data sets it references.

> **Public preview** — We're refining the lint rules and defaults. Rule IDs, configuration options, and JSON output may change before v1.0. Feedback is welcome, especially if sAst flags valid code or misses a problem.

**[Try the Playground](https://k-nkmt.github.io/sAst/playground/)** · [Documentation](https://k-nkmt.github.io/sAst/) · [Download the CLI](https://github.com/k-nkmt/sAst/releases)

## What sAst does

- The [parser](docs/parser.md) builds a concrete syntax tree (CST) that preserves the original code, including comments and whitespace, and an abstract syntax tree (AST) that shows how the program is structured.
- The [linter](docs/linter.md) checks DATA steps, PROC SQL, and macros for potential bugs and violations of your team's coding standards. It can also fix some issues and format your code.

Both tools support [macro expansion](docs/parser.md#macro-options). Some macro values can only be determined at runtime.

## Try it in your browser

[Open the Playground](https://k-nkmt.github.io/sAst/playground/) and paste your code or choose a sample. The results update as you type.

For a quick example, select **Lint (IF statement)**. The semicolon after `then` makes the next statement run for every observation. Remove it and watch the error disappear.

## Check local files

[Install the CLI](docs/README.md#install-the-cli), then check a single file or scan a folder and its subfolders for `.sas` files.

```console
sast lint program.sas
sast lint src/
```

To reuse your Playground settings, download `sast.toml` from **Rules** and place it alongside your SAS program. You can also [compare presets](docs/rules.md#presets) or [preview fixes](docs/linter.md#fix-and-format-code) before changing any files.

## License

This preview is for personal use only.
We plan to release sAst under an open source license. We're still deciding how the project will be governed and which license to use.

## Trademark Notice

sAst is an independent project and is not affiliated with or endorsed by SAS Institute Inc.
SAS® is a registered trademark of SAS Institute Inc. All other trademarks are the property of their respective owners.