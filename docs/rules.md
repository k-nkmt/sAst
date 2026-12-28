# Lint rules

For codes starting with `SAS-`, see [diagnostic codes](diagnostics.md).

## Presets

| Preset | When to use it |
| --- | --- |
| `default` | Use each rule's default settings. |
| `clarity` | Check readability more closely, including where variables are declared and how macros are written. |
| `efficiency` | Allow more compact code, such as multiple statements on one line. |
| `none` | Start with all lint rules disabled and select only the ones you need. |

For example, only `clarity` enables `DAT115`, which flags a `MERGE` without a `BY` statement. You can add that check to `default` with `--select`.

```console
sast lint program.sas --preset default --select DAT115
```

You can [save your settings](linter.md#reuse-your-settings) for future runs.

## How to read the tables

- **Severity** shows the default level when the rule is enabled.
- **Default**, **Clarity**, and **Eff** show whether each preset enables the rule (**ON**) or disables it (**—**). **Eff** stands for `efficiency`. The `none` preset disables every rule.
- **Fix** shows what `sast lint --fix` can change. **Yes** means an automatic fix is available. **Conditional** means the fix applies only in certain cases. **Format** marks formatting changes. **—** means sAst only reports the issue.

## Formatting by preset

A formatting setting takes effect when its rule is enabled. For example, if you enable `FMT510` under `clarity`, sAst starts a new line after `THEN`.

| Setting | default | clarity | efficiency |
| --- | --- | --- | --- |
| Indentation | 2 spaces | 2 spaces | 2 spaces |
| Target line length | 88 characters | 88 characters | 100 characters |
| New line after `IF ... THEN` | Automatic | Always | Automatic |
| PROC SQL select list | Keep original layout | One column per line | Group columns together |

## DATA steps and I/O (DAT)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `DAT001` | `error` | ON | ON | ON | — | Division by zero |
| `DAT002` | `error` | ON | ON | ON | — | An empty statement after `THEN` or `ELSE` lets the next statement run unconditionally |
| `DAT003` | `error` | ON | ON | ON | — | A later `WHERE` statement overrides an earlier one in the same step |
| `DAT101` | `warning` | ON | ON | ON | Yes | Missing space after a closing quote, as in `"A"eq"B"` |
| `DAT102` | `warning` | ON | ON | ON | — | `DATA;` has no output data set name |
| `DAT103` | `warning` | ON | ON | ON | Conditional | Missing `RUN;` or `QUIT;` at the end of a step |
| `DAT104` | `warning` | ON | ON | ON | — | A global statement such as `TITLE` or `OPTIONS` appears inside a step |
| `DAT105` | `warning` | ON | ON | ON | — | A comparison such as `x = .` may miss special missing values. Consider `missing(x)`. |
| `DAT106` | `warning` | ON | ON | ON | — | A condition such as `x < 0` also matches missing numeric values |
| `DAT107` | `warning` | ON | ON | ON | — | `SELECT` has no `OTHERWISE` clause |
| `DAT108` | `warning` | ON | ON | ON | — | `SET;` or `MERGE;` has no input data set name |
| `DAT109` | `warning` | ON | ON | ON | — | Repeated condition in `IF` or `WHEN` |
| `DAT110` | `warning` | ON | ON | ON | — | Unreachable statement after `STOP;`, `DELETE;`, or `ABORT;` |
| `DAT111` | `warning` | ON | ON | ON | — | A conditional branch or loop calls `LAG()` or `DIF()` |
| `DAT112` | `warning` | ON | ON | ON | — | Invalid argument to a function such as `SUBSTR` or `SQRT` |
| `DAT113` | `warning` | ON | ON | ON | — | `LENGTH` or `ATTRIB` appears after the first assignment to a variable |
| `DAT114` | `warning` | ON | ON | ON | — | The assigned value and the variable have different types |
| `DAT115` | `warning` | — | ON | — | — | `MERGE` without a `BY` statement |
| `DAT116` | `warning` | — | ON | — | — | A conditional `SET` or `MERGE` may prevent the DATA step from ending |
| `DAT301` | `note` | ON | ON | ON | — | Unused statement label |
| `DAT302` | `note` | ON | ON | ON | — | Repeated variable in a list such as `KEEP`, `DROP`, or `BY` |
| `DAT303` | `note` | ON | ON | ON | — | `RENAME` appears before `KEEP` or `DROP` |
| `DAT304` | `note` | — | ON | — | — | Variable declarations or output specifications are mixed with processing statements |
| `DAT305` | `note` | — | ON | — | — | A data set option could be written as a separate statement |
| `DAT306` | `note` | ON | ON | ON | — | Data set name without a libref |
| `DAT307` | `note` | — | ON | — | — | The output overwrites an input data set |
| `DAT308` | `note` | — | ON | — | — | A comparison result is assigned directly, as in `flag = a = b;` |

## PROC SQL (SQL)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `SQL001` | `error` | ON | ON | ON | — | `UPDATE` or `DELETE` without `WHERE` affects every row |
| `SQL101` | `warning` | ON | ON | ON | — | `PROC SQL NOEXEC` prevents SQL statements from running |
| `SQL102` | `warning` | ON | ON | ON | Conditional | PROC SQL ends with `RUN;` instead of `QUIT;` |
| `SQL103` | `warning` | ON | ON | ON | — | `CASE` expression without `ELSE` |
| `SQL104` | `warning` | ON | ON | ON | — | A query creates a table with the same name as one of its inputs |
| `SQL105` | `warning` | ON | ON | ON | — | A missing join condition may produce every combination of rows |
| `SQL106` | `warning` | ON | ON | ON | — | `GROUP BY` without an aggregate function |
| `SQL301` | `note` | — | ON | — | — | `SELECT *` retrieves every column |
| `SQL302` | `note` | — | ON | — | — | Column reference by position, as in `GROUP BY 1` |

## Macros (MCR)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `MCR101` | `warning` | ON | ON | ON | — | A macro is defined inside another macro |
| `MCR102` | `warning` | ON | ON | ON | — | `%let` assigns a value to an undeclared variable inside a macro |
| `MCR103` | `warning` | ON | ON | ON | — | Use of `CALL SYMPUT` or `CALL SYMPUTN`. Consider `CALL SYMPUTX`. |
| `MCR104` | `warning` | ON | ON | ON | — | The third argument to `CALL SYMPUTX` inside a macro is missing or specifies an invalid scope |
| `MCR105` | `warning` | ON | ON | ON | — | Multiple definitions of the same macro |
| `MCR301` | `note` | ON | ON | ON | Yes | Missing macro name on `%mend;` |
| `MCR302` | `note` | — | ON | — | — | A macro definition with no parameters omits `()` |
| `MCR303` | `note` | — | ON | — | Format | Missing trailing dot on a macro variable reference, as in `&var` instead of `&var.` |
| `MCR304` | `note` | ON | ON | ON | — | Unused macro parameter |
| `MCR305` | `note` | — | ON | — | — | Macro definition without a description |

## Nesting depth (CMP)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `CMP301` | `note` | ON | ON | ON | — | Function calls nested too deeply |
| `CMP302` | `note` | ON | ON | ON | — | `IF`, `DO`, or `SELECT` statements nested too deeply |
| `CMP303` | `note` | ON | ON | ON | — | `%if` or `%do` statements nested too deeply |
| `CMP304` | `note` | ON | ON | ON | — | SQL subqueries nested too deeply |

## Whitespace and comments (HYG)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `HYG101` | `warning` | ON | ON | ON | — | Full-width spaces or invisible characters |
| `HYG501` | `info` | ON | ON | ON | Yes | Trailing whitespace |
| `HYG502` | `info` | ON | ON | ON | Yes | Tabs used for indentation |
| `HYG503` | `info` | — | — | — | Yes | Mixed line endings in one file |
| `HYG504` | `info` | — | — | — | — | Statement-style comments (`* ... ;`) |

## Formatting (FMT)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `FMT501` | `info` | ON | ON | ON | Format | Indentation width |
| `FMT502` | `info` | ON | ON | ON | — | Line length |
| `FMT503` | `info` | — | — | — | Format | Keyword capitalization |
| `FMT504` | `info` | — | — | — | Format | Spacing around operators and assignment signs |
| `FMT505` | `info` | — | — | — | Format | Spacing around `=` in options and arguments |
| `FMT506` | `info` | — | — | — | Format | Spacing after commas and inside parentheses |
| `FMT507` | `info` | ON | ON | ON | Format | One blank line between adjacent steps or macro definitions, and before a global statement such as `TITLE` immediately following a DATA or PROC step |
| `FMT508` | `info` | ON | ON | ON | Format | Comparison and logical operator style |
| `FMT509` | `info` | ON | ON | — | Format | Multiple statements on a single line |
| `FMT510` | `info` | — | — | — | Format | Line breaks after `IF ... THEN` |
| `FMT511` | `info` | — | — | — | Format | Line breaks in the PROC SQL select list |

## Project policies (POL)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `POL101` | `warning` | — | — | — | — | Operating system commands |
| `POL102` | `warning` | — | — | — | — | External network access, such as a request from PROC HTTP |
| `POL301` | `note` | — | — | — | — | Literal `.` for a missing value |
| `POL302` | `note` | — | — | — | — | Date or datetime formats that are not specific to ISO 8601 |
| `POL303` | `note` | — | — | — | — | Use of PROC SQL |
| `POL304` | `note` | — | — | — | — | Use of hash or hash iterator objects |
| `POL305` | `note` | — | — | — | — | Regular expression functions or routines beginning with `PRX` |
| `POL306` | `note` | — | — | — | — | Macro definitions in the program |
| `POL307` | `note` | — | — | — | — | String concatenation with `\|\|`. Consider `CATS` or `CATX`. |

## Naming conventions (NAM)

| Code | Severity | Default | Clarity | Eff | Fix | What it checks |
| --- | --- | :---: | :---: | :---: | --- | --- |
| `NAM301` | `note` | — | — | — | — | Macro names defined with `%macro` |
| `NAM302` | `note` | — | — | — | — | Local macro variable names declared with `%local` |
| `NAM303` | `note` | — | — | — | — | Global macro variable names declared with `%global` |

Set `prefix` or `suffix` to specify how names should start or end. For example, `prefix = "util_"` matches both `util_report` and `UTIL_REPORT`. If you specify both a prefix and a suffix, names must match both.
