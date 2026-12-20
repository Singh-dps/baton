use crate::capsule;
use crate::queue::Queue;
use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn status(workspace: &Path, json: bool) -> Result<String> {
    let (root, queue) = open(workspace)?;
    let state = queue.state()?;
    let interruption = state
        .active
        .as_ref()
        .map(|t| crate::session::notice(&root, t))
        .transpose()?
        .flatten();
    if json {
        let mut data = serde_json::to_value(&state)?;
        data["interruption"] = serde_json::to_value(&interruption)?;
        return Ok(format!("{}\n", serde_json::to_string_pretty(&data)?));
    }
    let mut text = String::new();
    if state.paused {
        text.push_str("Queue paused. A successful verify will not start the next task.\n\n");
    }
    text.push_str(&section("Now running", state.active.as_ref()));
    if let Some(message) = interruption {
        text.push_str(&format!("  {message}\n"));
    }
    text.push_str("\nUp next\n");
    if state.pending.is_empty() {
        text.push_str("  (empty)\n");
    }
    for (index, task) in state.pending.iter().enumerate() {
        text.push_str(&format!("  {}. {}\n", index + 1, task_line(task)));
    }
    text.push_str("\nHistory\n");
    if state.history.is_empty() {
        text.push_str("  (empty)\n");
    }
    for task in &state.history {
        text.push_str(&format!("  {}\n", task_line(task)));
    }
    text.push_str(&format!("\nWorkspace: {}\n", root.display()));
    Ok(text)
}

pub fn add(workspace: &Path, title: &str, agent: &str, check: &str, next: bool) -> Result<String> {
    let (_, queue) = open(workspace)?;
    let task = queue.add(title, agent, check, next)?;
    let state = queue.state()?;
    let position = state
        .pending
        .iter()
        .position(|item| item.id == task.id)
        .context("added task missing from the queue")?
        + 1;
    Ok(format!("Added #{} at position {position}.\n", task.id))
}

pub fn move_before(workspace: &Path, id: i64, before: Option<i64>) -> Result<String> {
    let (_, queue) = open(workspace)?;
    queue.move_before(id, before)?;
    Ok(format!("Moved #{id}.\n"))
}

pub fn reorder(workspace: &Path, expected: &[i64], order: &[i64]) -> Result<String> {
    let (_, queue) = open(workspace)?;
    queue.reorder(expected, order)?;
    Ok("Reordered pending tasks.\n".into())
}

pub fn remove(workspace: &Path, id: i64) -> Result<String> {
    let (_, queue) = open(workspace)?;
    queue.remove_pending(id)?;
    Ok(format!("Removed pending #{id}.\n"))
}

pub fn set_check(workspace: &Path, id: i64, command: &str) -> Result<String> {
    let (root, queue) = open(workspace)?;
    let _guard = lock(&root)?;
    queue.set_check(id, command)?;
    Ok(format!("Updated #{id} acceptance command.\n"))
}

pub fn set_paused(workspace: &Path, paused: bool) -> Result<String> {
    let (_, queue) = open(workspace)?;
    queue.set_paused(paused)?;
    Ok(if paused {
        "Queue paused.\n".into()
    } else {
        "Queue resumed.\n".into()
    })
}

pub fn start(workspace: &Path) -> Result<String> {
    let (_, queue) = open(workspace)?;
    let task = queue.start()?;
    Ok(format!(
        "Now running #{id} \"{title}\" on {agent}.\nBaton did not launch an agent.\n",
        id = task.id,
        title = task.title,
        agent = task.agent
    ))
}

pub fn run(workspace: &Path) -> Result<String> {
    let (root, queue) = open(workspace)?;
    let _guard = lock(&root)?;
    let task = queue
        .state()?
        .active
        .context("start a task before running an agent")?;
    crate::session::run(&root, &task)
}

pub fn pass(workspace: &Path, target: &str, edit: bool) -> Result<String> {
    let (root, queue) = open(workspace)?;
    let _guard = lock(&root)?;
    let state = queue.state()?;
    let active = state.active.context("nothing is running")?;
    let target = target.trim();
    ensure!(target != active.agent, "this agent already owns the task");
    capsule::launch_command(target)?;
    let snapshot = crate::checkpoint::capture(&root, active.id)?;
    let handoff = if edit {
        capsule::prepare_edited(&root, &active, target)?
    } else {
        capsule::prepare(&root, &active, target)?
    };
    let passed = queue.pass(active.id, &active.agent, target)?;
    let snapshot_line = match snapshot {
        Some(reference) => format!("Snapshot: {reference}\n"),
        None => "Snapshot: skipped, this workspace is not a Git checkout.\n".into(),
    };
    Ok(format!(
        "Passed #{id} from {from} to {to}.\nHandoff: {handoff}\nLaunch when you choose: {script}\n{snapshot_line}",
        id = passed.id,
        from = active.agent,
        to = passed.agent,
        handoff = handoff.display(),
        script = root
            .join(if cfg!(windows) {
                ".relay/pass-on.ps1"
            } else {
                ".relay/pass-on.sh"
            })
            .display()
    ))
}

pub fn verify(workspace: &Path, advance: bool) -> Result<String> {
    let (root, queue) = open(workspace)?;
    let _guard = lock(&root)?;
    let state = queue.state()?;
    let active = state.active.context("nothing is running")?;
    let command = active.check_cmd.trim();
    if command.is_empty() {
        let evidence = record_failure(
            &root,
            active.id,
            "",
            "not run",
            &[],
            b"Acceptance command is empty.\n",
        )?;
        bail!(
            "verification refused because the acceptance command is empty. Evidence: {}",
            evidence.display()
        );
    }
    #[cfg(windows)]
    let mut shell = Command::new("cmd.exe");
    #[cfg(windows)]
    shell.args(["/D", "/S", "/C"]);
    #[cfg(not(windows))]
    let mut shell = Command::new("sh");
    #[cfg(not(windows))]
    shell.arg("-c");
    let output = shell
        .arg(command)
        .current_dir(&root)
        .output()
        .with_context(|| format!("running acceptance command: {command}"))?;
    if !output.status.success() {
        let evidence = record_failure(
            &root,
            active.id,
            command,
            &output.status.to_string(),
            &output.stdout,
            &output.stderr,
        )?;
        let detail = excerpt_bytes(if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        });
        bail!(
            "verification failed ({status}). {detail} Evidence: {}",
            evidence.display(),
            status = output.status
        );
    }
    clear_failure(&root, active.id)?;
    let next = queue.finish(active.id, &active.agent, advance)?;
    let mut text = format!("Verified #{}.\n", active.id);
    match next {
        Some(task) => text.push_str(&format!(
            "Started #{} \"{}\" on {}.\nBaton did not launch an agent.\n",
            task.id, task.title, task.agent
        )),
        None if advance && state.paused => {
            text.push_str("Queue is paused, so the next task stayed pending.\n");
        }
        None => text.push_str("Nothing new was started.\n"),
    }
    Ok(text)
}

pub fn handoff(workspace: &Path) -> Result<String> {
    let (root, _) = open(workspace)?;
    let path = root.join(".relay/handoff.md");
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok("No handoff has been written for this workspace.\n".into())
        }
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

fn open(workspace: &Path) -> Result<(PathBuf, Queue)> {
    ensure!(
        workspace.is_dir(),
        "workspace does not exist: {}",
        workspace.display()
    );
    let root = workspace.canonicalize()?;
    let dir = root.join(".relay");
    ensure!(
        !dir.is_symlink(),
        "the workspace .relay directory must be local"
    );
    let queue = Queue::open(&root)?;
    let ignore = dir.join(".gitignore");
    if !ignore.try_exists()? {
        match fs::File::create_new(ignore) {
            Ok(mut file) => std::io::Write::write_all(&mut file, b"*\n")?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok((root, queue))
}

fn task_line(task: &crate::queue::Task) -> String {
    format!(
        "#{} {} · {} · {}",
        task.id, task.title, task.agent, task.check_cmd
    )
}

fn section(title: &str, task: Option<&crate::queue::Task>) -> String {
    match task {
        Some(task) => format!("{title}\n  {}\n", task_line(task)),
        None => format!("{title}\n  (none)\n"),
    }
}

fn lock(root: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join(".relay/operation.lock"))?;
    file.try_lock()
        .context("another Baton operation is in progress")?;
    Ok(file)
}

pub fn rollback(workspace: &Path, checkpoint: Option<&str>, apply: bool) -> Result<String> {
    let (root, _) = open(workspace)?;
    let _guard = lock(&root)?;
    crate::checkpoint::rollback(&root, checkpoint, apply)
}

fn record_failure(
    root: &Path,
    task_id: i64,
    command: &str,
    status: &str,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<PathBuf> {
    let base = root.join(".relay/evidence").join(task_id.to_string());
    fs::create_dir_all(&base)?;
    let draft = base.join(format!(".failure-{}", std::process::id()));
    let _ = fs::remove_dir_all(&draft);
    fs::create_dir(&draft)?;
    let write_all = (|| -> Result<()> {
        fs::write(draft.join("command.txt"), command)?;
        fs::write(draft.join("status.txt"), status)?;
        fs::write(draft.join("stdout.txt"), stdout)?;
        fs::write(draft.join("stderr.txt"), stderr)?;
        Ok(())
    })();
    if let Err(error) = write_all {
        let _ = fs::remove_dir_all(&draft);
        return Err(error);
    }
    let dest = base.join("latest-failure");
    let backup = base.join(".latest-failure-previous");
    let _ = fs::remove_dir_all(&backup);
    if dest.exists() {
        fs::rename(&dest, &backup)?;
    }
    if let Err(error) = fs::rename(&draft, &dest) {
        if backup.exists() {
            let _ = fs::rename(&backup, &dest);
        }
        return Err(error).context("publishing verification evidence");
    }
    let _ = fs::remove_dir_all(&backup);
    Ok(dest)
}

fn clear_failure(root: &Path, task_id: i64) -> Result<()> {
    let dest = root
        .join(".relay/evidence")
        .join(task_id.to_string())
        .join("latest-failure");
    if dest.exists() {
        fs::remove_dir_all(dest)?;
    }
    Ok(())
}

fn excerpt_bytes(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut excerpt: String = text.chars().take(240).collect();
    if text.chars().count() > 240 {
        excerpt.push('…');
    }
    excerpt.split_whitespace().collect::<Vec<_>>().join(" ")
}
