# Parser

`sast parse` shows how sAst reads your SAS code. The examples below use this file, `program.sas`.

```sas
data work.copy;
  /* Make a working copy of the class data */
  set sashelp.class;
run;
```

## Preserve comments and spacing with the CST

The concrete syntax tree (CST) retains the original source, including the comment before `SET` and the indentation on each line.

```console
sast parse program.sas --emit cst --format json
```

## Inspect statements and data sets with the AST

The abstract syntax tree (AST) shows the role of each statement. In this example, the DATA step reads `sashelp.class` and writes `work.copy`.

```console
sast parse program.sas --emit ast --format json --detail compact
```

## Macro options

Use `--expand` to parse the code after macro expansion. For the following file, `example.sas`, pass `-D ds=class` to resolve `sashelp.&ds.` to `sashelp.class`.

```sas
data work.copy;
  set sashelp.&ds.;
run;
```

```console
sast parse example.sas --emit ast --format json --expand -D ds=class
```

| Option | What it does |
| --- | --- |
| `--expand` | Expand macros before parsing. |
| `-D KEY=VALUE` | Set a macro variable for expansion. |
| `--include <PATH>` | Load macro variables and definitions from a SAS source file. |
| `--macro-table <PATH>` | Load macro variables and definitions from a JSON file. |
| `--strict-macros` | Report undefined macro variables and macro calls as errors during expansion. |
| `--strict-macro-syntax` | Check SAS syntax inside macro definitions before expansion. |

Here is a sample `macros.json` file for `--macro-table macros.json`.

```json
{
  "variables": [{"key": "ds", "value": "class"}],
  "macro_sources": ["%macro source();sashelp.&ds.%mend source;"]
}
```

### Report undefined references with `--strict-macros`

By default, sAst leaves undefined macro variables and calls in place without warning. If you omit `-D ds=class` above, the statement remains `set sashelp.&ds.;`.

With `--strict-macros`, the same undefined variable triggers [`SAS-MAC-003`](diagnostics.md#macros-mac).

```console
sast parse example.sas --emit ast --format json --expand --strict-macros
```

### Check macro bodies with `--strict-macro-syntax`

A macro may generate only part of a SAS statement. In `fragment.sas`, the macro adds a condition to a WHERE clause.

```sas
%macro extra_cond;
  and status = 'OK'
%mend extra_cond;
```

By default, sAst allows this fragment. With `--strict-macro-syntax`, line 2 triggers [`SAS-SYN-002`](diagnostics.md#syntax-syn) because it cannot stand alone as a SAS statement. The check applies even if the program never calls the macro.

```console
sast parse fragment.sas --emit ast --format json --strict-macro-syntax
```

Use this option when you expect macros to contain complete statements. To check a fragment in the context of the code that calls it, use `--expand`.
