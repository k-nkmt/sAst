use sast_macro::{ExpandOptions, MacroResolver, MacroTable, expand, expand_with_resolver};
use sast_source::{FileId, Severity};

fn expand_src(source: &str) -> sast_macro::ExpandResult {
    expand(
        FileId(0),
        source,
        &MacroTable::new(),
        &ExpandOptions::default(),
    )
}

fn expanded(source: &str) -> String {
    let result = expand_src(source);
    assert!(
        !result.has_errors(),
        "unexpected diagnostics for {source}: {:?}",
        result.diagnostics
    );
    result.expanded_text
}

fn assert_no_pua(result: &sast_macro::ExpandResult) {
    let is_pua = |ch: char| ('\u{E000}'..='\u{E07F}').contains(&ch);
    assert!(!result.expanded_text.chars().any(is_pua));
    for output in &result.put_outputs {
        assert!(!output.text.chars().any(is_pua));
    }
    for entry in result.macro_table.globals().values() {
        assert!(!entry.value.chars().any(is_pua));
    }
}

fn has_code(result: &sast_macro::ExpandResult, code: &str) -> bool {
    result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code == code)
}

#[test]
fn pure_string_functions_cover_the_practical_subset() {
    assert_eq!(expanded("%sysfunc(strip(  hello  ))"), "hello");
    assert_eq!(expanded("%sysfunc(trim(hello  ))"), "hello");
    assert_eq!(expanded("%sysfunc(left(  hello))"), "hello");
    assert_eq!(expanded("%sysfunc(right(  hello  ))"), "hello");
    assert_eq!(expanded("%sysfunc(compbl(a   b    c))"), "a b c");
    assert_eq!(expanded("%sysfunc(compress(a b\tc))"), "abc");
    assert_eq!(expanded("%sysfunc(compress(a-b-c, -))"), "abc");
    assert_eq!(expanded("%sysfunc(compress(abc123, , d))"), "abc");
    assert_eq!(expanded("%sysfunc(compress(abc123, , kd))"), "123");
    assert_eq!(expanded("%sysfunc(compress(AbC, b, i))"), "AC");
    assert_eq!(
        expanded("%sysfunc(tranwrd(hello world, world, SAS))"),
        "hello SAS"
    );
    assert_eq!(expanded("%sysfunc(translate(abc, xyz, abc))"), "xyz");
    assert_eq!(expanded("%sysfunc(cat(a,b,c))"), "abc");
    assert_eq!(expanded("%sysfunc(cat(a , b))"), "a  b");
    assert_eq!(expanded("%sysfunc(cats(a , b ))"), "ab");
    assert_eq!(expanded("%sysfunc(catt(a , b ))"), "a b");
    assert_eq!(expanded("%sysfunc(catx(-, a, b))"), "a-b");
    assert_eq!(expanded("%sysfunc(countw(alpha beta gamma))"), "3");
    assert_eq!(expanded("%sysfunc(countw(a:b:c, :))"), "3");
    assert_eq!(expanded("%sysfunc(countc(abracadabra, a))"), "5");
    assert_eq!(expanded("%sysfunc(find(Hello world, WORLD, i))"), "7");
    assert_eq!(expanded("%sysfunc(find(abcabc, bc, , 4))"), "5");
    assert_eq!(expanded("%sysfunc(index(alpha beta, beta))"), "7");
    assert_eq!(expanded("%sysfunc(length())"), "1");
    assert_eq!(expanded("%sysfunc(lengthn())"), "0");
    assert_eq!(expanded("%sysfunc(length( ))"), "1");
    assert_eq!(expanded("%sysfunc(lengthn( ))"), "0");
    assert_eq!(expanded("%sysfunc(length(abc  ))"), "3");
    assert_eq!(expanded("%sysfunc(upcase(hello world))"), "HELLO WORLD");
    assert_eq!(expanded("%sysfunc(lowcase(HELLO WORLD))"), "hello world");
    assert_eq!(expanded("%sysfunc(propcase(hello WORLD))"), "Hello World");
    assert_eq!(expanded("%sysfunc(substr(abcdef, 2, 3))"), "bcd");
    assert_eq!(expanded("%sysfunc(scan(alpha beta gamma, -1))"), "gamma");
    assert_eq!(expanded("%sysfunc(reverse(abc))"), "cba");
    assert_eq!(expanded("%sysfunc(repeat(ab, 2))"), "ababab");
}

#[test]
fn pure_numeric_functions_cover_the_practical_subset() {
    assert_eq!(expanded("%sysfunc(abs(-2.5))"), "2.5");
    assert_eq!(expanded("%sysfunc(int(-2.5))"), "-2");
    assert_eq!(expanded("%sysfunc(ceil(2.1))"), "3");
    assert_eq!(expanded("%sysfunc(floor(2.9))"), "2");
    assert_eq!(expanded("%sysfunc(round(3.6))"), "4");
    assert_eq!(expanded("%sysfunc(round(3.14159, 0.01))"), "3.14");
    assert_eq!(expanded("%sysfunc(mod(7, 3))"), "1");
    assert_eq!(expanded("%sysfunc(min(3, 1, 2))"), "1");
    assert_eq!(expanded("%sysfunc(max(3, 1, 2))"), "3");
    assert_eq!(expanded("%sysfunc(sum(3, 1, 2))"), "6");
    assert_eq!(expanded("%sysfunc(sqrt(9))"), "3");
    assert_eq!(expanded("%sysfunc(log(1))"), "0");
    assert_eq!(expanded("%sysfunc(log10(100))"), "2");
    assert_eq!(expanded("%sysfunc(exp(0))"), "1");
}

#[test]
fn optional_formats_format_numeric_and_string_results() {
    assert_eq!(expanded("%sysfunc(round(3.14159, 0.01), 8.2)"), "3.14");
    assert_eq!(expanded("%sysfunc(round(42), z4.)"), "0042");
    assert_eq!(expanded("%sysfunc(sum(12345.6), comma12.1)"), "12,345.6");
    assert_eq!(
        expanded("%sysfunc(round(0.456, 0.001), percent8.1)"),
        "45.6%"
    );
    assert_eq!(expanded("%sysfunc(abs(-2), best.)"), "2");
    assert_eq!(expanded("%sysfunc(upcase(hello), $upcase.)"), "HELLO");
    assert_eq!(expanded("%sysfunc(strip(abc), $8.)"), "abc");

    let result = expand_src("%sysfunc(abs(1), unknown.)");
    assert!(has_code(&result, "SAS-MAC-010"));
    assert!(result.has_errors());
}

#[test]
fn qsysfunc_masks_results_until_output_and_table_boundaries() {
    let result = expand_src("%let x=%qsysfunc(catx(;, a, b));&x");
    assert_no_pua(&result);
    assert_eq!(result.macro_table.get_value("x"), Some("a;b"));
    assert_eq!(result.expanded_text, "a;b");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);

    let result = expand_src("%macro m(p1,p2);[&p1][&p2]%mend;%m(%qsysfunc(catx(;, a, b)), c)");
    assert_no_pua(&result);
    assert_eq!(result.expanded_text, "[a;b][c]");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);

    let result = expand_src("%let x=%qsysfunc(cat(%nrstr(&missing),%nrstr(%missing)));&x");
    assert_no_pua(&result);
    assert_eq!(result.macro_table.get_value("x"), Some("&missing%missing"));
    assert_eq!(result.expanded_text, "&missing%missing");
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003" || diagnostic.code == "SAS-MAC-004"),
        "qsysfunc result was re-expanded: {:?}",
        result.diagnostics
    );
}

struct Resolver;
impl MacroResolver for Resolver {
    fn resolve_sysfunc(&self, name: &str, args: &[String]) -> Option<Result<String, String>> {
        match name {
            "exist" if args == ["\"work.a\""] => Some(Ok("1".to_string())),
            "today" if args.is_empty() => Some(Ok("20260101".to_string())),
            "echo" if args.len() == 1 => Some(Ok(args[0].clone())),
            "badfunc" => Some(Err("host failure".to_string())),
            _ => None,
        }
    }
}

#[test]
fn resolver_receives_normalized_names_and_unmasked_args() {
    let result = expand_with_resolver(
        FileId(0),
        "%sysfunc(EXIST(\"work.a\"))/%sysfunc(today())/%sysfunc(badfunc())",
        &MacroTable::new(),
        &ExpandOptions::default(),
        Some(&Resolver),
    );
    assert_eq!(result.expanded_text, "1/20260101/");
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-010"
                && diagnostic.message.contains("host failure"))
    );

    let result = expand_with_resolver(
        FileId(0),
        "%sysfunc(ECHO(%nrstr(a;b,&x)))",
        &MacroTable::new(),
        &ExpandOptions::default(),
        Some(&Resolver),
    );
    assert_eq!(result.expanded_text, "a;b,&x");
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "SAS-MAC-003"),
        "masked resolver argument was expanded: {:?}",
        result.diagnostics
    );
}

#[test]
fn unknown_functions_follow_undefined_macro_policy() {
    let result = expand_src("%sysfunc(no_such_function(1))");
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-009")
        .expect("unsupported function diagnostic");
    assert_eq!(diagnostic.severity, Severity::Warning);
    assert!(!result.has_errors());

    let result = expand(
        FileId(0),
        "%sysfunc(no_such_function(1))",
        &MacroTable::new(),
        &ExpandOptions::strict(),
    );
    let diagnostic = result
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == "SAS-MAC-009")
        .expect("unsupported function diagnostic");
    assert_eq!(diagnostic.severity, Severity::Error);
    assert!(result.has_errors());
}

#[test]
fn domain_errors_wrong_counts_and_malformed_calls_are_sas_mac_010() {
    for source in [
        "%sysfunc(sqrt(-1))",
        "%sysfunc(mod(5, 0))",
        "%sysfunc(log(0))",
        "%sysfunc(log10(0))",
        "%sysfunc(abs())",
        "%sysfunc(min())",
        "%sysfunc(substr(abc, 0))",
        "%sysfunc(123)",
    ] {
        let result = expand_src(source);
        assert!(
            has_code(&result, "SAS-MAC-010"),
            "expected SAS-MAC-010 for {source}: {:?}",
            result.diagnostics
        );
        assert!(result.has_errors());
    }

    let result = expand_src("%sysfunc(strip(abc)");
    assert!(has_code(&result, "SAS-MAC-007"));
}

#[test]
fn sysfunc_composes_with_tier2_control_flow_and_macro_variables() {
    let result = expand_src(
        "%let list=alpha beta gamma;%do i = 1 %to %sysfunc(countw(&list));[%sysfunc(scan(&list, &i))]%end;",
    );
    assert_eq!(result.expanded_text, "[alpha][beta][gamma]");
    assert!(!result.has_errors(), "{:?}", result.diagnostics);
}
