use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_TEMP_DIR: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(test_name: &str) -> Self {
        let id = NEXT_TEMP_DIR.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "sast-fmt-fix-cli-test-{}-{test_name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temporary parent directory");
        }
        fs::write(&path, contents).expect("write temporary test file");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn sast(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sast"))
        .args(args)
        .output()
        .expect("run sast binary")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("sast exit code")
}

const FORMAT_MESSY: &str = "DATA work.x;   \nSET work.y;\nx=1+2;\nRUN;\n";
const FIXABLE: &str = "%macro m; %put hi; %mend;\nproc sql; select a from work.x; run;\nDATA x;  \n\tx = \"a\"eq\"b\";\nRUN;";
const FIX_SELECT: &str = "DAT101,SQL102,MCR301,HYG501,HYG502,FMT503,FMT504";

#[test]
fn fmt_check_then_in_place_format_is_idempotent() {
    let temp = TempDir::new("fmt_check_in_place");
    let file = temp.write("messy.sas", FORMAT_MESSY);
    let file_arg = file.to_str().unwrap();

    let format = sast(&["lint", "--fix", "--select", "FMT", file_arg]);
    assert_eq!(exit_code(&format), 0, "{}", stderr(&format));
    let formatted = fs::read_to_string(&file).unwrap();
    assert_ne!(formatted, FORMAT_MESSY);
    assert!(formatted.contains("data work.x;"));
    assert!(formatted.contains("  x = 1 + 2;"));
    assert!(!formatted.lines().any(|line| line.ends_with(' ')));

    let format_again = sast(&["lint", "--fix", "--select", "FMT", file_arg]);
    assert_eq!(exit_code(&format_again), 0, "{}", stderr(&format_again));
    assert_eq!(fs::read_to_string(&file).unwrap(), formatted);
}

#[test]
fn fmt_diff_prints_unified_diff_without_modifying_file() {
    let temp = TempDir::new("fmt_diff");
    let file = temp.write("messy.sas", FORMAT_MESSY);
    let output = sast(&[
        "lint",
        "--fix",
        "--select",
        "FMT",
        file.to_str().unwrap(),
        "--diff",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let diff = stdout(&output);
    assert!(diff.contains("--- "), "{diff}");
    assert!(diff.contains("+++ "), "{diff}");
    assert!(diff.contains("@@ "), "{diff}");
    assert!(diff.contains("-DATA work.x;"), "{diff}");
    assert!(diff.contains("+data work.x;"), "{diff}");
    assert_eq!(fs::read_to_string(&file).unwrap(), FORMAT_MESSY);
}

#[test]
fn fmt_respects_config_and_preserves_fmt_off_and_aligned_blocks() {
    let temp = TempDir::new("fmt_config_protections");
    temp.write(
        "sast.toml",
        r#"
exclude = ["**/excluded.sas"]

[style]
keyword_case = "upper"
indent_width = 4
option_eq_spaces = 1
"#,
    );
    let input = concat!(
        "data out(keep=a);\n",
        "set in;\n",
        "     if a = 0  then b = 1 ;\n",
        "else if a = 10 then b = 2 ;\n",
        "run;\n",
        "/* sast-fmt-off */\n",
        "data messy;   x=1;\n",
        "/* sast-fmt-on */\n",
    );
    let file = temp.write("main.sas", input);
    let excluded_before = "data messy;   x=1;\nrun;\n";
    let excluded = temp.write("excluded.sas", excluded_before);

    let output = sast(&[
        "lint",
        "--fix",
        "--preset",
        "none",
        "--select",
        "FMT",
        temp.path.to_str().unwrap(),
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let formatted = fs::read_to_string(&file).unwrap();
    assert!(formatted.contains("DATA out(keep = a);"), "{formatted}");
    assert!(formatted.contains("\n    SET in;"), "{formatted}");
    assert!(
        formatted.contains("     if a = 0  then b = 1 ;\nelse if a = 10 then b = 2 ;"),
        "{formatted}"
    );
    assert!(
        formatted.contains("/* sast-fmt-off */\ndata messy;   x=1;\n/* sast-fmt-on */"),
        "{formatted}"
    );
    assert_eq!(fs::read_to_string(&excluded).unwrap(), excluded_before);
}

#[test]
fn lint_fix_diff_previews_without_touching_disk() {
    let temp = TempDir::new("lint_fix_diff");
    let file = temp.write("fixable.sas", FIXABLE);
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        FIX_SELECT,
        "--fix",
        "--diff",
        "--fail-on",
        "never",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let diff = stdout(&output);
    assert!(diff.contains("--- "), "{diff}");
    assert!(diff.contains("+++ "), "{diff}");
    assert!(diff.contains("@@ "), "{diff}");
    assert!(diff.contains("+%macro m; %put hi; %mend m;"), "{diff}");
    assert_eq!(fs::read_to_string(&file).unwrap(), FIXABLE);
}

#[test]
fn lint_fix_applies_safe_fixes_in_place_and_relints_cleanly() {
    let temp = TempDir::new("lint_fix_in_place");
    let file = temp.write("fixable.sas", FIXABLE);
    let file_arg = file.to_str().unwrap();
    let base_args = [
        "lint",
        file_arg,
        "--preset",
        "none",
        "--select",
        FIX_SELECT,
        "--fail-on",
        "never",
        "--format",
        "plain",
        "--color",
        "never",
    ];

    let mut fix_args = base_args.to_vec();
    fix_args.insert(10, "--fix");
    let fixed = sast(&fix_args);
    assert_eq!(exit_code(&fixed), 0, "{}", stderr(&fixed));
    let fixed_text = fs::read_to_string(&file).unwrap();
    assert!(fixed_text.contains("%mend m;"), "{fixed_text}");
    assert!(fixed_text.contains("quit;"), "{fixed_text}");
    assert!(fixed_text.contains("data x;"), "{fixed_text}");
    assert!(fixed_text.contains("\"a\" eq \"b\""), "{fixed_text}");
    assert!(!fixed_text.contains('\t'), "{fixed_text}");
    assert!(
        !fixed_text.lines().any(|line| line.ends_with(' ')),
        "{fixed_text}"
    );

    let relint = sast(&base_args);
    assert_eq!(exit_code(&relint), 0, "{}", stderr(&relint));
    for code in ["DAT101", "SQL102", "MCR301", "HYG501", "HYG502", "FMT503"] {
        assert!(
            !stdout(&relint).contains(code),
            "{code} remained: {}",
            stdout(&relint)
        );
    }
}

#[test]
fn lint_fix_with_expand_writes_raw_source_not_expanded_text() {
    let temp = TempDir::new("lint_fix_expand_raw");
    let file = temp.write("macro.sas", "%let x = 1;\nDATA work.x;\ny=&x;\nRUN;\n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "clarity",
        "--select",
        "FMT504",
        "--fix",
        "--expand",
        "--fail-on",
        "never",
        "--format",
        "plain",
        "--color",
        "never",
    ]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    let fixed = fs::read_to_string(&file).unwrap();
    assert!(fixed.contains("y = &x.;"), "{fixed}");
    assert!(!fixed.contains("y = 1;"), "{fixed}");
}

#[test]
fn unsafe_fixes_and_diff_require_fix() {
    let temp = TempDir::new("fix_flag_validation");
    let file = temp.write("a.sas", "data work.x; x = 1; run;\n");
    let file_arg = file.to_str().unwrap();

    for args in [
        vec!["lint", file_arg, "--unsafe-fixes"],
        vec!["lint", file_arg, "--diff"],
        vec!["check", file_arg, "--unsafe-fixes"],
        vec!["check", file_arg, "--diff"],
    ] {
        let output = sast(&args);
        assert_eq!(exit_code(&output), 2, "{args:?}");
        assert!(stderr(&output).contains("requires --fix"), "{args:?}");
    }
}

#[test]
fn check_fix_preserves_valid_file_and_normal_check_behavior() {
    let temp = TempDir::new("check_fix");
    let before = "data work.x;\nx = 1;\nrun;\n";
    let file = temp.write("valid.sas", before);
    let output = sast(&["check", file.to_str().unwrap(), "--fix"]);
    assert_eq!(exit_code(&output), 0, "{}", stderr(&output));
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
}
