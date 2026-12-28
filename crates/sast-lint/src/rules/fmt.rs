use crate::{RuleMeta, engine::LintContext, formatter::pass::rule_edits};
use sast_source::{Fix, FixApplicability, TextRange, TextSpan};

pub fn check(meta: &'static RuleMeta, ctx: &mut LintContext<'_>) {
    if meta.id == "FMT502" {
        let limit = ctx.config.style.line_length;
        for (start, line, _) in crate::formatter::pass::lines(ctx.input.source) {
            let content = line.trim_end_matches('\r');
            let guards = ctx.format_guards();
            if guards.off_at(start as u32) {
                continue;
            }
            if let Some((i, _)) = content
                .char_indices()
                .skip(limit)
                .find(|(i, _)| !guards.excluded_at((start + i) as u32))
            {
                ctx.report(
                    meta,
                    TextSpan::raw(
                        ctx.input.file_id,
                        TextRange::new((start + i) as u32, (start + content.len()) as u32),
                    ),
                    meta.summary,
                );
            }
        }
        return;
    }
    for edit in rule_edits(ctx, meta.id) {
        ctx.report_with_fix(
            meta,
            TextSpan::raw(edit.file_id, edit.range),
            meta.summary,
            Fix {
                message: meta.summary.into(),
                applicability: FixApplicability::Safe,
                edits: vec![edit],
            },
        );
    }
}
