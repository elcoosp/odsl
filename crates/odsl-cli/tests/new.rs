//! Integration tests for `odsl new` (roadmap Phase 3.x: "odsl new templates").
//!
//! The command must scaffold a real project directory through the real CLI
//! binary: `<name>/schema.odsl`, a matching `<name>/odsl.lock` baseline and a
//! `.gitignore`, and the scaffolded project must immediately work with the
//! rest of the toolchain (`odsl build`, `odsl migrate plan` in sync).

use std::path::PathBuf;
use std::process::Command;

fn run_odsl(cwd: &PathBuf, args: &[&str]) -> (std::process::Output, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_odsl"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("spawn odsl binary");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    (out, stdout, stderr)
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "odsl-new-test-{}-{}-{}",
        std::process::id(),
        tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn new_scaffolds_working_project() {
    let base = temp_dir("scaffold");
    let (out, stdout, stderr) = run_odsl(&base, &["new", "myapp"]);
    assert!(
        out.status.success(),
        "`odsl new myapp` failed: {stdout}{stderr}"
    );
    let proj = base.join("myapp");
    let schema = proj.join("schema.odsl");
    let lock = proj.join("odsl.lock");
    let gitignore = proj.join(".gitignore");
    assert!(schema.is_file(), "schema.odsl scaffolded");
    assert!(lock.is_file(), "odsl.lock scaffolded");
    assert!(gitignore.is_file(), ".gitignore scaffolded");
    // The scaffolded lockfile must be the exact deterministic projection of
    // the scaffolded schema (in-sync baseline, no drift on day one).
    let (out, stdout, stderr) = run_odsl(&proj, &["migrate", "plan", "schema.odsl"]);
    assert!(
        out.status.success(),
        "scaffolded project must migrate-plan clean: {stdout}{stderr}"
    );
    // And it must build for a real target end-to-end.
    let (out, stdout, stderr) = run_odsl(
        &proj,
        &[
            "build",
            "schema.odsl",
            "--target",
            "sea-orm-sqlite",
            "--out",
            "gen",
        ],
    );
    assert!(
        out.status.success(),
        "scaffolded project must build: {stdout}{stderr}"
    );
    assert!(proj.join("gen").is_dir(), "generated output written");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn new_refuses_existing_directory() {
    let base = temp_dir("exists");
    std::fs::create_dir_all(base.join("taken")).expect("pre-existing dir");
    let (out, _stdout, stderr) = run_odsl(&base, &["new", "taken"]);
    assert!(
        !out.status.success(),
        "`odsl new` must refuse an existing directory"
    );
    assert!(
        stderr.contains("already exists"),
        "error should name the conflict: {stderr}"
    );
    let _ = std::fs::remove_dir_all(&base);
}
