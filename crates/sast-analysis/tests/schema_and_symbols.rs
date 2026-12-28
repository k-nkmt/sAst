use sast_analysis::{
    ColumnSchema, ColumnType, DatasetSchema, SchemaCatalog, SymbolOrigin, SymbolTable,
    expand_var_list,
};
use sast_source::{FileId, TextRange, TextSpan};
use sast_syntax::ast::Ident;
use sast_syntax::{SpecialVarList, VarListItem, VarListTypeFilter};

fn span(start: u32) -> TextSpan {
    TextSpan::raw(FileId(0), TextRange::new(start, start + 1))
}

fn ident(name: &str) -> Ident {
    Ident {
        raw: name.to_string(),
        normalized: name.to_ascii_lowercase(),
        span: span(0),
    }
}

fn single(name: &str) -> VarListItem {
    VarListItem::Single(ident(name))
}

fn numbered(start: &str, end: &str) -> VarListItem {
    VarListItem::NumberedRange {
        start: ident(start),
        end: ident(end),
        span: span(0),
    }
}

fn name_range(start: &str, end: &str, type_filter: Option<VarListTypeFilter>) -> VarListItem {
    VarListItem::NameRange {
        start: ident(start),
        end: ident(end),
        type_filter,
        span: span(0),
    }
}

fn prefix(name: &str) -> VarListItem {
    VarListItem::Prefix {
        prefix: ident(name),
        span: span(0),
    }
}

fn special(kind: SpecialVarList) -> VarListItem {
    VarListItem::Special {
        kind,
        raw: "special".to_string(),
        span: span(0),
    }
}

fn schema() -> DatasetSchema {
    DatasetSchema::new(
        "SALES",
        vec![
            ColumnSchema::new("A", ColumnType::Numeric),
            ColumnSchema::new("B", ColumnType::Character),
            ColumnSchema::new("C", ColumnType::Numeric),
            ColumnSchema::new("D", ColumnType::Character),
            ColumnSchema::new("score1", ColumnType::Numeric),
            ColumnSchema::new("score2", ColumnType::Character),
        ],
    )
}

#[test]
fn schema_catalog_lookup_is_case_insensitive_and_handles_work_fallback() {
    let mut catalog = SchemaCatalog::new();
    assert!(catalog.is_empty());
    catalog.insert(schema());
    assert_eq!(catalog.len(), 1);

    for name in ["sales", "SALES", "work.sales", "WORK.SALES"] {
        let dataset = catalog.get(name).expect("dataset lookup");
        assert_eq!(dataset.name, "SALES");
        assert_eq!(dataset.column("c").expect("column").ty, ColumnType::Numeric);
        assert_eq!(
            dataset.column("B").expect("column").ty,
            ColumnType::Character
        );
        assert_eq!(dataset.column_index("D"), Some(3));
    }
    assert!(catalog.get("missing").is_none());
    assert!(catalog.get("work.missing").is_none());
}

#[test]
fn schema_catalog_exact_match_wins_over_work_fallback() {
    let mut catalog = SchemaCatalog::new();
    catalog.insert(DatasetSchema::new(
        "sales",
        vec![ColumnSchema::new("plain", ColumnType::Numeric)],
    ));
    catalog.insert(DatasetSchema::new(
        "work.sales",
        vec![ColumnSchema::new("workcol", ColumnType::Numeric)],
    ));
    assert_eq!(
        catalog
            .get("sales")
            .expect("exact")
            .column("plain")
            .unwrap()
            .name,
        "plain"
    );
    assert_eq!(
        catalog
            .get("work.sales")
            .expect("exact work")
            .column("workcol")
            .unwrap()
            .name,
        "workcol"
    );
}

#[test]
fn numbered_ranges_expand_without_schema_and_preserve_zero_padding() {
    let result = expand_var_list(&[numbered("a1", "a3")], None);
    assert_eq!(result.resolved, ["a1", "a2", "a3"]);
    assert!(result.unresolved.is_empty());

    let result = expand_var_list(&[numbered("x01", "x03")], None);
    assert_eq!(result.resolved, ["x01", "x02", "x03"]);
    assert!(result.unresolved.is_empty());
}

#[test]
fn numbered_range_invalid_descending_mismatched_and_huge_ranges_are_unresolved() {
    for item in [
        numbered("a3", "a1"),
        numbered("a1", "b2"),
        numbered("a", "a3"),
        numbered("a1", "a10001"),
        numbered("a999999999999999999999999", "a1000000000000000000000000"),
    ] {
        let result = expand_var_list(std::slice::from_ref(&item), None);
        assert!(result.resolved.is_empty(), "{item:?}");
        assert_eq!(result.unresolved, vec![item]);
    }
}

#[test]
fn schema_backed_name_ranges_prefixes_and_special_lists_expand_in_column_order() {
    let schema = schema();
    let result = expand_var_list(&[name_range("a", "d", None)], Some(&schema));
    assert_eq!(result.resolved, ["a", "b", "c", "d"]);
    assert!(result.unresolved.is_empty());

    let result = expand_var_list(
        &[name_range("a", "d", Some(VarListTypeFilter::Numeric))],
        Some(&schema),
    );
    assert_eq!(result.resolved, ["a", "c"]);

    let result = expand_var_list(
        &[name_range("a", "d", Some(VarListTypeFilter::Character))],
        Some(&schema),
    );
    assert_eq!(result.resolved, ["b", "d"]);

    let result = expand_var_list(
        &[name_range("d", "a", Some(VarListTypeFilter::Numeric))],
        Some(&schema),
    );
    assert_eq!(result.resolved, ["a", "c"]);

    let result = expand_var_list(&[prefix("score")], Some(&schema));
    assert_eq!(result.resolved, ["score1", "score2"]);

    let result = expand_var_list(&[special(SpecialVarList::All)], Some(&schema));
    assert_eq!(result.resolved, ["a", "b", "c", "d", "score1", "score2"]);

    let result = expand_var_list(&[special(SpecialVarList::Numeric)], Some(&schema));
    assert_eq!(result.resolved, ["a", "c", "score1"]);

    let result = expand_var_list(&[special(SpecialVarList::Character)], Some(&schema));
    assert_eq!(result.resolved, ["b", "d", "score2"]);
}

#[test]
fn schema_dependent_items_are_unresolved_without_schema_or_missing_endpoints() {
    let schema = schema();
    for (item, maybe_schema) in [
        (name_range("a", "d", None), None),
        (prefix("score"), None),
        (special(SpecialVarList::All), None),
        (name_range("missing", "d", None), Some(&schema)),
        (name_range("a", "missing", None), Some(&schema)),
    ] {
        let result = expand_var_list(std::slice::from_ref(&item), maybe_schema);
        assert!(result.resolved.is_empty(), "{item:?}");
        assert_eq!(result.unresolved, vec![item]);
    }
}

#[test]
fn expand_var_list_deduplicates_resolved_names_preserving_first_seen_order() {
    let schema = schema();
    let result = expand_var_list(
        &[
            single("b"),
            name_range("a", "d", None),
            special(SpecialVarList::Numeric),
            single("b"),
        ],
        Some(&schema),
    );
    assert_eq!(result.resolved, ["b", "a", "c", "d", "score1"]);
    assert!(result.unresolved.is_empty());
}

#[test]
fn symbol_table_merges_names_case_insensitively() {
    let mut table = SymbolTable::new();
    table.record_def(
        "Amount",
        SymbolOrigin::Assigned,
        ColumnType::Numeric,
        span(1),
    );
    table.record_read("amount", span(2));
    assert_eq!(table.len(), 1);
    let symbol = table.get("AMOUNT").expect("symbol");
    assert_eq!(symbol.name, "Amount");
    assert_eq!(symbol.normalized, "amount");
    assert_eq!(symbol.defs.len(), 1);
    assert_eq!(symbol.reads.len(), 1);
    assert!(!symbol.read_before_def);
}

#[test]
fn input_column_assignment_is_reassigned_but_not_read_before_def() {
    let mut table = SymbolTable::new();
    table.register_input_column(&ColumnSchema::new("Amount", ColumnType::Numeric));
    table.record_read("amount", span(1));
    table.record_def(
        "amount",
        SymbolOrigin::Assigned,
        ColumnType::Numeric,
        span(2),
    );
    let symbol = table.get("amount").expect("symbol");
    assert_eq!(symbol.origin, SymbolOrigin::InputDataset);
    assert!(symbol.reassigned);
    assert!(!symbol.read_before_def);
    assert_eq!(symbol.ty, ColumnType::Numeric);
    assert!(table.uninitialized_reads().next().is_none());
    assert_eq!(
        table
            .reassigned_vars()
            .map(|symbol| symbol.normalized.as_str())
            .collect::<Vec<_>>(),
        ["amount"]
    );
}

#[test]
fn read_before_assignment_is_flagged_until_definition() {
    let mut table = SymbolTable::new();
    table.record_read("Amount", span(1));
    assert!(table.get("amount").expect("symbol").read_before_def);
    table.record_def(
        "amount",
        SymbolOrigin::Assigned,
        ColumnType::Numeric,
        span(2),
    );
    let symbol = table.get("amount").expect("symbol");
    assert!(symbol.read_before_def);
    assert!(!symbol.reassigned);
    assert_eq!(symbol.origin, SymbolOrigin::Assigned);
    assert_eq!(symbol.first_def, Some(span(2)));
    assert_eq!(
        table
            .uninitialized_reads()
            .map(|symbol| symbol.normalized.as_str())
            .collect::<Vec<_>>(),
        ["amount"]
    );
}

#[test]
fn automatic_variables_are_never_read_before_def() {
    let mut table = SymbolTable::new();
    table.record_read("_N_", span(1));
    table.record_read("_error_", span(2));
    assert_eq!(table.len(), 2);
    assert!(table.uninitialized_reads().next().is_none());
    assert_eq!(
        table.get("_n_").expect("_n_").origin,
        SymbolOrigin::Automatic
    );
    assert_eq!(
        table.get("_ERROR_").expect("_error_").origin,
        SymbolOrigin::Automatic
    );
}

#[test]
fn multiple_writes_are_reassigned_and_unused_assigned_query_filters_reads() {
    let mut table = SymbolTable::new();
    table.record_def("x", SymbolOrigin::Assigned, ColumnType::Numeric, span(1));
    table.record_def("x", SymbolOrigin::Assigned, ColumnType::Numeric, span(2));
    table.record_def("i", SymbolOrigin::LoopVar, ColumnType::Numeric, span(3));
    table.record_def("r", SymbolOrigin::Retained, ColumnType::Numeric, span(4));
    table.record_def("used", SymbolOrigin::Assigned, ColumnType::Numeric, span(5));
    table.record_read("used", span(6));

    assert!(table.get("x").expect("x").reassigned);
    let unused: Vec<_> = table
        .unused_assigned()
        .map(|symbol| symbol.normalized.as_str())
        .collect();
    assert_eq!(unused, ["i", "r", "x"]);
}
