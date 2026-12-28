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
            "sast-github-cli-test-{}-{test_name}-{id}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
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

fn exit_code(output: &Output) -> i32 {
    output.status.code().expect("sast exit code")
}

#[test]
fn lint_github_emits_exact_workflow_command() {
    let temp = TempDir::new("lint_exact");
    let file = temp.write("lint.sas", "data x;  \n");
    let output = sast(&[
        "lint",
        file.to_str().unwrap(),
        "--preset",
        "none",
        "--select",
        "HYG501",
        "--min-severity",
        "info",
        "--fail-on",
        "never",
        "--format",
        "github",
    ]);
    assert_eq!(exit_code(&output), 0);
    let path = file.to_string_lossy().replace('\\', "/");
    assert_eq!(
        stdout(&output),
        format!(
            "::notice file={path},line=1,endLine=1,col=8,endColumn=10,title=sast [HYG501]::trailing whitespace%0Ahelp: remove the trailing whitespace\n"
        )
    );
}

#[test]
fn check_github_emits_exact_error_annotation_and_exit_code() {
    let temp = TempDir::new("check_exact");
    let file = temp.write("bad.sas", "data x;\nselect ;\n");
    let output = sast(&["check", file.to_str().unwrap(), "--format", "github"]);
    assert_eq!(exit_code(&output), 1);
    let path = file.to_string_lossy().replace('\\', "/");
    assert_eq!(
        stdout(&output),
        format!(
            "::error file={path},line=3,endLine=3,col=1,endColumn=1,title=sast [SAS-SYN-003]::unclosed SELECT block\n"
        )
    );
}
