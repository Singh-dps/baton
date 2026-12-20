use crate::queue::Task;
use anyhow::{Context, Result, bail, ensure};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn prepare(root: &Path, task: &Task, target: &str) -> Result<PathBuf> {
    build(root, task, target, false)
}

pub fn prepare_edited(root: &Path, task: &Task, target: &str) -> Result<PathBuf> {
    build(root, task, target, true)
}

pub(crate) fn launch_command(target: &str) -> Result<&'static str> {
    match target {
        "grok-build" => Ok("grok --permission-mode plan"),
        "antigravity" => Ok("agy --mode plan --prompt-interactive"),
        "claude" => Ok("claude --permission-mode plan"),
        _ => bail!("No launch adapter for {target}"),
    }
}

// Always store the full source beside its bounded excerpt. Limit characters as well as
// words because one compiler token or pathname can itself be very long.
fn excerpt(s: &str, words: usize, chars: usize) -> String {
    let mut result = String::new();
    let mut length = 0;
    for (index, word) in s.split_whitespace().enumerate() {
        let width = word.chars().count();
        if index >= words || length + width + usize::from(index > 0) > chars {
            if index == 0 {
                result.extend(word.chars().take(chars.saturating_sub(1)));
            }
            result.push('…');
            break;
        }
        if index > 0 {
            result.push(' ');
            length += 1;
        }
        result.push_str(word);
        length += width;
    }
    result
}

fn git(root: &Path, args: &[&str]) -> Result<std::process::Output> {
    Command::new("git")
        .args(["--no-pager", "-c", "color.ui=false", "-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .current_dir(root)
        .output()
        .context("running Git for the handoff")
}

fn git_text(root: &Path, args: &[&str]) -> Result<String> {
    let output = git(root, args)?;
    ensure!(output.status.success(), "git {} failed: {}", args.join(" "), String::from_utf8_lossy(&output.stderr).trim());
    Ok(String::from_utf8_lossy(&output.stdout).trim_end().to_string())
}

fn repo_evidence(root: &Path, dest: &Path) -> Result<String> {
    if !git(root, &["rev-parse", "--git-dir"])?.status.success() {
        fs::write(dest, "Git metadata unavailable in this workspace.\n")?;
        return Ok("Git metadata unavailable in this workspace.".into());
    }

    let branch_result = git(root, &["symbolic-ref", "--short", "-q", "HEAD"])?;
    let branch = if branch_result.status.success() {
        String::from_utf8_lossy(&branch_result.stdout).trim().to_string()
    } else {
        "detached HEAD".into()
    };
    let head_result = git(root, &["rev-parse", "--verify", "HEAD"])?;
    let (head, commits) = if head_result.status.success() {
        (String::from_utf8_lossy(&head_result.stdout).trim().to_string(),
         git_text(root, &["log", "-5", "--format=%h %s"])?)
    } else {
        ("unborn".into(), "No commits yet.".into())
    };
    // Exclude Baton's own queue, captures and in-progress capsule, even in repos
    // that have not added a .gitignore rule yet.
    let paths = [".", ":(exclude).relay"];
    let status = git_text(root, &["status", "--short", "--untracked-files=all", "--", paths[0], paths[1]])?;
    let staged = git_text(root, &["diff", "--cached", "--no-ext-diff", "--no-textconv", "--stat", "--", paths[0], paths[1]])?;
    let unstaged = git_text(root, &["diff", "--no-ext-diff", "--no-textconv", "--stat", "--", paths[0], paths[1]])?;
    fs::write(dest, format!("Branch: {branch}\nHEAD: {head}\n\nRecent commits\n{commits}\n\nChanged paths (index/worktree)\n{status}\n\nStaged diff stat\n{staged}\n\nUnstaged diff stat\n{unstaged}\n"))?;
    let changes = if status.is_empty() { "Clean working tree.".into() } else { excerpt(&status, 16, 140) };
    Ok(format!("Branch {} · HEAD {}\n\n    {changes}", excerpt(&branch, 1, 60), excerpt(&head, 1, 40)))
}

fn copy_if_present(source: &Path, dest: &Path) -> Result<bool> {
    match fs::copy(source, dest) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| format!("copying {}", source.display())),
    }
}

fn file_excerpt(path: &Path, words: usize, chars: usize) -> Result<String> {
    let mut prefix = Vec::new();
    File::open(path)?.take(4096).read_to_end(&mut prefix)?;
    Ok(excerpt(&String::from_utf8_lossy(&prefix), words, chars))
}

fn failure_evidence(root: &Path, task: &Task, dest: &Path) -> Result<String> {
    let source = root.join(".relay/evidence").join(task.id.to_string()).join("latest-failure");
    if !source.try_exists()? {
        return Ok("No failing verification has been recorded for this task.".into());
    }
    let names = ["command.txt", "status.txt", "stdout.txt", "stderr.txt"];
    for name in names {
        fs::copy(source.join(name), dest.join(name))
            .with_context(|| format!("capturing test evidence {}", source.join(name).display()))?;
    }
    let mut snippet = file_excerpt(&dest.join("stderr.txt"), 14, 140)?;
    if snippet.is_empty() { snippet = file_excerpt(&dest.join("stdout.txt"), 14, 140)?; }
    let status = file_excerpt(&dest.join("status.txt"), 5, 50)?;
    let command = file_excerpt(&dest.join("command.txt"), 12, 120)?;
    Ok(format!("Command: {command}\n\nResult: {status}\n\n    {snippet}\n\n[Command](evidence/command.txt) · [Result](evidence/status.txt) · [stdout](evidence/stdout.txt) · [stderr](evidence/stderr.txt)"))
}

fn note_section(notes: &str, name: &str) -> Option<String> {
    let mut inside = false;
    let mut body = String::new();
    for line in notes.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            if inside { break; }
            inside = line.trim_start_matches('#').trim().trim_end_matches(':').eq_ignore_ascii_case(name);
        } else if inside && !line.is_empty() {
            body.push_str(line);
            body.push(' ');
        }
    }
    if body.is_empty() { None } else { Some(excerpt(&body, 18, 160)) }
}

fn edit(path: &Path) -> Result<()> {
    let configured = std::env::var("VISUAL").ok().filter(|s| !s.is_empty())
        .or_else(|| std::env::var("EDITOR").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.into());
    // A complete executable path may contain spaces. Otherwise accept an
    // executable name and whitespace-separated options, e.g. "code --wait".
    let mut cmd = if Path::new(&configured).is_file() {
        Command::new(&configured)
    } else {
        let mut tokens = configured.split_whitespace();
        let mut cmd = Command::new(tokens.next().context("empty editor command")?);
        cmd.args(tokens);
        cmd
    };
    let status = cmd.arg(path).status().with_context(|| format!("launching editor {configured}"))?;
    ensure!(status.success(), "Editor exited with {status}; handoff cancelled");
    Ok(())
}

fn write_script(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text)?;
    #[cfg(unix)]
    if path.extension() == Some(OsStr::new("sh")) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

// This wrapper's content is constant across handoffs. Read the active ID from the
// same atomically published file the operator reviews, so a crash cannot pair a
// new launch script with an old brief.
const LATEST_SH: &str = r#"#!/bin/sh
set -eu
dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
IFS= read -r header < "$dir/handoff.md"
id=${header#'<!-- baton-capsule: '}
id=${id%' -->'}
case "$id" in ''|*[!0-9-]*) echo 'Invalid Baton capsule header' >&2; exit 1 ;; esac
exec "$dir/capsules/$id/pass-on.sh"
"#;

const LATEST_PS: &str = r#"$ErrorActionPreference = 'Stop'
$header = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'handoff.md') -TotalCount 1
if ($header -notmatch '^<!-- baton-capsule: ([0-9-]+) -->$') { throw 'Invalid Baton capsule header' }
$script = Join-Path $PSScriptRoot "capsules/$($Matches[1])/pass-on.ps1"
& $script
exit $LASTEXITCODE
"#;

fn publish(relay: &Path, file: &str, content: &str, id: &str) -> Result<()> {
    let temp = relay.join(format!(".{file}.{id}.tmp"));
    write_script(&temp, content)?;
    #[cfg(unix)]
    if file.ends_with(".sh") {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o700))?;
    }
    fs::rename(&temp, relay.join(file)).with_context(|| format!("publishing {file}"))?;
    Ok(())
}

fn build(root: &Path, task: &Task, target: &str, allow_edit: bool) -> Result<PathBuf> {
    let launch = launch_command(target)?;
    let root = root.canonicalize()?;
    let relay = root.join(".relay");
    let capsules = relay.join("capsules");
    fs::create_dir_all(&capsules)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let id = format!("{}-{}-{}", task.id, time.as_nanos(), std::process::id());
    let draft = capsules.join(format!(".draft-{id}"));
    fs::create_dir(&draft)?;

    let staged = (|| -> Result<String> {
        let evidence = draft.join("evidence");
        fs::create_dir(&evidence)?;
        let git = repo_evidence(&root, &evidence.join("git.txt"))?;
        let failure = failure_evidence(&root, task, &evidence)?;
        fs::write(evidence.join("objective.txt"), &task.title)?;
        fs::write(evidence.join("acceptance.txt"), &task.check_cmd)?;
        let notes_path = evidence.join("notes.md");
        let notes_present = copy_if_present(&relay.join("notes").join(format!("{}.md", task.id)), &notes_path)?;
        let notes = if notes_present { fs::read_to_string(&notes_path)? } else { String::new() };
        let section = |name| note_section(&notes, name).unwrap_or_else(|| "None recorded.".into());
        let next = note_section(&notes, "Next action").unwrap_or_else(|| excerpt(&task.title, 30, 200));
        let notes_link = if notes_present { "\n\n[Full task notes](evidence/notes.md)" } else { "" };
        let brief = format!("# Baton handoff\n\nTask #{} · {} → {} · Captured at Unix time {} UTC\n\n## Objective and stopping condition\n\n[Objective](evidence/objective.txt): {}\n\nNext action: {next}\n\nRun the [acceptance command](evidence/acceptance.txt) and require exit code 0.\n\n    {}\n\n## Repository state\n\n{git}\n\n[Changed paths, staged and unstaged stats, recent commits](evidence/git.txt)\n\n## Locked decisions\n\n{}\n\n## Open hypotheses\n\n{}\n\n## Dead ends\n\n{}{notes_link}\n\n## Most recent failing verification\n\n{failure}\n",
            task.id, excerpt(&task.agent, 1, 32), target, time.as_secs(), excerpt(&task.title, 30, 200),
            excerpt(&task.check_cmd, 24, 180), section("Locked decisions"), section("Open hypotheses"), section("Dead ends"));
        let mut brief = brief;
        if let Some(message) = crate::session::notice(&root, task)? {
            fs::write(evidence.join("interruption.txt"), &message)?;
            brief.push_str(&format!("\n## Agent interruption\n\n{}\n\n[Session status](evidence/interruption.txt)\n", excerpt(&message, 20, 180)));
        }
        let brief_path = draft.join("handoff.md");
        let brief = if allow_edit {
            fs::write(&brief_path, &brief)?;
            edit(&brief_path)?;
            let edited = fs::read_to_string(&brief_path)?;
            ensure!(!edited.trim().is_empty(), "Empty handoff; publication cancelled");

            edited
        } else { brief };
        ensure!(brief.split_whitespace().count() <= 350, "Handoff exceeds 350 words. Shorten it and retry.");
        if !allow_edit { fs::write(&brief_path, &brief)?; }
        let prompt = format!("Read .relay/capsules/{id}/handoff.md and its evidence from this workspace. Before editing or executing the task, reply in exactly three lines: goal; constraints and rejected attempts; next action and verification command. Then wait for my approval. After approval I can switch this session out of plan mode.");
        let sh = format!("#!/bin/sh\nset -eu\ndir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\ncd -- \"$dir/../../..\"\nexec {launch} '{prompt}'\n");
        let ps = format!("$ErrorActionPreference = 'Stop'\nPush-Location -LiteralPath (Join-Path $PSScriptRoot '../../..')\ntry {{\n    & {launch} '{prompt}'\n    $code = $LASTEXITCODE\n}} finally {{\n    Pop-Location\n}}\nexit $code\n");
        write_script(&draft.join("pass-on.sh"), &sh)?;
        write_script(&draft.join("pass-on.ps1"), &ps)?;
        Ok(brief)
    })();
    let brief = match staged {
        Ok(brief) => brief,
        Err(error) => {
            let _ = fs::remove_dir_all(&draft);
            return Err(error);
        }
    };
    let archive = capsules.join(&id);
    fs::rename(&draft, &archive)?;
    publish(&relay, "pass-on.sh", LATEST_SH, &id)?;
    publish(&relay, "pass-on.ps1", LATEST_PS, &id)?;
    let current = format!("<!-- baton-capsule: {id} -->\n{}", brief.replace("](evidence/", &format!("](capsules/{id}/evidence/")));
    publish(&relay, "handoff.md", &current, &id)?;
    Ok(archive.join("handoff.md"))
}
