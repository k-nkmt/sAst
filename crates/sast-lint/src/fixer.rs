use sast_source::{
    Diagnostic, DiagnosticCategory, DiagnosticOrigin, FileId, FixApplicability, TextEdit,
};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum FixMode {
    SafeOnly,
    SafeAndUnsafe,
}

#[derive(Clone, Debug)]
pub struct FixOutcome {
    pub output: String,
    pub applied_fixes: usize,
    pub passes: usize,
    pub remaining_diagnostics: Vec<Diagnostic>,
}

pub fn apply_fixes(
    source: &str,
    file_id: FileId,
    mode: FixMode,
    max_passes: usize,
    lint_fn: impl Fn(&str) -> Vec<Diagnostic>,
) -> FixOutcome {
    let mut current = source.to_string();
    let mut applied_fixes = 0;
    let mut passes = 0;
    let mut remaining_diagnostics = lint_fn(&current);

    while passes < max_passes {
        let mut accepted: Vec<TextEdit> = Vec::new();
        let mut pass_applied = 0;
        for diagnostic in &remaining_diagnostics {
            if diagnostic.origin != DiagnosticOrigin::Raw {
                continue;
            }
            'fixes: for fix in &diagnostic.fixes {
                if mode == FixMode::SafeOnly && fix.applicability != FixApplicability::Safe {
                    continue;
                }
                if fix.edits.is_empty()
                    || !fix
                        .edits
                        .iter()
                        .all(|edit| valid_edit(&current, file_id, edit))
                {
                    continue;
                }
                for (index, edit) in fix.edits.iter().enumerate() {
                    if fix.edits[..index]
                        .iter()
                        .chain(accepted.iter())
                        .any(|other| edits_conflict(edit, other))
                    {
                        continue 'fixes;
                    }
                }
                pass_applied += 1;
                accepted.extend(fix.edits.iter().cloned());
            }
        }

        if pass_applied == 0 {
            break;
        }
        let mut next = current.clone();

        accepted.sort_by_key(|edit| std::cmp::Reverse((edit.range.start, edit.range.end)));
        for edit in accepted {
            if valid_edit(&next, file_id, &edit) {
                next.replace_range(edit.range.to_usize_range(), &edit.replacement);
            }
        }
        let diagnostics = lint_fn(&next);
        let errors = |ds: &[Diagnostic]| {
            ds.iter()
                .filter(|d| {
                    d.is_error()
                        && matches!(
                            d.category,
                            DiagnosticCategory::Lex | DiagnosticCategory::Syntax
                        )
                })
                .count()
        };
        if errors(&diagnostics) > errors(&remaining_diagnostics) {
            break;
        }
        passes += 1;
        applied_fixes += pass_applied;
        current = next;
        remaining_diagnostics = diagnostics;
    }

    FixOutcome {
        output: current,
        applied_fixes,
        passes,
        remaining_diagnostics,
    }
}

fn valid_edit(source: &str, file_id: FileId, edit: &TextEdit) -> bool {
    if edit.file_id != file_id {
        return false;
    }
    let start = edit.range.start as usize;
    let end = edit.range.end as usize;
    start <= end
        && end <= source.len()
        && source.is_char_boundary(start)
        && source.is_char_boundary(end)
}

fn edits_conflict(a: &TextEdit, b: &TextEdit) -> bool {
    (a.range.start < b.range.end && b.range.start < a.range.end)
        || (a.range.start == b.range.start && a.range.is_empty() && b.range.is_empty())
}
