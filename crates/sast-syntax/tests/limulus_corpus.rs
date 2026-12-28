use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sast_syntax::{lower_program, parse_program};

#[test]
fn limulus_corpus_regression() {
    let Some(root) = std::env::var_os("LIMULUS_CORPUS_DIR").map(PathBuf::from) else {
        eprintln!("LIMULUS_CORPUS_DIR is not set; skipping limulus corpus regression");
        return;
    };

    assert!(
        root.is_dir(),
        "LIMULUS_CORPUS_DIR does not name a directory: {}",
        root.display()
    );
    let mut files = Vec::new();
    collect_corpus_files(&root, &mut files).expect("scan limulus corpus");
    files.sort();

    let mut error_free_files = 0usize;
    let mut code_counts = BTreeMap::<String, usize>::new();
    for file in &files {
        let text = fs::read_to_string(file)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", file.display()));
        let parsed = parse_program(sast_source::FileId(0), text.as_str());
        assert_eq!(
            parsed.cst.text(),
            text,
            "round-trip failed for {}",
            file.display()
        );
        let _ast = lower_program(&parsed.cst);
        if parsed.diagnostics.is_empty() {
            error_free_files += 1;
        }
        for diagnostic in &parsed.diagnostics {
            *code_counts.entry(diagnostic.code.to_string()).or_insert(0) += 1;
        }
    }

    println!("limulus corpus files: {}", files.len());
    println!("files with zero diagnostics: {error_free_files}");
    println!("diagnostic code distribution:");
    for (code, count) in &code_counts {
        println!("  {code}: {count}");
    }
}

fn collect_corpus_files(path: &Path, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_corpus_files(&path, files)?;
        } else if path.is_file()
            && path.extension().is_some_and(|extension| {
                extension.eq_ignore_ascii_case("sas") || extension.eq_ignore_ascii_case("txt")
            })
        {
            files.push(path);
        }
    }
    Ok(())
}
