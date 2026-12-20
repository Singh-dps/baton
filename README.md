# Baton

**Pass a coding task from one agent to another, with the failing test, the decisions, and the next step attached.**

I started Baton because switching coding tools halfway through a bug fix always left me answering the same questions. Why did we keep that API? Which fix did we already try? What was the exact command that failed?

Git has the diff. I wanted a small, readable file beside it that could answer those questions, even after the first agent ran out of credits.

Baton is my personal project to explore that idea. It pairs a Rust CLI called `relay` with a Tauri desktop app. Both use the same local task queue. The current adapters target **Claude Code**, **Grok Build**, and **Google Antigravity**.

## A handoff in practice

Suppose Claude Code hits a limit while fixing a parser. You have a review queued next and a docs update after that. From the project root, run `relay pass grok-build`.

| | Before the pass | After the pass |
| --- | --- | --- |
| Active | #1 Fix parser · Claude Code | #1 Fix parser · Grok Build |
| Up next | #3 Review parser fix | #3 Review parser fix |
| Later | #2 Update docs | #2 Update docs |

Baton takes a Git checkpoint and writes a brief capped at 350 words. Here’s the kind of context you can give the incoming agent.

> **Goal** — Preserve empty fields when parsing a trailing comma.<br>
> **Locked decision** — Keep the public return type. Existing callers rely on it.<br>
> **Dead end** — Trimming the input broke quoted whitespace.<br>
> **Next action** — Check whether the parser flushes the final field at end of input.<br>
> **Done when** — `cargo test trailing_comma` exits with code 0.

The queue supplies the goal and acceptance command. Git supplies the branch, changed paths, staged and unstaged stats, and recent commits. You supply the reasoning in `.relay/notes/<task-id>.md` under **Locked decisions**, **Open hypotheses**, **Dead ends**, and **Next action**. Use `relay pass grok-build --edit` to review the draft in your editor.

## Try it without an agent account

With Git and Rust 1.89 or newer installed, clone the project and build the CLI.

```sh
git clone https://github.com/Singh-dps/baton.git
cd baton
cargo build --locked
```

Run this demo from the checkout in a macOS shell. It creates a temporary Git workspace. The first check fails on purpose so you can see what the next agent receives.

```sh
relay="$PWD/target/debug/relay"
demo=$(mktemp -d)
git init -q "$demo"
(
  cd "$demo" || exit 1
  printf 'broken\n' > parser.txt
  "$relay" queue add "Fix parser" --agent claude --check "grep -q fixed parser.txt"
  "$relay" start
  "$relay" queue add "Update docs" --agent antigravity --check "test -s README.md"
  "$relay" queue next "Review parser fix" --agent grok-build --check "git diff --check"
  "$relay" verify || echo "Expected failure recorded"
  "$relay" pass grok-build
  "$relay" handoff

  printf 'fixed\n' > parser.txt
  "$relay" verify --advance
  "$relay" status
)
```

You should see **Review parser fix** running, **Update docs** waiting, and **Fix parser** in history. Open `$demo/.relay/handoff.md` to inspect the saved failure and its evidence links.

## Use it on a project

Run `cargo install --path . --locked` from the Baton checkout to put `relay` on your Cargo path. Then switch to the root of a trusted project. The CLI defaults to the current directory. You can also pass `--workspace <directory>` before any command.

| Action | Command |
| --- | --- |
| Append a task | `relay queue add "Fix parser" --agent claude --check "cargo test parser"` |
| Pick the next task | `relay queue next "Review parser" --agent grok-build --check "git diff --check"` |
| Activate the first pending task | `relay start` |
| Run the assigned provider once | `relay run` |
| Switch the active task to another agent | `relay pass grok-build --edit` |
| Read the latest brief | `relay handoff` |
| Run the acceptance command and advance on success | `relay verify --advance` |
| Hold or resume automatic advancement | `relay queue pause` · `relay queue resume` |
| Preview a restore | `relay rollback` |

**Starting and passing are local operations.** To use a real agent, install and sign in to its CLI (`claude`, `grok`, or `agy`). The optional `relay run` command launches one agent turn, captures separate output streams, and flags common quota and timeout messages. It can use provider credits. A failed check keeps the task active.

For an interactive handoff, review the brief and run `./.relay/pass-on.sh` on macOS or `.\.relay\pass-on.ps1` in PowerShell. The launcher requests plan mode and asks the agent to state the goal, constraints, and verification step in three lines before waiting for approval.

## Desktop app

With Node.js 24, npm, Rust, and the native Tauri build prerequisites installed, run these commands from the checkout.

```sh
cargo build --locked
npm ci --prefix desktop
npm start --prefix desktop
```

Choose a folder, add tasks, and drag them into order. Select several tasks to move them as a group, or use **Alt + ↑ / ↓**. The desktop also lets you inspect the handoff, edit the acceptance command, and preview a rollback. Click **Refresh** to pick up changes from another terminal.

On macOS, `sh desktop/build-mac.sh` builds a local, ad-hoc signed app at `target/Baton.app`.

## Where your work goes

- **Local state** lives under `.relay/`. It includes the SQLite queue, session logs, captured test output, and versioned handoffs. Review the brief and linked evidence before sharing. Logs can contain sensitive output.
- **Git checkpoints** live under `refs/baton/` and include staged, unstaged, and eligible untracked files. Stop active writers, preview with `relay rollback`, then use the named restore command it prints. Baton saves a recovery checkpoint first. Restoring requires the original branch and HEAD.
- **Verification** runs the task’s shell command in the selected folder. Check that command before running it.

## Development status

This is an early working prototype. The macOS build and fixture-based tests cover queue ordering, quota interruption, handoff, verification, and rollback. Native Windows behavior and live provider sessions still need validation. Interactive terminal capture is the next milestone.

```sh
cargo test --locked
node --experimental-strip-types --test desktop/src/*.test.ts
npm run build --prefix desktop
```

The [end-to-end tests](tests/cli.rs) use stand-in agents. The [development handoff](PASS-ON.md) records the implementation decisions and the next test to write.
