use sast_syntax::{ItemSurface, extract_program_surfaces, parse_program};

fn surfaces(src: &str) -> Vec<ItemSurface> {
    let result = parse_program(sast_source::FileId(0), src);
    assert_eq!(result.cst.text(), src);
    assert_eq!(result.diagnostics, []);
    extract_program_surfaces(&result.cst)
}

#[test]
fn data_step_surface_preserves_original_casing_and_nested_do_parts() {
    let items = surfaces("Data clean; SET raw; IF x > 0 THEN DO; flag = 1; END; RUN;");
    let ItemSurface::DataStep(step) = &items[0] else {
        panic!("expected data step")
    };

    assert_eq!(step.keyword, "Data");
    assert_eq!(step.header, "Data clean;");
    assert_eq!(step.terminator.as_deref(), Some("RUN;"));
    assert_eq!(step.body.len(), 2);

    let set = &step.body[0];
    assert_eq!(set.keyword.as_deref(), Some("SET"));
    assert_eq!(set.text, "SET raw;");

    let if_stmt = &step.body[1];
    assert_eq!(if_stmt.keyword.as_deref(), Some("IF"));
    assert_eq!(if_stmt.text, "IF x > 0 THEN DO; flag = 1; END;");
    let do_stmt = if_stmt.then_branch.as_ref().expect("then branch");
    assert_eq!(do_stmt.keyword.as_deref(), Some("DO"));
    assert_eq!(do_stmt.header.as_deref(), Some("DO;"));
    assert_eq!(do_stmt.terminator.as_deref(), Some("END;"));
    assert_eq!(do_stmt.body.len(), 1);
    assert_eq!(do_stmt.body[0].text, "flag = 1;");

    let mut reconstructed = step.header.clone();
    for stmt in &step.body {
        reconstructed.push_str(&stmt.text);
    }
    reconstructed.push_str(step.terminator.as_deref().unwrap_or_default());
    assert_eq!(
        reconstructed,
        "Data clean;SET raw;IF x > 0 THEN DO; flag = 1; END;RUN;"
    );
}

#[test]
fn proc_step_surface_preserves_original_casing_header_body_and_terminator() {
    let items = surfaces("PROC SORT data=raw; BY id; QUIT;");
    let ItemSurface::ProcStep(step) = &items[0] else {
        panic!("expected proc step")
    };

    assert_eq!(step.keyword, "PROC");
    assert_eq!(step.header, "PROC SORT data=raw;");
    assert_eq!(step.terminator.as_deref(), Some("QUIT;"));
    assert_eq!(step.body, vec!["BY id;".to_string()]);
}

#[cfg(feature = "serde")]
fn assert_serialize<T: serde::Serialize>() {}

#[cfg(feature = "serde")]
#[test]
fn ast_cst_and_surface_types_implement_serialize() {
    assert_serialize::<sast_syntax::ast::Program>();
    assert_serialize::<sast_syntax::ast::Expr>();
    assert_serialize::<sast_syntax::ProgramCst>();
    assert_serialize::<ItemSurface>();
}
