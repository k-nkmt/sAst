# Linter

`sast lint` checks for syntax errors, code that may produce unexpected results, and violations of your team's coding standards.

Pass a file or a folder. For a folder, sAst checks all `.sas` files in that folder and its subfolders.

```console
sast lint program.sas
sast lint src/
```

## Read a diagnostic

In this example, the semicolon after `then` ends the IF statement early. As a result, every observation gets the value `'teen'`.

```text
error[DAT002]: empty statement after IF THEN or ELSE
  --> program.sas:3:3  (in data work.class)
  |
2 |   set sashelp.class;
3 |   if age >= 13 then;
  |   ^^^^^^^^^^^^^^^^^^
4 |   group = 'teen';
  |
  = help: remove the empty statement or add the intended action

Found 1 diagnostic (1 error).
```

The `^` marks highlight the problem, and `help` suggests how to fix it. Look up codes such as `DAT002` in the [lint rules](rules.md). For codes starting with `SAS-`, see [diagnostic codes](diagnostics.md).

### Choose which messages to show

By default, sAst shows errors, warnings, and notes.

| What to show | Command |
| --- | --- |
| All messages, including formatting suggestions | `sast lint program.sas --min-severity info` |
| Errors and warnings only | `sast lint program.sas --min-severity warning` |

## Choose rules

The `default` preset applies each rule's default settings. Choose `clarity` for additional readability checks or `efficiency` to allow more compact code.

```console
sast lint program.sas --preset clarity
```

To try a single rule, start with `none` and select the rule by its code. sAst still reports syntax errors.

```console
sast lint program.sas --preset none --select DAT002
```

See the [lint rules](rules.md) to compare presets.

### Reuse your settings

Open **Rules** in the [Playground](./playground/) and download `sast.toml`. Place it in the same folder as your SAS program to apply your chosen rules and formatting settings automatically.

If you keep the file elsewhere, specify its path with `--config`.

```console
sast lint program.sas --config settings/sast.toml
```

## Check code that uses macros

`sast lint` accepts the same [macro options](parser.md#macro-options) as `sast parse`. This example expands `&ds.` to `class` before checking the program.

```console
sast lint example.sas --expand -D ds=class
```

With `--expand`, `FMT507` checks the spacing between steps in the original source, including macro definitions. It ignores boundaries that appear only after expansion.

## Fix and format code

`sast lint --fix` applies the fixes available for enabled rules, including formatting changes such as indentation. The **Fix** column in the [lint rules](rules.md) shows which rules support automatic fixes.

Preview changes with `--diff`. Fixes can include changes for `info` messages even when those messages are hidden.

```console
sast lint program.sas --fix --diff
```

**Omitting `--diff` overwrites the file.** Review the preview before applying the fixes.

```console
sast lint program.sas --fix
```

To preview formatting changes alone, select the `FMT` rules.

```console
sast lint program.sas --preset none --select FMT --fix --diff
```

### Keep part of the code as written

Wrap a section in `sast-fmt-off` and `sast-fmt-on` comments to preserve its formatting. Here, keeping each product together makes the sum easier to read.

```sas
data x;
  set src;
  /* sast-fmt-off */
  total = price*qty + fee*days;
  /* sast-fmt-on */
run;
```

Other lint checks still apply inside the marked section.
