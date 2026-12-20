# Continue Baton in Grok Build

From the repository root, start Grok Build with this command.

```sh
grok --permission-mode plan "Read PASS-ON.md and inspect git status including untracked files. Reply in three lines with the goal, constraints, and next test. Wait for approval before editing."
```

## Goal and next action

Baton is a local macOS and Windows switchboard for coding agents. The first quota failover test passes. The next slice is **interactive session capture**. Add a PTY-backed interactive launch beside the existing single-turn runner in `src/session.rs`. Stream input, output and terminal resize events. Keep combined PTY output explicitly labeled and preserve separate stdout and stderr for the single-turn path. Reuse the interruption detection and workspace lock. Start with a local fixture executable.

Stop when `cargo test --locked --offline` passes, including a fixture that exits on a quota error during an interactive session, and a later invocation can pass the same task to Grok Build with a short linked interruption record. Preserve the existing test for a single advance after verification.

## Working tree and decisions

Inspect `git status --short --untracked-files=all` and preserve local changes before picking up work.

- `src/main.rs` and `src/ops.rs` expose the CLI. The Tauri bridge in `desktop/src-tauri/src/main.rs` invokes the same binary. Both use the workspace's `.relay/state.sqlite3`. No background daemon yet.
- `src/queue.rs` uses SQLite transactions. Play Next inserts first, Add to Queue appends and group reorder rejects stale requests. Pass transfers one active ID. Only verified success can complete a task. Pause blocks auto-advance.
- `relay run` deliberately invokes the assigned provider once with `-p`. It streams and records its output under `.relay/sessions/`. Common quota and timeout phrases are heuristics. After the process exits, check `relay status` or click Refresh. Use `relay pass grok-build`, review `.relay/handoff.md` and run `.relay/pass-on.sh` or `.relay/pass-on.ps1` for interactive plan-mode read-back. Tests use fixture executables and spend no credits.
- `src/capsule.rs` generates a model-free brief, versioned evidence and shell/PowerShell launchers for Grok Build, Claude Code and Antigravity. The developer runs the script explicitly. Provider plan mode requests a three-line read-back. Live agent behavior and enforcement remain unverified.
- `src/checkpoint.rs` records separate working and staged trees under `refs/baton/`. Preview with `relay rollback`, then restore a named ref with `--apply`. This creates a recovery checkpoint and preserves queue state. Git may overwrite ignored files during two-tree merges, so retain the collision check. Use the Git root and keep HEAD and branch fixed. Older refs without a local checkpoint receipt are unsupported.
- `desktop/src/App.tsx` owns folder selection, task creation, reordering, verification, handoff review and rollback confirmation. The Windows path helpers have tests. Native Windows and desktop clicks still need validation.

## Reproduce locally

Run from this directory. Install desktop packages with `npm ci --prefix desktop` on a fresh checkout. Omit `--offline` on the first build to populate Cargo's dependency cache.

```sh
cargo build --locked
cargo test --locked --offline
node --experimental-strip-types --test desktop/src/*.test.ts
npm run build --prefix desktop
cargo build --manifest-path desktop/src-tauri/Cargo.toml --locked --offline
```

On macOS, `sh desktop/build-mac.sh` rebuilds the local ad-hoc signed `target/Baton.app` with its CLI. For development use `npm start --prefix desktop` after building the CLI. Keep this engineering handoff separate from the per-task `.relay/handoff.md`.

## Verification record

The Mac build passed 5 queue tests, 7 CLI integration tests and 11 desktop logic tests. TypeScript, Vite, Tauri and bundle signature verification passed. The native window check was interrupted. No paid agent session was started. Embedded terminals, a live session monitor, MCP lookup and model-based summaries are pending.
