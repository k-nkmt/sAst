# Diagnostic codes

Use this page to look up codes starting with `SAS-` in the output of `sast lint`. For codes such as `DAT002` and `MCR301`, see [lint rules](rules.md).

## Run a check

| What to check | Command |
| --- | --- |
| Syntax, macro definitions, and variable use | `sast lint program.sas` |
| Code after macro expansion | `sast lint program.sas --expand` |
| Undefined macro variables and calls during expansion | `sast lint program.sas --expand --strict-macros` |
| SAS syntax inside macro definitions without expanding them | `sast lint program.sas --strict-macro-syntax` |

The default output includes errors, warnings, and notes. Add `--min-severity info` to include informational messages.

## Strings, comments, and characters (LEX)

| Code | Problem | What to check |
| --- | --- | --- |
| `SAS-LEX-001` | Unterminated string | Check that the opening and closing quotation marks match. |
| `SAS-LEX-002` | Unterminated comment | Look for a missing `*/` after `/*`. |
| `SAS-LEX-003` | Unrecognized character | Inspect the highlighted position for stray characters. |

## Syntax (SYN)

| Code | Problem | What to check |
| --- | --- | --- |
| `SAS-SYN-001` | Missing word or symbol | Look for a missing semicolon, closing parenthesis, or argument. Check the preceding statement too. |
| `SAS-SYN-002` | Unexpected symbol or statement | Check the expression and the statement's position in the DATA or PROC step. |
| `SAS-SYN-003` | Unclosed block | Look for a missing `END;` after `DO` or `SELECT`. |
| `SAS-SYN-004` | Unmatched `END;` | Match each `END;` to the block it closes. |
| `SAS-SYN-005` | `ELSE` without a matching `IF` | Look for an extra statement between `IF` and `ELSE`. |

## Macros (MAC)

sAst can report `SAS-MAC-001` and `SAS-MAC-002` without expanding macros. The remaining codes apply during [macro expansion](parser.md#macro-options). Undefined references stay in the code by default, so `SAS-MAC-003` and `SAS-MAC-004` appear only with `--strict-macros`.

| Code | Problem | What to check |
| --- | --- | --- |
| `SAS-MAC-001` | Unclosed macro definition | Check that each `%macro` has a matching `%mend;`. |
| `SAS-MAC-002` | Mismatched macro names | Compare the names on `%macro` and `%mend`. |
| `SAS-MAC-003` | Undefined macro variable | Check the name, scope, and values supplied with `-D`. |
| `SAS-MAC-004` | Undefined macro call | Check the name and make sure any external definitions are loaded. |
| `SAS-MAC-005` | Macro expansion limit exceeded | Check recursive calls, loop conditions, and the size of the expanded code. |
| `SAS-MAC-006` | Circular or excessively long chain of indirect references | Follow the references to see whether they lead back to the same variable. |
| `SAS-MAC-007` | Invalid macro statement or argument | Look for duplicate parameter names, unmatched parentheses, missing equals signs, or missing semicolons. |
| `SAS-MAC-008` | Invalid scope declaration | Check the placement of `%local` and whether `%global` names an existing local variable. |
| `SAS-MAC-009` | Unsupported macro statement or function | Review the flagged statement or the function passed to `%sysfunc`. |
| `SAS-MAC-010` | Macro expression or function could not be evaluated | Check argument types, division by zero, and the increment in a `%do` loop. |
| `SAS-MAC-011` | Invalid macro condition or loop | Match `%if` with `%then` and `%do` with `%end`. |
| `SAS-MAC-012` | Could not load a file with `%include` | Verify the path, check that the file exists, and look for circular includes. |

## Variables and statements (SEM)

| Code | Problem | What to check |
| --- | --- | --- |
| `SAS-SEM-001` | `LEAVE` or `CONTINUE` outside a loop | Check where the enclosing DO loop starts and ends. |
| `SAS-SEM-002` | `FIRST.` or `LAST.` has no matching BY variable | Compare the variable name with the BY statement. |
| `SAS-SEM-003` | Variable used before assignment | Check the spelling and the order of assignments. |
| `SAS-SEM-004` | Duplicate target name in `RENAME` | Check whether two variables share the same new name. |
| `SAS-SEM-005` | Macro variable set at runtime | Review `CALL SYMPUTX` or the `INTO` clause in PROC SQL. Check the value when you run the program. |
