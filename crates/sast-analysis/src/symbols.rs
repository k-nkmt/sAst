use std::collections::BTreeMap;

use sast_source::TextSpan;

use crate::schema::{ColumnSchema, ColumnType};

#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
pub enum SymbolOrigin {
    InputDataset,
    Automatic,
    InOption,
    EndOption,
    IndsnameOption,
    Array,
    FirstLast,
    Assigned,
    Retained,
    LoopVar,
    Renamed,
    ReferencedOnly,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SymbolInfo {
    pub name: String,
    pub normalized: String,
    pub ty: ColumnType,
    pub origin: SymbolOrigin,
    pub first_def: Option<TextSpan>,
    pub defs: Vec<TextSpan>,
    pub reads: Vec<TextSpan>,
    pub reassigned: bool,
    pub read_before_def: bool,
    pub is_array: bool,
}

impl SymbolInfo {
    fn new(raw_name: &str, origin: SymbolOrigin) -> Self {
        Self {
            name: raw_name.to_string(),
            normalized: SymbolTable::normalize_key(raw_name),
            ty: ColumnType::Unknown,
            origin,
            first_def: None,
            defs: Vec::new(),
            reads: Vec::new(),
            reassigned: false,
            read_before_def: false,
            is_array: false,
        }
    }

    fn has_definition(&self) -> bool {
        self.first_def.is_some()
            || !self.defs.is_empty()
            || matches!(
                self.origin,
                SymbolOrigin::InputDataset | SymbolOrigin::Automatic
            )
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SymbolTable {
    symbols: BTreeMap<String, SymbolInfo>,
}

impl SymbolTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn normalize_key(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    pub fn is_automatic_var(normalized: &str) -> bool {
        matches!(normalized.to_ascii_lowercase().as_str(), "_n_" | "_error_")
    }

    pub fn get(&self, name: &str) -> Option<&SymbolInfo> {
        self.symbols.get(&Self::normalize_key(name))
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut SymbolInfo> {
        self.symbols.get_mut(&Self::normalize_key(name))
    }

    pub fn iter(&self) -> impl Iterator<Item = &SymbolInfo> {
        self.symbols.values()
    }

    pub fn len(&self) -> usize {
        self.symbols.len()
    }

    pub fn is_empty(&self) -> bool {
        self.symbols.is_empty()
    }

    pub fn register_input_column(&mut self, column: &ColumnSchema) {
        let key = Self::normalize_key(&column.name);
        self.symbols.entry(key).or_insert_with(|| {
            let mut symbol = SymbolInfo::new(&column.name, SymbolOrigin::InputDataset);
            symbol.normalized = column.normalized.clone();
            symbol.ty = column.ty;
            symbol
        });
    }

    pub fn record_def(
        &mut self,
        raw_name: &str,
        origin: SymbolOrigin,
        ty: ColumnType,
        span: TextSpan,
    ) {
        let key = Self::normalize_key(raw_name);
        let automatic = Self::is_automatic_var(&key);
        let origin = if automatic {
            SymbolOrigin::Automatic
        } else {
            origin
        };
        let symbol = self
            .symbols
            .entry(key)
            .or_insert_with(|| SymbolInfo::new(raw_name, origin));

        let was_input = symbol.origin == SymbolOrigin::InputDataset;
        let had_prior_write = !symbol.defs.is_empty();
        if symbol.origin == SymbolOrigin::ReferencedOnly && origin != SymbolOrigin::ReferencedOnly {
            symbol.origin = origin;
        }
        if automatic {
            symbol.origin = SymbolOrigin::Automatic;
        }
        if symbol.first_def.is_none() {
            symbol.first_def = Some(span);
        }
        symbol.defs.push(span);
        symbol.reassigned |= was_input || had_prior_write;
        if symbol.ty == ColumnType::Unknown && ty != ColumnType::Unknown {
            symbol.ty = ty;
        }
        if origin == SymbolOrigin::Array {
            symbol.is_array = true;
        }
    }

    pub fn record_read(&mut self, raw_name: &str, span: TextSpan) {
        let key = Self::normalize_key(raw_name);
        let automatic = Self::is_automatic_var(&key);
        let origin = if automatic {
            SymbolOrigin::Automatic
        } else {
            SymbolOrigin::ReferencedOnly
        };
        let symbol = self
            .symbols
            .entry(key)
            .or_insert_with(|| SymbolInfo::new(raw_name, origin));
        if automatic {
            symbol.origin = SymbolOrigin::Automatic;
        }
        if !symbol.has_definition() {
            symbol.read_before_def = true;
        }
        symbol.reads.push(span);
    }

    pub fn uninitialized_reads(&self) -> impl Iterator<Item = &SymbolInfo> {
        self.symbols
            .values()
            .filter(|symbol| symbol.read_before_def)
    }

    pub fn reassigned_vars(&self) -> impl Iterator<Item = &SymbolInfo> {
        self.symbols.values().filter(|symbol| symbol.reassigned)
    }

    pub fn unused_assigned(&self) -> impl Iterator<Item = &SymbolInfo> {
        self.symbols.values().filter(|symbol| {
            symbol.reads.is_empty()
                && matches!(
                    symbol.origin,
                    SymbolOrigin::Assigned | SymbolOrigin::Retained | SymbolOrigin::LoopVar
                )
        })
    }
}
