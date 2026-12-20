//! Git trees for the worktree and index are captured separately. A private
//! index lets us include nonignored untracked files without staging them.
use anyhow::{Context, Result, ensure};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

struct Git<'a> {
    root: &'a Path,
    index: Option<PathBuf>,
}

impl Git<'_> {
    fn output(&self, args: &[&str]) -> Result<Output> {
        let mut cmd = Command::new("git");
        cmd.current_dir(self.root)
            .args([
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "color.ui=false",
            ])
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_AUTHOR_NAME", "Baton")
            .env("GIT_AUTHOR_EMAIL", "baton@localhost")
            .env("GIT_COMMITTER_NAME", "Baton")
            .env("GIT_COMMITTER_EMAIL", "baton@localhost");
        if let Some(index) = &self.index {
            cmd.env("GIT_INDEX_FILE", index);
        }
        cmd.output().context("starting Git")
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.output(args)?;
        ensure!(
            out.status.success(),
            "git {} failed: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_owned())
    }

    fn identity(&self) -> Result<String> {
        let branch = self.run(&["rev-parse", "--symbolic-full-name", "--verify", "HEAD"]);
        let head = self.output(&["rev-parse", "--verify", "-q", "HEAD"])?;
        let (name, hash) = if head.status.success() {
            (branch?, String::from_utf8(head.stdout)?)
        } else {
            (self.run(&["symbolic-ref", "HEAD"])?, "unborn".to_string())
        };
        Ok(format!("Baton v1 {name} {}", hash.trim()))
    }

    fn preflight(&self) -> Result<()> {
        ensure!(
            self.run(&["rev-parse", "--show-prefix"])?.is_empty(),
            "open the Git worktree root to use checkpoints"
        );
        ensure!(
            self.run(&["ls-files", "--", ".relay"])?.is_empty(),
            "remove .relay from the Git index before checkpointing"
        );
        let entries = self.run(&["ls-files", "--stage", "-t"])?;
        ensure!(
            !entries
                .lines()
                .any(|s| s.starts_with("S ") || s.starts_with("H 160000") || s.starts_with("M ")),
            "checkpoints require a regular, fully checked out index without submodules or merge conflicts"
        );
        Ok(())
    }

    fn trees(&self, scratch: &Git) -> Result<(String, String)> {
        let staged = self.run(&["write-tree"])?;
        scratch.run(&["read-tree", &staged])?;
        scratch.run(&["add", "-A", "--", ".", ":(exclude).relay"])?;
        let files = scratch.run(&["write-tree"])?;
        ensure!(
            !scratch
                .run(&["ls-files", "--stage"])?
                .lines()
                .any(|line| line.starts_with("160000 ")),
            "nested repositories cannot be checkpointed"
        );
        Ok((staged, files))
    }

    // An addition to the captured tree may already exist as an ignored file
    // on disk. Git's unpack-trees can overwrite it, even in a two-tree merge.
    fn check_additions(&self, files: &str, target: &str) -> Result<()> {
        let paths = self.output(&[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            "--diff-filter=A",
            files,
            target,
            "--",
        ])?;
        ensure!(
            paths.status.success(),
            "could not inspect new rollback paths"
        );
        for name in paths.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
            let name = std::str::from_utf8(name).context("rollback needs UTF-8 paths")?;
            let path = self.root.join(name);
            for part in path.ancestors().take_while(|p| *p != self.root) {
                match fs::symlink_metadata(part) {
                    Ok(info) => ensure!(
                        part != path && info.is_dir() && !info.is_symlink(),
                        "rollback would overwrite an existing file or directory at {}",
                        part.display()
                    ),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(())
    }

    fn save(&self, prefix: &str, staged: &str, files: &str) -> Result<String> {
        let identity = self.identity()?;
        let index = self.run(&["commit-tree", staged, "-m", "Baton index v1"])?;
        let commit = self.run(&["commit-tree", files, "-p", &index, "-m", &identity])?;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let reference = format!("refs/baton/{prefix}-{stamp}");
        self.run(&["update-ref", &reference, &commit, ""])?;
        // Git refs are shared by linked worktrees. Scope the selector to this workspace.
        let directory = self.root.join(".relay/checkpoints");
        fs::create_dir_all(&directory)?;
        fs::write(
            directory.join(reference.strip_prefix("refs/baton/").unwrap()),
            commit,
        )?;
        Ok(reference)
    }
}

pub fn capture(root: &Path, task: i64) -> Result<Option<String>> {
    let git = Git { root, index: None };
    let probe = git.output(&["rev-parse", "--is-inside-work-tree"])?;
    if !probe.status.success() || probe.stdout != b"true\n" {
        return Ok(None);
    }
    git.preflight()?;
    let dir = tempfile::tempdir_in(root.join(".relay"))?;
    let scratch = Git {
        root,
        index: Some(dir.path().join("index")),
    };
    let (staged, files) = git.trees(&scratch)?;
    Ok(Some(git.save(
        &format!("pre-pass-{task}"),
        &staged,
        &files,
    )?))
}

fn select(root: &Path, reference: Option<&str>) -> Result<String> {
    let dir = root.join(".relay/checkpoints");
    ensure!(
        dir.is_dir(),
        "No restorable Baton checkpoint in this workspace"
    );
    if let Some(name) = reference {
        let name = name.strip_prefix("refs/baton/").unwrap_or(name);
        ensure!(
            name.starts_with("pre-pass-") || name.starts_with("recovery-"),
            "invalid Baton checkpoint"
        );
        ensure!(
            name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && dir.join(name).is_file(),
            "unknown checkpoint"
        );
        return Ok(name.to_string());
    }
    fs::read_dir(dir)?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("pre-pass-"))
        .filter_map(|name| Some((name.rsplit('-').next()?.parse::<u128>().ok()?, name)))
        .max()
        .map(|(_, name)| name)
        .context("No pre-pass checkpoint in this workspace")
}

pub fn rollback(root: &Path, reference: Option<&str>, apply: bool) -> Result<String> {
    let name = select(root, reference)?;
    let git = Git { root, index: None };
    git.preflight()?;
    let target = git.run(&[
        "rev-parse",
        "--verify",
        &format!("refs/baton/{name}^{{commit}}"),
    ])?;
    ensure!(
        target == fs::read_to_string(root.join(".relay/checkpoints").join(&name))?,
        "checkpoint reference changed"
    );
    ensure!(
        git.run(&["show", "-s", "--format=%s", &target])? == git.identity()?,
        "branch or HEAD changed since this checkpoint"
    );
    let index = format!("{target}^1");
    let dir = tempfile::tempdir_in(root.join(".relay"))?;
    let scratch = Git {
        root,
        index: Some(dir.path().join("index")),
    };
    let (staged, files) = git.trees(&scratch)?;
    let diff = |a: &str, b: &str| {
        git.run(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--name-status",
            a,
            b,
            "--",
        ])
    };
    let working_changes = diff(&files, &target)?;
    let staged_changes = diff(&staged, &index)?;
    let mut report = format!(
        "Checkpoint refs/baton/{name}\nWorking tree changes\n{working_changes}\nIndex changes\n{staged_changes}\n"
    );
    if working_changes.is_empty() && staged_changes.is_empty() {
        report.push_str("Already at this checkpoint.\n");
    } else if apply {
        git.check_additions(&files, &target)?;
        let backup = git.save("recovery", &staged, &files)?;
        // Use a two-tree merge so Git checks for intervening changes.
        let result = (|| -> Result<()> {
            scratch.run(&["update-index", "--refresh"])?;
            scratch.run(&["read-tree", "-m", "-u", &files, &target])?;
            git.run(&["read-tree", &index])?;
            Ok(())
        })();
        result
            .with_context(|| format!("could not finish rollback. Recovery checkpoint: {backup}"))?;
        report.push_str(&format!("Restored. Recovery checkpoint: {backup}\n"));
    } else {
        report.push_str(&format!(
            "Preview only. To restore, run relay rollback {name} --apply in this workspace.\n"
        ));
    }
    Ok(report)
}
