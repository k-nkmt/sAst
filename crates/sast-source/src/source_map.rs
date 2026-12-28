use std::collections::HashSet;

use crate::{Diagnostic, ExpansionId, FileId, Label, TextRange, TextSpan};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum ExpansionKind {
    VarRef,
    MacroCall,
    Include,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ExpansionRecord {
    pub id: ExpansionId,
    pub kind: ExpansionKind,
    pub call_site: TextSpan,
    pub def_site: Option<TextSpan>,
    pub macro_name: Option<String>,
    pub parent: Option<ExpansionId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct ExpandedSegment {
    pub expanded_range: TextRange,
    pub origin_span: TextSpan,
    pub linear: bool,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct MappedSpan {
    pub span: TextSpan,
    pub touched_expansion: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SpanOrigin {
    pub origin_span: TextSpan,
    pub macro_stack: Vec<String>,
    pub root_call_site: Option<TextSpan>,
    pub touched_vars: Vec<String>,
    pub touched_macros: Vec<String>,
}

impl SpanOrigin {
    pub fn format_compact_macro(&self) -> Option<String> {
        if self.macro_stack.is_empty() {
            return None;
        }
        Some(
            self.macro_stack
                .iter()
                .rev()
                .map(|name| format!("%{name}"))
                .collect::<Vec<_>>()
                .join(" < "),
        )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SourceMap {
    records: Vec<ExpansionRecord>,
    segments: Vec<ExpandedSegment>,
}

impl SourceMap {
    pub fn empty() -> Self {
        Self {
            records: Vec::new(),
            segments: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn records(&self) -> &[ExpansionRecord] {
        &self.records
    }

    pub fn segments(&self) -> &[ExpandedSegment] {
        &self.segments
    }

    pub fn push(
        &mut self,
        call_site: TextSpan,
        def_site: Option<TextSpan>,
        macro_name: Option<String>,
        parent: Option<ExpansionId>,
    ) -> ExpansionId {
        self.push_expansion(
            ExpansionKind::MacroCall,
            call_site,
            def_site,
            macro_name,
            parent,
        )
    }

    pub fn push_expansion(
        &mut self,
        kind: ExpansionKind,
        call_site: TextSpan,
        def_site: Option<TextSpan>,
        macro_name: Option<String>,
        parent: Option<ExpansionId>,
    ) -> ExpansionId {
        let id = ExpansionId(self.records.len() as u32);
        self.records.push(ExpansionRecord {
            id,
            kind,
            call_site,
            def_site,
            macro_name,
            parent,
        });
        id
    }

    pub fn push_segment(&mut self, expanded_range: TextRange, origin_span: TextSpan, linear: bool) {
        if expanded_range.is_empty() {
            return;
        }
        if let Some(last) = self.segments.last_mut()
            && last.linear
            && linear
            && last.expanded_range.end == expanded_range.start
            && last.origin_span.file_id == origin_span.file_id
            && last.origin_span.expansion == origin_span.expansion
            && last.origin_span.range.end == origin_span.range.start
        {
            last.expanded_range.end = expanded_range.end;
            last.origin_span.range.end = origin_span.range.end;
            return;
        }
        self.segments.push(ExpandedSegment {
            expanded_range,
            origin_span,
            linear,
        });
    }

    pub fn get(&self, expansion_id: ExpansionId) -> Option<&ExpansionRecord> {
        self.records.get(expansion_id.0 as usize)
    }

    pub fn trace_origin(&self, span: TextSpan) -> Vec<&ExpansionRecord> {
        let mut result = Vec::new();
        let mut seen = HashSet::new();
        let mut current = span.expansion;

        while let Some(expansion_id) = current {
            if !seen.insert(expansion_id) {
                break;
            }
            let Some(record) = self.get(expansion_id) else {
                break;
            };
            result.push(record);
            current = record.parent;
        }

        result
    }

    pub fn map_range(&self, expanded_range: TextRange) -> Option<MappedSpan> {
        if expanded_range.is_empty() {
            let index = self.segment_index_for_empty(expanded_range.start)?;
            let segment = &self.segments[index];
            return Some(self.map_empty_in_segment(segment, expanded_range.start));
        }

        let start_index = self.segment_index_containing(expanded_range.start)?;
        let end_position = expanded_range.end.saturating_sub(1);
        let end_index = self.segment_index_containing(end_position)?;
        let start_segment = &self.segments[start_index];
        let end_segment = &self.segments[end_index];

        if start_index == end_index {
            let span = if start_segment.linear {
                let start = self.project_linear_position(start_segment, expanded_range.start);
                let end = self.project_linear_end(start_segment, end_position);
                TextSpan {
                    file_id: start_segment.origin_span.file_id,
                    range: TextRange::new(start, end),
                    expansion: start_segment.origin_span.expansion,
                }
            } else {
                start_segment.origin_span
            };
            return Some(MappedSpan {
                span,
                touched_expansion: start_segment.origin_span.expansion.is_some(),
            });
        }

        let start_span = self.project_boundary_point(start_segment, expanded_range.start, false);
        let end_span = self.project_boundary_point(end_segment, end_position, true);
        let mut touched_expansion = false;
        let mut first_expansion = None;
        for segment in &self.segments[start_index..=end_index] {
            if segment.expanded_range.start < expanded_range.end
                && expanded_range.start < segment.expanded_range.end
                && let Some(expansion) = segment.origin_span.expansion
            {
                touched_expansion = true;
                if first_expansion.is_none() {
                    first_expansion = Some(expansion);
                }
            }
        }

        if start_span.file_id == end_span.file_id {
            return Some(MappedSpan {
                span: TextSpan {
                    file_id: start_span.file_id,
                    range: start_span.range.cover(end_span.range),
                    expansion: first_expansion,
                },
                touched_expansion,
            });
        }
        Some(MappedSpan {
            span: start_span,
            touched_expansion,
        })
    }

    pub fn resolve_origin(&self, expanded_range: TextRange) -> Option<SpanOrigin> {
        let mapped = self.map_range(expanded_range)?;
        let overlapping_segments: Vec<&ExpandedSegment> = if expanded_range.is_empty() {
            let index = self.segment_index_for_empty(expanded_range.start)?;
            vec![&self.segments[index]]
        } else {
            let start_index = self.segment_index_containing(expanded_range.start)?;
            let end_index = self.segment_index_containing(expanded_range.end.saturating_sub(1))?;
            self.segments[start_index..=end_index]
                .iter()
                .filter(|segment| {
                    segment.expanded_range.start < expanded_range.end
                        && expanded_range.start < segment.expanded_range.end
                })
                .collect()
        };

        let mut touched_vars = Vec::new();
        let mut touched_macros = Vec::new();
        let mut common_chain: Option<Vec<(ExpansionId, String)>> = None;

        for segment in overlapping_segments {
            let trace = self.trace_origin(segment.origin_span);
            let seg_macro_chain: Vec<(ExpansionId, String)> = trace
                .iter()
                .rev()
                .filter(|record| record.kind == ExpansionKind::MacroCall)
                .map(|record| (record.id, record.macro_name.clone().unwrap_or_default()))
                .collect();

            for record in trace.iter().rev() {
                let Some(name) = record.macro_name.as_ref() else {
                    continue;
                };
                let touched = match record.kind {
                    ExpansionKind::VarRef => &mut touched_vars,
                    ExpansionKind::MacroCall => &mut touched_macros,
                    ExpansionKind::Include => continue,
                };
                if !touched.contains(name) {
                    touched.push(name.clone());
                }
            }

            match &mut common_chain {
                None => common_chain = Some(seg_macro_chain),
                Some(existing) => {
                    let common_len = existing
                        .iter()
                        .zip(&seg_macro_chain)
                        .take_while(|((left_id, _), (right_id, _))| left_id == right_id)
                        .count();
                    existing.truncate(common_len);
                }
            }
        }

        let common_chain = common_chain.unwrap_or_default();
        let macro_stack = common_chain.iter().map(|(_, name)| name.clone()).collect();
        let root_call_site = if let Some((outer_id, _)) = common_chain.first() {
            self.get(*outer_id).map(|record| record.call_site)
        } else {
            self.trace_origin(mapped.span)
                .into_iter()
                .rev()
                .find(|record| record.kind == ExpansionKind::Include)
                .map(|record| record.call_site)
        };

        Some(SpanOrigin {
            origin_span: mapped.span,
            macro_stack,
            root_call_site,
            touched_vars,
            touched_macros,
        })
    }

    /// Keep changed positions as secondary labels alongside the source locations.
    /// Parse the expanded text with its own FileId and register both texts for rendering.
    pub fn remap_diagnostic_with_expanded_labels(&self, diagnostic: &Diagnostic) -> Diagnostic {
        self.remap_labels(diagnostic, true)
    }

    pub fn remap_diagnostic(&self, diagnostic: &Diagnostic) -> Diagnostic {
        self.remap_labels(diagnostic, false)
    }

    fn remap_labels(&self, diagnostic: &Diagnostic, keep_expanded: bool) -> Diagnostic {
        if self.segments.is_empty() {
            return diagnostic.clone();
        }

        let mut remapped = diagnostic.clone();
        let mut labels = Vec::with_capacity(diagnostic.labels.len());
        let mut any_expanded = false;
        for label in &diagnostic.labels {
            let (span, touched_expansion) = self
                .map_diagnostic_range(label.span.range)
                .map(|mapped| (mapped.span, mapped.touched_expansion))
                .unwrap_or((label.span, false));
            any_expanded |= touched_expansion;
            labels.push(Label {
                style: label.style,
                span,
                message: label.message.clone(),
            });
        }
        remapped.labels = labels;

        let mut label_keys = HashSet::new();
        let mut span_keys = HashSet::new();
        for label in &remapped.labels {
            label_keys.insert(label_key(label.span, &label.message));
            span_keys.insert(span_key(label.span));
        }
        let mut notes_seen: HashSet<String> = remapped.notes.iter().cloned().collect();

        let remapped_labels = remapped.labels.clone();
        for label in &remapped_labels {
            if label.span.expansion.is_none() {
                continue;
            }
            for record in self.trace_origin(label.span) {
                let name = record.macro_name.as_deref().unwrap_or("?");
                match record.kind {
                    ExpansionKind::VarRef => {
                        if let Some(def_site) = record.def_site {
                            push_secondary_label(
                                &mut remapped.labels,
                                &mut label_keys,
                                &mut span_keys,
                                def_site,
                                format!("macro variable `{name}` defined here"),
                            );
                        } else {
                            let note =
                                format!("macro variable `{name}` came from initial MacroTable");
                            if notes_seen.insert(note.clone()) {
                                remapped.notes.push(note);
                            }
                        }
                        if !span_keys.contains(&span_key(record.call_site)) {
                            push_secondary_label(
                                &mut remapped.labels,
                                &mut label_keys,
                                &mut span_keys,
                                record.call_site,
                                format!("expanded from macro variable `{name}`"),
                            );
                        }
                    }
                    ExpansionKind::MacroCall => {
                        push_secondary_label(
                            &mut remapped.labels,
                            &mut label_keys,
                            &mut span_keys,
                            record.call_site,
                            format!("in this expansion of macro `%{name}`"),
                        );
                        if let Some(def_site) = record.def_site {
                            for provenance in self.trace_origin(def_site) {
                                if provenance.kind == ExpansionKind::Include {
                                    let message = provenance.macro_name.as_deref().map_or_else(
                                        || "included from here".to_string(),
                                        |include_name| {
                                            format!("included `{include_name}` from here")
                                        },
                                    );
                                    push_secondary_label(
                                        &mut remapped.labels,
                                        &mut label_keys,
                                        &mut span_keys,
                                        provenance.call_site,
                                        message,
                                    );
                                }
                            }
                        }
                    }
                    ExpansionKind::Include => {
                        let message = if record.macro_name.is_some() {
                            format!("included `{name}` from here")
                        } else {
                            "included from here".to_string()
                        };
                        push_secondary_label(
                            &mut remapped.labels,
                            &mut label_keys,
                            &mut span_keys,
                            record.call_site,
                            message,
                        );
                    }
                }
            }
        }

        if keep_expanded {
            for (label, original) in diagnostic.labels.iter().zip(&remapped_labels) {
                if original.span.file_id != label.span.file_id
                    || original.span.range != label.span.range
                {
                    remapped
                        .labels
                        .push(Label::secondary(label.span, "in expanded source"));
                }
            }
        }

        if any_expanded {
            remapped.origin = crate::DiagnosticOrigin::Expanded;
            remapped.fixes.clear();
        }
        remapped
    }

    fn map_diagnostic_range(&self, expanded_range: TextRange) -> Option<MappedSpan> {
        if !expanded_range.is_empty()
            && let Some(index) = self.segment_index_at_or_before(expanded_range.start)
            && index > 0
            && self.segments[index].expanded_range.start == expanded_range.start
        {
            let previous = &self.segments[index - 1];
            if previous.expanded_range.end == expanded_range.start
                && !previous.linear
                && previous.origin_span.expansion.is_some()
            {
                return Some(MappedSpan {
                    span: previous.origin_span,
                    touched_expansion: true,
                });
            }
        }
        self.map_range(expanded_range)
    }

    fn segment_index_at_or_before(&self, offset: u32) -> Option<usize> {
        let index = self
            .segments
            .partition_point(|segment| segment.expanded_range.start <= offset);
        index.checked_sub(1)
    }

    fn segment_index_containing(&self, offset: u32) -> Option<usize> {
        let index = self.segment_index_at_or_before(offset)?;
        self.segments[index]
            .expanded_range
            .contains(offset)
            .then_some(index)
    }

    fn segment_index_for_empty(&self, offset: u32) -> Option<usize> {
        let index = self.segment_index_at_or_before(offset)?;
        if self.segments[index].expanded_range.start == offset && index > 0 {
            Some(index - 1)
        } else {
            Some(index)
        }
    }

    fn project_linear_position(&self, segment: &ExpandedSegment, offset: u32) -> u32 {
        let delta = offset.saturating_sub(segment.expanded_range.start);
        segment
            .origin_span
            .range
            .start
            .saturating_add(delta)
            .min(segment.origin_span.range.end)
    }

    fn project_linear_end(&self, segment: &ExpandedSegment, inclusive_end: u32) -> u32 {
        self.project_linear_position(segment, inclusive_end)
            .saturating_add(1)
            .min(segment.origin_span.range.end)
    }

    fn project_boundary_point(
        &self,
        segment: &ExpandedSegment,
        offset: u32,
        inclusive_end: bool,
    ) -> TextSpan {
        if !segment.linear {
            return segment.origin_span;
        }
        let position = if inclusive_end {
            self.project_linear_end(segment, offset)
        } else {
            self.project_linear_position(segment, offset)
        };
        TextSpan {
            file_id: segment.origin_span.file_id,
            range: TextRange::empty(position),
            expansion: segment.origin_span.expansion,
        }
    }

    fn map_empty_in_segment(&self, segment: &ExpandedSegment, offset: u32) -> MappedSpan {
        let span = if segment.linear {
            TextSpan {
                file_id: segment.origin_span.file_id,
                range: TextRange::empty(self.project_linear_position(segment, offset)),
                expansion: segment.origin_span.expansion,
            }
        } else {
            segment.origin_span
        };
        MappedSpan {
            span,
            touched_expansion: segment.origin_span.expansion.is_some(),
        }
    }
}

fn span_key(span: TextSpan) -> (FileId, TextRange) {
    (span.file_id, span.range)
}

fn label_key(span: TextSpan, message: &str) -> (FileId, TextRange, String) {
    (span.file_id, span.range, message.to_string())
}

fn push_secondary_label(
    labels: &mut Vec<Label>,
    label_keys: &mut HashSet<(FileId, TextRange, String)>,
    span_keys: &mut HashSet<(FileId, TextRange)>,
    span: TextSpan,
    message: String,
) {
    let key = label_key(span, &message);
    if !label_keys.insert(key) {
        return;
    }
    span_keys.insert(span_key(span));
    labels.push(Label::secondary(span, message));
}
