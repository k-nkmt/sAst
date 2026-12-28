use std::collections::{BTreeMap, BTreeSet};

use sast_syntax::{SpecialVarList, VarListItem, VarListTypeFilter};

const MAX_NUMBERED_RANGE_EXPANSION: u64 = 10_000;

#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Hash)]
pub enum ColumnType {
    Numeric,
    Character,
    #[default]
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ColumnSchema {
    pub name: String,
    pub normalized: String,
    pub ty: ColumnType,
}

impl ColumnSchema {
    pub fn new(name: impl Into<String>, ty: ColumnType) -> Self {
        let name = name.into();
        let normalized = name.to_ascii_lowercase();
        Self {
            name,
            normalized,
            ty,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatasetSchema {
    pub name: String,
    pub normalized: String,
    pub columns: Vec<ColumnSchema>,
}

impl DatasetSchema {
    pub fn new(name: impl Into<String>, columns: Vec<ColumnSchema>) -> Self {
        let name = name.into();
        let normalized = normalize_dataset_name(&name);
        Self {
            name,
            normalized,
            columns,
        }
    }

    pub fn column(&self, name: &str) -> Option<&ColumnSchema> {
        let normalized = name.to_ascii_lowercase();
        self.columns
            .iter()
            .find(|column| column.normalized == normalized)
    }

    pub fn column_index(&self, name: &str) -> Option<usize> {
        let normalized = name.to_ascii_lowercase();
        self.columns
            .iter()
            .position(|column| column.normalized == normalized)
    }

    pub fn columns_in_order(&self) -> &[ColumnSchema] {
        &self.columns
    }
}

pub fn normalize_dataset_name(name: &str) -> String {
    name.to_ascii_lowercase()
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SchemaCatalog {
    datasets: BTreeMap<String, DatasetSchema>,
}

impl SchemaCatalog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, schema: DatasetSchema) {
        self.datasets.insert(schema.normalized.clone(), schema);
    }

    pub fn get(&self, name: &str) -> Option<&DatasetSchema> {
        let normalized = normalize_dataset_name(name);
        if let Some(schema) = self.datasets.get(&normalized) {
            return Some(schema);
        }
        if let Some(without_work) = normalized.strip_prefix("work.") {
            return self.datasets.get(without_work);
        }
        self.datasets.get(&format!("work.{normalized}"))
    }

    pub fn is_empty(&self) -> bool {
        self.datasets.is_empty()
    }

    pub fn len(&self) -> usize {
        self.datasets.len()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExpandedVarList {
    pub resolved: Vec<String>,
    pub unresolved: Vec<VarListItem>,
}

pub fn expand_var_list(items: &[VarListItem], schema: Option<&DatasetSchema>) -> ExpandedVarList {
    let mut resolved = Vec::new();
    let mut seen = BTreeSet::new();
    let mut unresolved = Vec::new();

    let mut push_resolved = |name: String| {
        if seen.insert(name.clone()) {
            resolved.push(name);
        }
    };

    for item in items {
        match item {
            VarListItem::Single(ident) => push_resolved(ident.normalized.clone()),
            VarListItem::NumberedRange { start, end, .. } => {
                match expand_numbered_range(&start.normalized, &end.normalized) {
                    Some(names) => {
                        for name in names {
                            push_resolved(name);
                        }
                    }
                    None => unresolved.push(item.clone()),
                }
            }
            VarListItem::NameRange {
                start,
                end,
                type_filter,
                ..
            } => {
                let expansion = schema.and_then(|schema| {
                    let start_index = schema.column_index(&start.normalized)?;
                    let end_index = schema.column_index(&end.normalized)?;
                    let first = start_index.min(end_index);
                    let last = start_index.max(end_index);
                    Some(
                        schema.columns_in_order()[first..=last]
                            .iter()
                            .filter(|column| match type_filter {
                                Some(VarListTypeFilter::Numeric) => {
                                    column.ty == ColumnType::Numeric
                                }
                                Some(VarListTypeFilter::Character) => {
                                    column.ty == ColumnType::Character
                                }
                                None => true,
                            })
                            .map(|column| column.normalized.clone())
                            .collect::<Vec<_>>(),
                    )
                });
                if let Some(names) = expansion {
                    for name in names {
                        push_resolved(name);
                    }
                } else {
                    unresolved.push(item.clone());
                }
            }
            VarListItem::Prefix { prefix, .. } => {
                if let Some(schema) = schema {
                    for column in schema
                        .columns_in_order()
                        .iter()
                        .filter(|column| column.normalized.starts_with(&prefix.normalized))
                    {
                        push_resolved(column.normalized.clone());
                    }
                } else {
                    unresolved.push(item.clone());
                }
            }
            VarListItem::Special { kind, .. } => {
                if let Some(schema) = schema {
                    for column in schema
                        .columns_in_order()
                        .iter()
                        .filter(|column| match kind {
                            SpecialVarList::All => true,
                            SpecialVarList::Numeric => column.ty == ColumnType::Numeric,
                            SpecialVarList::Character => column.ty == ColumnType::Character,
                        })
                    {
                        push_resolved(column.normalized.clone());
                    }
                } else {
                    unresolved.push(item.clone());
                }
            }
        }
    }

    ExpandedVarList {
        resolved,
        unresolved,
    }
}

fn expand_numbered_range(start: &str, end: &str) -> Option<Vec<String>> {
    let (start_prefix, start_digits) = split_trailing_ascii_digits(start)?;
    let (end_prefix, end_digits) = split_trailing_ascii_digits(end)?;
    if start_prefix != end_prefix {
        return None;
    }
    let start_number = start_digits.parse::<u64>().ok()?;
    let end_number = end_digits.parse::<u64>().ok()?;
    if start_number > end_number {
        return None;
    }
    let count = end_number.checked_sub(start_number)?.checked_add(1)?;
    if count > MAX_NUMBERED_RANGE_EXPANSION {
        return None;
    }
    let width = start_digits.len().max(end_digits.len());
    Some(
        (start_number..=end_number)
            .map(|number| format!("{start_prefix}{number:0width$}"))
            .collect(),
    )
}

fn split_trailing_ascii_digits(name: &str) -> Option<(&str, &str)> {
    let digit_start = name
        .char_indices()
        .rev()
        .find_map(|(index, ch)| (!ch.is_ascii_digit()).then_some(index + ch.len_utf8()))
        .unwrap_or(0);
    let (prefix, digits) = name.split_at(digit_start);
    if digits.is_empty() || prefix.is_empty() {
        return None;
    }
    Some((prefix, digits))
}
