#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::Deserialize;
use std::{env, path::{Path, PathBuf}, process::Command};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Action {
    Status,
    Add { title: String, agent: String, check: String, next: bool },
    Reorder { expected: String, order: String },
    Rollback { checkpoint: Option<String> },
    Pause { paused: bool },
    Remove { id: i64 },
    SetCheck { id: i64, check: String },
    Start,
    Pass { agent: String },
    Verify { advance: bool },
    Handoff,
}

impl Action {
    fn args(self) -> Vec<String> {
        match self {
            Self::Status => vec!["status".into(), "--json".into()],
            Self::Add { title, agent, check, next } => vec![
                "queue".into(), if next { "next" } else { "add" }.into(), title,
                "--agent".into(), agent, "--check".into(), check,
            ],
            Self::Reorder { expected, order } => vec![
                "queue".into(), "reorder".into(), "--expected".into(), expected, "--order".into(), order,
            ],
            Self::Rollback { checkpoint: None } => vec!["rollback".into()],
            Self::Rollback { checkpoint: Some(name) } => vec!["rollback".into(), name, "--apply".into()],
            Self::Pause { paused } => vec!["queue".into(), if paused { "pause" } else { "resume" }.into()],
            Self::Remove { id } => vec!["queue".into(), "remove".into(), id.to_string()],
            Self::SetCheck { id, check } => vec!["queue".into(), "set-check".into(), id.to_string(), check],
            Self::Start => vec!["start".into()],
            Self::Pass { agent } => vec!["pass".into(), agent],
            Self::Verify { advance } => {
                let mut args = vec!["verify".into()];
                if advance { args.push("--advance".into()); }
                args
            }
            Self::Handoff => vec!["handoff".into()],
        }
    }
}

fn relay_binary() -> PathBuf {
    if let Some(path) = env::var_os("BATON_RELAY_BIN") {
        return PathBuf::from(path);
    }
    let executable = if cfg!(windows) { "relay.exe" } else { "relay" };
    if let Ok(current) = env::current_exe() {
        let sibling = current.with_file_name(executable);
        if sibling.is_file() { return sibling; }
    }
    if cfg!(debug_assertions) {
        let local = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/debug").join(executable);
        if local.is_file() { return local; }
    }
    PathBuf::from(executable)
}

#[tauri::command]
async fn relay(workspace: String, action: Action) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let path = Path::new(&workspace);
        if !path.is_absolute() || !path.is_dir() {
            return Err("Folder unavailable. Choose its location again.".into());
        }
        let binary = relay_binary();
        let output = Command::new(&binary)
            .arg("--workspace").arg(path).args(action.args())
            .output().map_err(|err| format!("Could not run {}: {err}. Build the relay CLI or set BATON_RELAY_BIN.", binary.display()))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if output.status.success() {
            return Ok(stdout);
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(if stderr.trim().is_empty() {
            format!("relay exited with {}. {}", output.status, stdout.trim())
        } else { stderr.trim().to_owned() })
    }).await.map_err(|err| err.to_string())?
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![relay])
        .run(tauri::generate_context!())
        .expect("could not start Baton");
}
