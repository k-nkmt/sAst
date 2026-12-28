use sast_source::ScopeSpan;

use crate::ast::ProgramItem;

pub fn collect_scope_spans(program: &crate::ast::Program) -> Vec<ScopeSpan> {
    let mut spans = Vec::new();
    collect_items(&program.items, &mut spans);
    spans
}

fn collect_items(items: &[ProgramItem], spans: &mut Vec<ScopeSpan>) {
    for item in items {
        match item {
            ProgramItem::MacroDef(macro_def) => {
                let label = macro_def.name.as_ref().map_or_else(
                    || "%macro".to_string(),
                    |name| format!("%macro {}", name.raw),
                );
                spans.push(ScopeSpan {
                    range: macro_def.span.range,
                    label,
                });
                collect_items(&macro_def.body, spans);
            }
            ProgramItem::DataStep(data_step) => {
                let label = if data_step.outputs.is_empty() {
                    "data".to_string()
                } else if data_step.outputs.len() == 1 {
                    format!("data {}", data_step.outputs[0].name.raw)
                } else {
                    format!(
                        "data {} (+{})",
                        data_step.outputs[0].name.raw,
                        data_step.outputs.len() - 1
                    )
                };
                spans.push(ScopeSpan {
                    range: data_step.span.range,
                    label,
                });
            }
            ProgramItem::ProcStep(proc_step) => {
                let label = proc_step.name.as_ref().map_or_else(
                    || "proc".to_string(),
                    |name| format!("proc {}", name.normalized),
                );
                spans.push(ScopeSpan {
                    range: proc_step.span.range,
                    label,
                });
            }
            ProgramItem::MacroStmt(_)
            | ProgramItem::GlobalStmt { .. }
            | ProgramItem::Empty { .. }
            | ProgramItem::Error { .. } => {}
        }
    }
}
