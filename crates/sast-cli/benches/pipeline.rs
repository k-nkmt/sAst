use std::hint::black_box;
use std::time::{Duration, Instant};

use sast_analysis::{AnalysisOptions, analyze_program};
use sast_lint::formatter::format_program;
use sast_lint::{LintConfig, LintInput, Preset, RuleRegistry, WorkspaceMacroIndex, lint};
use sast_source::FileId;
use sast_syntax::{LexerMode, ParseOptions, lex, lower_program, parse_program_with_lexed};

fn step_block(macro_index: usize, block: usize, suffix: &str) -> String {
    format!(
        "data work.out{macro_index}_{block}{suffix};\n  merge work.in{macro_index}(keep=id amount flag) work.tx{block};\n  by id;\n  retain total 0;\n  total + amount;\n  /* deterministic block comment {macro_index}/{block}{suffix} */\n  if amount > 10 then do;\n    score = amount * 2;\n    if flag = 'Y' then score + 1;\n    else score = max(score, 0);\n  end;\n  else do;\n    score = 0;\n  end;\n  do i = 1 to 10 by 2;\n    acc + i;\n  end;\n  do j = 1 by 1 until(done);\n    done = j > 3;\n  end;\n  modify work.master key=idx;\n  if _iorc_ = 0 then replace;\n  error 'sample error';\nrun;\nproc sql;\n  create table work.sql{macro_index}_{block}{suffix} as\n  select a.id, a.amount, b.flag\n  from work.in{macro_index} as a inner join work.tx{block} as b on a.id = b.id\n  where a.amount > 0\n  order by a.id;\nquit;\n"
    )
}

fn large_file() -> String {
    let mut out = String::new();
    for macro_index in 0..25 {
        out.push_str(&format!("%macro bench{macro_index};\n"));
        out.push_str(&format!(
            "data work.seed{macro_index};\n  set work.raw{macro_index};\n  alpha   = 1;\n  beta    = 2;\nrun;\n"
        ));
        for block in 0..8 {
            out.push_str(&step_block(macro_index, block, ""));
        }
        out.push_str(&format!("%mend bench{macro_index};\n%bench{macro_index}\n"));
        for block in 8..16 {
            out.push_str(&step_block(macro_index, block, "_x"));
        }
    }
    out
}

fn workspace_files() -> Vec<String> {
    (0..100)
        .map(|index| {
            let mut out = String::new();
            if index % 4 == 0 {
                out.push_str(&format!("%macro shared{index};\n"));
                for line in 0..42 {
                    out.push_str(&format!("data work.m{index}_{line}; x{line} = {line}; run;\n"));
                }
                out.push_str(&format!("%mend shared{index};\n"));
            }
            out.push_str(&format!("%shared{};\n", index / 4 * 4));
            for line in 0..50 {
                if index % 4 == 0 {
                    out.push_str(&format!(
                        "data work.f{index}_{line}; set work.src{line}; value{line} = amount + {index}; run;\n"
                    ));
                } else {
                    out.push_str(&format!(
                        "data work.f{index}_{line};\n  set work.src{line}; value{line} = amount + {index}; run;\n"
                    ));
                }
            }
            out
        })
        .collect()
}

fn median<F>(label: &str, iterations: usize, mut f: F) -> Duration
where
    F: FnMut(),
{
    f();
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        f();
        samples.push(start.elapsed());
    }
    samples.sort();
    let median = samples[samples.len() / 2];
    println!("{label:<48} {median:>10.3?}");
    median
}

fn preset_config(preset: Preset) -> LintConfig {
    LintConfig {
        preset,
        style: sast_lint::presets::profile(preset).style,
        ..LintConfig::default()
    }
}

struct Prepared {
    source: String,
    lexed: sast_syntax::LexResult,
    parsed: sast_syntax::ParseResult<sast_syntax::ProgramCst>,
    ast: sast_syntax::ast::Program,
    analysis: sast_analysis::ProgramAnalysis,
}

fn prepare(source: String, file_id: FileId) -> Prepared {
    let lexed = lex(file_id, &source, LexerMode::Program);
    let parsed = parse_program_with_lexed(file_id, &source, &lexed, ParseOptions::default());
    let ast = lower_program(&parsed.cst);
    let analysis = analyze_program(&ast, &AnalysisOptions::default());
    Prepared {
        source,
        lexed,
        parsed,
        ast,
        analysis,
    }
}

fn lint_prepared(
    file_id: FileId,
    prepared: &Prepared,
    workspace: &WorkspaceMacroIndex,
    config: &LintConfig,
    registry: &RuleRegistry,
) -> usize {
    lint(
        LintInput {
            file_id,
            source: &prepared.source,
            cst: &prepared.parsed.cst,
            ast: &prepared.ast,
            parse_diagnostics: &prepared.parsed.diagnostics,
            analysis: &prepared.analysis.diagnostics,
            workspace: Some(workspace),
            lexed: Some(&prepared.lexed),
        },
        config,
        registry,
    )
    .diagnostics
    .len()
}

fn parallel_sum_lint(
    prepared: &[Prepared],
    workspace: &WorkspaceMacroIndex,
    config: &LintConfig,
    registry: &RuleRegistry,
) -> usize {
    let workers = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(prepared.len());
    if workers <= 1 {
        return prepared
            .iter()
            .enumerate()
            .map(|(index, item)| {
                lint_prepared(FileId(index as u32), item, workspace, config, registry)
            })
            .sum();
    }
    let chunk = prepared.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let handles = prepared
            .chunks(chunk)
            .enumerate()
            .map(|(chunk_index, items)| {
                scope.spawn(move || {
                    items
                        .iter()
                        .enumerate()
                        .map(|(offset, item)| {
                            lint_prepared(
                                FileId((chunk_index * chunk + offset) as u32),
                                item,
                                workspace,
                                config,
                                registry,
                            )
                        })
                        .sum::<usize>()
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .sum()
    })
}

fn main() {
    let file = large_file();
    println!(
        "single-file corpus: {} bytes, {} lines",
        file.len(),
        file.lines().count()
    );
    let file_id = FileId(0);
    median("single.lex", 5, || {
        black_box(lex(file_id, black_box(&file), LexerMode::Program));
    });
    let lexed_once = lex(file_id, &file, LexerMode::Program);
    let parsed_once =
        parse_program_with_lexed(file_id, &file, &lexed_once, ParseOptions::default());
    median("single.parse", 5, || {
        black_box(parse_program_with_lexed(
            file_id,
            black_box(&file),
            black_box(&lexed_once),
            ParseOptions::default(),
        ));
    });
    let ast_once = lower_program(&parsed_once.cst);
    median("single.lower", 5, || {
        black_box(lower_program(black_box(&parsed_once.cst)));
    });
    let analysis_once = analyze_program(&ast_once, &AnalysisOptions::default());
    median("single.analyze", 5, || {
        black_box(analyze_program(
            black_box(&ast_once),
            &AnalysisOptions::default(),
        ));
    });
    median("single.workspace_index", 5, || {
        black_box(WorkspaceMacroIndex::from_single_file_with_tokens(
            file_id,
            black_box(&file),
            black_box(&parsed_once.cst),
            black_box(&lexed_once),
        ));
    });
    let workspace = WorkspaceMacroIndex::from_single_file_with_tokens(
        file_id,
        &file,
        &parsed_once.cst,
        &lexed_once,
    );
    let registry = RuleRegistry::with_builtin();
    let default = preset_config(Preset::Default);
    let clarity = preset_config(Preset::Clarity);
    let run_lint = |config: &LintConfig| {
        lint(
            LintInput {
                file_id,
                source: &file,
                cst: &parsed_once.cst,
                ast: &ast_once,
                parse_diagnostics: &parsed_once.diagnostics,
                analysis: &analysis_once.diagnostics,
                workspace: Some(&workspace),
                lexed: Some(&lexed_once),
            },
            config,
            &registry,
        )
    };
    median("single.lint.default", 5, || {
        black_box(run_lint(black_box(&default)));
    });
    median("single.lint.clarity", 5, || {
        black_box(run_lint(black_box(&clarity)));
    });
    median("single.fmt", 5, || {
        black_box(format_program(
            black_box(&file),
            black_box(&parsed_once.cst),
            black_box(&parsed_once.diagnostics),
            black_box(&default.style),
        ));
    });

    let files = workspace_files();
    println!(
        "workspace corpus: {} files, {} total lines",
        files.len(),
        files
            .iter()
            .map(|source| source.lines().count())
            .sum::<usize>()
    );
    let prepared = files
        .iter()
        .enumerate()
        .map(|(index, source)| prepare(source.clone(), FileId(index as u32)))
        .collect::<Vec<_>>();
    median("workspace.index.sequential", 5, || {
        let mut index = WorkspaceMacroIndex::new();
        for (file_index, item) in prepared.iter().enumerate() {
            index.index_file_with_tokens(
                FileId(file_index as u32),
                sast_lint::FileRole::Target,
                &item.source,
                &item.parsed.cst,
                &item.lexed,
            );
        }
        black_box(index);
    });
    let mut workspace_index = WorkspaceMacroIndex::new();
    for (index, item) in prepared.iter().enumerate() {
        workspace_index.index_file_with_tokens(
            FileId(index as u32),
            sast_lint::FileRole::Target,
            &item.source,
            &item.parsed.cst,
            &item.lexed,
        );
    }
    median("workspace.lint.default.sequential", 5, || {
        let total: usize = prepared
            .iter()
            .enumerate()
            .map(|(index, item)| {
                lint_prepared(
                    FileId(index as u32),
                    item,
                    &workspace_index,
                    &default,
                    &registry,
                )
            })
            .sum();
        black_box(total);
    });
    median("workspace.lint.default.parallel", 5, || {
        black_box(parallel_sum_lint(
            black_box(&prepared),
            black_box(&workspace_index),
            black_box(&default),
            black_box(&registry),
        ));
    });
}
