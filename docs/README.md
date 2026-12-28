# sAst

Modern static code analysis for the SAS language

sAst helps you inspect SAS code, catch potential bugs, and keep your coding style consistent across projects.

sAst reads your code without executing it. You can check a program before it's ready to run, even without a runtime environment or access to the data sets it references.

- The [parser](parser.md) builds a concrete syntax tree (CST) that preserves the original code and an abstract syntax tree (AST) that shows how the program is structured.
- The [linter](linter.md) flags potential bugs and departures from your team's coding standards. It can also fix some issues and format your code.

Both tools can expand macros before analyzing your code.

## Try it in your browser

[Open the Playground](./playground/) and paste your SAS code or choose a sample. The results update as you type.

Use **Rules** to choose checks and formatting options. Download `sast.toml` to [use the same settings locally](linter.md#reuse-your-settings).

## Install the CLI

Use the command-line tool to check local files, scan entire folders, or integrate sAst into your workflow.

Under **Assets** on [GitHub Releases](https://github.com/k-nkmt/sAst/releases), download the archive for your system and extract it.

| System | Filename ending |
| --- | --- |
| Windows (64-bit Intel or AMD) | `x86_64-pc-windows-msvc.zip` |
| macOS (Apple silicon) | `aarch64-apple-darwin.tar.gz` |
| Linux (64-bit Intel or AMD, glibc) | `x86_64-unknown-linux-gnu.tar.gz` |

Place the `sast` executable (`sast.exe` on Windows) in a folder on your `PATH`. Then check a file from your project folder.

```console
sast lint program.sas
```

### Update the CLI

Run `sast self-update --check` to check for a new version and `sast self-update` to install it.

## Limitations

sAst recognizes common SAS syntax but does not validate every function argument or procedure-specific option. It may also be unable to resolve macro values that depend on runtime behavior, such as some uses of `%sysfunc` or CALL routines.
