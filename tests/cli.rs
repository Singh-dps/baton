use serde::Deserialize;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

#[derive(Debug, Deserialize)]
struct Task {
    id: i64,
    title: String,
    agent: String,
}

#[derive(Debug, Deserialize)]
struct State {
    active: Option<Task>,
    pending: Vec<Task>,
    history: Vec<Task>,
    paused: bool,
}

fn relay(workspace: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_relay"))
        .arg("--workspace")
        .arg(workspace)
        .args(args)
        .output()
        .expect("run relay")
}

fn expect_ok(output: Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "relay failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    stdout
}

fn state(workspace: &Path) -> State {
    let text = expect_ok(relay(workspace, &["status", "--json"]));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

#[test]
fn queue_pass_and_failed_verify_keep_their_promises() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    expect_ok(relay(root, &["queue", "add", "Update docs", "--agent", "claude", "--check", "true"]));
    expect_ok(relay(root, &["queue", "next", "Fix parser", "--agent", "claude", "--check", "false"]));
    expect_ok(relay(root, &["queue", "add", "Review fix", "--agent", "grok-build", "--check", "true"]));

    let listed = state(root);
    assert_eq!(titles(&listed.pending), vec!["Fix parser", "Update docs", "Review fix"]);

    let docs = listed.pending.iter().find(|task| task.title == "Update docs").unwrap().id;
    let review = listed.pending.iter().find(|task| task.title == "Review fix").unwrap().id;
    expect_ok(relay(root, &["queue", "move", &review.to_string(), "--before", &docs.to_string()]));
    assert_eq!(titles(&state(root).pending), vec!["Fix parser", "Review fix", "Update docs"]);

    expect_ok(relay(root, &["start"]));
    let failed = relay(root, &["verify", "--advance"]);
    assert!(!failed.status.success(), "a failing check must not complete the task");
    let still_running = state(root);
    assert_eq!(still_running.active.unwrap().title, "Fix parser");
    assert_eq!(titles(&still_running.pending), vec!["Review fix", "Update docs"]);
    let failure = walk_failure(&root.join(".relay/evidence"));
    assert_eq!(fs::read_to_string(failure.join("command.txt")).unwrap().trim(), "false");

    let passed = expect_ok(relay(root, &["pass", "grok-build"]));
    let handoff = passed
        .lines()
        .find(|line| line.starts_with("Handoff: "))
        .unwrap()
        .trim_start_matches("Handoff: ");
    let brief = fs::read_to_string(handoff).unwrap();
    assert!(brief.contains("Fix parser"));
    assert!(brief.contains("grok-build"));
    let launch = fs::read_to_string(Path::new(handoff).with_file_name("pass-on.sh")).unwrap();
    assert!(launch.contains("exec grok --permission-mode plan"));
    assert!(launch.contains("reply in exactly three lines"));
    let wrapper = fs::read_to_string(root.join(".relay/pass-on.sh")).unwrap();
    assert!(!wrapper.contains("exec grok"), "publishing the capsule must not launch the agent");

    let owned = state(root);
    assert_eq!(owned.active.unwrap().agent, "grok-build");
    assert_eq!(titles(&owned.pending), vec!["Review fix", "Update docs"]);
}

#[test]
fn pause_blocks_auto_advance_and_remove_is_undo() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    expect_ok(relay(root, &["queue", "add", "First", "--agent", "claude", "--check", "true"]));
    let added = expect_ok(relay(root, &["queue", "add", "Second", "--agent", "claude", "--check", "true"]));
    assert!(added.contains("position 2"));
    expect_ok(relay(root, &["queue", "pause"]));
    expect_ok(relay(root, &["start"]));
    let running = state(root).active.unwrap().id;
    assert!(!relay(root, &["queue", "remove", &running.to_string()]).status.success());
    let verified = expect_ok(relay(root, &["verify", "--advance"]));
    assert!(verified.contains("paused"));
    let queued = state(root);
    assert!(queued.paused);
    assert!(queued.active.is_none());
    assert_eq!(queued.history[0].title, "First");
    assert_eq!(queued.pending[0].title, "Second");
    expect_ok(relay(root, &["queue", "remove", &queued.pending[0].id.to_string()]));
    assert!(state(root).pending.is_empty());
}

#[test]
fn pass_records_a_git_snapshot_without_changing_the_worktree() {
    let workspace = tempfile::tempdir().unwrap();
    let root = workspace.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("parser.rs"), "fn parser() {}\n").unwrap();
    git(root, &["add", "parser.rs"]);
    git(root, &[
        "-c", "user.email=baton@example.com",
        "-c", "user.name=Baton Test",
        "-c", "commit.gpgsign=false",
        "commit", "-m", "init",
    ]);
    fs::write(root.join("parser.rs"), "fn parser() { let _ = 1; }\n").unwrap();
    let before = fs::read_to_string(root.join("parser.rs")).unwrap();

    expect_ok(relay(root, &["queue", "add", "Fix parser", "--agent", "claude", "--check", "true"]));
    expect_ok(relay(root, &["start"]));
    let passed = expect_ok(relay(root, &["pass", "grok-build"]));
    assert!(passed.contains("refs/baton/pre-pass-"));
    assert_eq!(fs::read_to_string(root.join("parser.rs")).unwrap(), before);
    let refs = git_stdout(root, &["show-ref"]);
    assert!(refs.contains("refs/baton/pre-pass-"));
}

fn titles(tasks: &[Task]) -> Vec<&str> {
    tasks.iter().map(|task| task.title.as_str()).collect()
}

fn walk_failure(evidence: &Path) -> std::path::PathBuf {
    for entry in fs::read_dir(evidence).unwrap() {
        let path = entry.unwrap().path().join("latest-failure");
        if path.is_dir() {
            return path;
        }
    }
    panic!("missing latest-failure under {}", evidence.display());
}

fn git(root: &Path, args: &[&str]) {
    let output = Command::new("git").arg("-C").arg(root).args(args).output().unwrap();
    assert!(output.status.success(), "git {args:?} failed\n{}", String::from_utf8_lossy(&output.stderr));
}

fn git_stdout(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git").arg("-C").arg(root).args(args).output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn rollback_previews_then_restores_both_layers_and_keeps_queue() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("file one"), "base").unwrap();
    git(root, &["add", "file one"]);
    git(root, &["-c", "user.email=baton@example.com", "-c", "user.name=Baton",
        "-c", "commit.gpgsign=false", "commit", "-m", "base"]);
    fs::write(root.join("file one"), "staged").unwrap();
    git(root, &["add", "file one"]);
    fs::write(root.join("file one"), "unstaged").unwrap();
    fs::write(root.join("scratch"), "untracked").unwrap();
    expect_ok(relay(root, &["queue", "add", "Fix parser", "--agent", "claude"]));
    expect_ok(relay(root, &["start"]));
    expect_ok(relay(root, &["pass", "grok-build"]));
    let queue = expect_ok(relay(root, &["status", "--json"]));
    fs::write(root.join("file one"), "later").unwrap();
    git(root, &["add", "file one"]);
    fs::remove_file(root.join("scratch")).unwrap();
    fs::write(root.join("later"), "keep me in backup").unwrap();
    let preview = expect_ok(relay(root, &["rollback"]));
    assert!(preview.contains("file one") && preview.contains("later") && preview.contains("scratch"));
    assert_eq!(fs::read_to_string(root.join("file one")).unwrap(), "later");
    let result = expect_ok(relay(root, &["rollback", "--apply"]));
    assert_eq!(git_stdout(root, &["show", ":file one"]), "staged");
    assert_eq!(fs::read_to_string(root.join("file one")).unwrap(), "unstaged");
    assert_eq!(fs::read_to_string(root.join("scratch")).unwrap(), "untracked");
    assert!(!root.join("later").exists());
    assert_eq!(expect_ok(relay(root, &["status", "--json"])), queue);
    let backup = result.split("Recovery checkpoint: ").nth(1).unwrap().trim();
    expect_ok(relay(root, &["rollback", backup, "--apply"]));
    assert_eq!(fs::read_to_string(root.join("later")).unwrap(), "keep me in backup");
    assert_eq!(git_stdout(root, &["show", ":file one"]), "later");
}

#[test]
fn unborn_workspace_pass_and_ignored_collision_are_safe() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    git(root, &["init", "-b", "main"]);
    fs::write(root.join("local"), "old").unwrap();
    expect_ok(relay(root, &["queue", "add", "First", "--agent", "claude"]));
    expect_ok(relay(root, &["start"]));
    expect_ok(relay(root, &["pass", "grok-build"]));
    fs::write(root.join(".git/info/exclude"), "local\n").unwrap();
    fs::write(root.join("local"), "private").unwrap();
    assert!(!relay(root, &["rollback", "--apply"]).status.success());
    assert_eq!(fs::read_to_string(root.join("local")).unwrap(), "private");
    git(root, &["symbolic-ref","HEAD","refs/heads/different"]);
    assert!(!relay(root, &["rollback"]).status.success());
}

#[test]
fn desktop_reorder_rejects_partial_and_stale_requests() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    for name in ["A","B","C"] {
        expect_ok(relay(root, &["queue","add",name,"--agent","claude"]));
    }
    let change = |ids: &str| relay(root, &["queue","reorder","--expected","1,2,3","--order",ids]);
    assert!(!change("3,3,1").status.success());
    assert!(!change("2,1").status.success());
    expect_ok(change("3,1,2"));
    assert!(!change("1,2,3").status.success());
    assert_eq!(titles(&state(root).pending), ["C","A","B"]);
}

#[cfg(unix)]
#[test]
fn quota_failure_survives_restart_and_passes_once_without_provider_access() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Parser project");
    fs::create_dir(&root).unwrap();
    let bin = temp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let fixture = |name: &str, script: &str| {
        let file = bin.join(name);
        fs::write(&file, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    };
    fixture("claude", r#"
        test "$1" = "-p"
        echo 'private terminal detail'
        echo 'Rate limit exceeded' >&2
        exit 42"#);
    fixture("grok", r#"
        test "$1" = "--permission-mode" && test "$2" = "plan"
        case "$3" in *handoff.md*) ;; *) exit 3 ;; esac
        printf 'Fix parser\nPreserve API\nRun the check\n'"#);
    let path = std::env::join_paths([bin, "/usr/bin".into(), "/bin".into()]).unwrap();
    let r = |args: &[&str]| expect_ok(relay(&root,args));
    r(&["queue","add","Fix parser","--agent","claude","--check","grep -q fixed parser.txt"]);
    r(&["start"]);
    r(&["queue","add","Docs","--agent","antigravity"]);
    r(&["queue","next","Review","--agent","grok-build"]);
    let failed = Command::new(env!("CARGO_BIN_EXE_relay")).env("PATH",&path)
        .current_dir(&root).arg("run").output().unwrap();
    assert!(!failed.status.success());
    assert!(r(&["status","--json"]).contains("Rate or credit limit detected"));
    assert_eq!(state(&root).active.unwrap().id, 1);
    r(&["pass","grok-build"]);
    let brief = r(&["handoff"]);
    assert!(brief.contains("Rate or credit limit detected"));
    assert!(!brief.contains("private terminal detail"));
    let readback = expect_ok(Command::new(root.join(".relay/pass-on.sh"))
        .env("PATH",&path).output().unwrap());
    assert_eq!(readback.lines().count(),3);
    assert_eq!(titles(&state(&root).pending),["Review","Docs"]);
    fs::write(root.join("parser.txt"),"fixed").unwrap();
    r(&["verify","--advance"]);
    let final_state = state(&root);
    assert_eq!(final_state.history.len(),1);
    assert_eq!(final_state.history[0].id,1);
    assert_eq!(final_state.active.unwrap().title,"Review");
    assert_eq!(titles(&final_state.pending),["Docs"]);
}
