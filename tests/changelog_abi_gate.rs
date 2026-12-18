use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(repo: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap()
}

fn git(repo: &Path, args: &[&str]) {
    let output = run(repo, args);
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn temp_repo(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "trustbridge-changelog-abi-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q"]);
    git(&path, &["config", "user.email", "test@example.com"]);
    git(&path, &["config", "user.name", "Test"]);
    fs::write(path.join("docs"), "").unwrap();
    fs::remove_file(path.join("docs")).unwrap();
    fs::create_dir(path.join("docs")).unwrap();
    fs::write(path.join("docs/ABI.md"), "# ABI\n").unwrap();
    fs::write(path.join("CHANGELOG.md"), "# Changelog\n").unwrap();
    git(&path, &["add", "."]);
    git(&path, &["commit", "-q", "-m", "base"]);
    path
}

fn check(repo: &Path) -> std::process::Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/check_changelog_abi.sh");
    Command::new("bash")
        .arg(script)
        .arg("HEAD^")
        .current_dir(repo)
        .output()
        .unwrap()
}

#[test]
fn changelog_gate_accepts_no_abi_signature_change() {
    let repo = temp_repo("happy");
    fs::write(repo.join("docs/ABI.md"), "# ABI\n- prose only\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "prose"]);

    let output = check(&repo);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("no public function signature"));
}

#[test]
fn changelog_gate_rejects_signature_change_without_changelog() {
    let repo = temp_repo("missing");
    fs::write(
        repo.join("docs/ABI.md"),
        "# ABI\n### `do_work(address, u32) -> u32`\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "abi"]);

    let output = check(&repo);
    assert!(!output.status.success());
    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(combined.contains("CHANGELOG"));
}

#[test]
fn changelog_gate_accepts_versioned_changelog_entry() {
    let repo = temp_repo("documented");
    fs::write(
        repo.join("docs/ABI.md"),
        "# ABI\n### `do_work(address, u32) -> u32`\n",
    )
    .unwrap();
    fs::write(
        repo.join("CHANGELOG.md"),
        "# Changelog\n\n## [1.2.0] - 2026-12-18\n\n- Added `do_work`.\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "abi documented"]);

    let output = check(&repo);
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("documented"));
}
