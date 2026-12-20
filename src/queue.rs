use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Task {
    pub id: i64,
    pub title: String,
    pub agent: String,
    pub check_cmd: String,
    pub status: String,
}

#[derive(Debug, Serialize)]
pub struct State {
    pub active: Option<Task>,
    pub pending: Vec<Task>,
    pub history: Vec<Task>,
    pub paused: bool,
}

pub struct Queue {
    db: Connection,
}

impl Queue {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join(".relay");
        fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join("state.sqlite3");
        let db = Connection::open(&path).with_context(|| format!("opening {}", path.display()))?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS tasks (
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                agent TEXT NOT NULL,
                check_cmd TEXT NOT NULL,
                status TEXT NOT NULL,
                position INTEGER,
                finished_order INTEGER UNIQUE,
                CHECK (
                    (status = 'pending' AND position IS NOT NULL AND finished_order IS NULL) OR
                    (status = 'active' AND position IS NULL AND finished_order IS NULL) OR
                    (status = 'completed' AND position IS NULL AND finished_order IS NOT NULL)
                )
             );
             CREATE UNIQUE INDEX IF NOT EXISTS one_active ON tasks(status) WHERE status = 'active';
             CREATE INDEX IF NOT EXISTS queue_order ON tasks(status, position);
             CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                paused INTEGER NOT NULL CHECK (paused IN (0, 1))
             );
             INSERT OR IGNORE INTO settings(id, paused) VALUES (1, 0);
             CREATE TABLE IF NOT EXISTS passes (
                id INTEGER PRIMARY KEY,
                task_id INTEGER NOT NULL REFERENCES tasks(id),
                from_agent TEXT NOT NULL,
                to_agent TEXT NOT NULL,
                created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
             );
             COMMIT;",
        )?;
        Ok(Self { db })
    }

    fn write(&self) -> Result<Transaction<'_>> {
        Ok(Transaction::new_unchecked(
            &self.db,
            TransactionBehavior::Immediate,
        )?)
    }

    pub fn state(&self) -> Result<State> {
        let tx = self.db.unchecked_transaction()?;
        let mut state = State {
            active: None,
            pending: Vec::new(),
            history: Vec::new(),
            paused: tx.query_row("SELECT paused FROM settings WHERE id = 1", [], |row| row.get(0))?,
        };
        {
            let mut stmt = tx.prepare(
                "SELECT id, title, agent, check_cmd, status FROM tasks
                 ORDER BY position ASC, finished_order DESC, id ASC",
            )?;
            for row in stmt.query_map([], read_task)? {
                let task = row?;
                match task.status.as_str() {
                    "active" => state.active = Some(task),
                    "pending" => state.pending.push(task),
                    "completed" => state.history.push(task),
                    _ => bail!("unrecognized task status in database"),
                }
            }
        }
        tx.commit()?;
        Ok(state)
    }

    pub fn add(&self, title: &str, agent: &str, check_cmd: &str, next: bool) -> Result<Task> {
        let title = field(title, "task title")?;
        let agent = field(agent, "agent")?;
        ensure!(!check_cmd.contains('\0'), "verification command contains a null byte");
        let tx = self.write()?;
        let position: i64 = tx.query_row(
            "SELECT CASE WHEN ?1 THEN COALESCE(MIN(position), 0) - 1
                         ELSE COALESCE(MAX(position), 0) + 1 END
             FROM tasks WHERE status = 'pending'",
            [next],
            |row| row.get(0),
        )?;
        let task = tx.query_row(
            "INSERT INTO tasks(title, agent, check_cmd, status, position)
             VALUES (?1, ?2, ?3, 'pending', ?4) RETURNING id, title, agent, check_cmd, status",
            params![title, agent, check_cmd, position],
            read_task,
        )?;
        tx.commit()?;
        Ok(task)
    }

    /// Explicitly starting a task overrides the queue's pause for this start only.
    pub fn start(&self) -> Result<Task> {
        let tx = self.write()?;
        let active: Option<i64> = tx
            .query_row("SELECT id FROM tasks WHERE status = 'active'", [], |row| row.get(0))
            .optional()?;
        ensure!(active.is_none(), "a task is already running");
        let task = start_first(&tx)?.context("the queue is empty")?;
        tx.commit()?;
        Ok(task)
    }

    pub fn set_paused(&self, paused: bool) -> Result<()> {
        self.db.execute("UPDATE settings SET paused = ?1 WHERE id = 1", [paused])?;
        Ok(())
    }

    /// Replace the acceptance command on a task that is still pending or running.
    pub fn set_check(&self, id: i64, check_cmd: &str) -> Result<Task> {
        let check_cmd = field(check_cmd, "acceptance command")?;
        let tx = self.write()?;
        let task = tx
            .query_row(
                "UPDATE tasks SET check_cmd = ?1
                 WHERE id = ?2 AND status IN ('pending', 'active')
                 RETURNING id, title, agent, check_cmd, status",
                params![check_cmd, id],
                read_task,
            )
            .optional()?
            .context("task is not pending or running")?;
        tx.commit()?;
        Ok(task)
    }

    /// Drop a task that has not started. Active and completed rows stay put.
    pub fn remove_pending(&self, id: i64) -> Result<()> {
        let tx = self.write()?;
        let changed = tx.execute(
            "DELETE FROM tasks WHERE id = ?1 AND status = 'pending'",
            [id],
        )?;
        ensure!(changed == 1, "task is not pending");
        tx.commit()?;
        Ok(())
    }

    /// Move a pending item immediately before another pending item, or to the end.
    pub fn move_before(&self, id: i64, before: Option<i64>) -> Result<()> {
        let tx = self.write()?;
        let mut order = pending_order(&tx)?;
        let previous = order.iter().position(|v| *v == id).context("task is not pending")?;
        if before != Some(id) {
            order.remove(previous);
            let target = match before {
                Some(anchor) => order.iter().position(|v| *v == anchor).context("destination task is not pending")?,
                None => order.len(),
            };
            order.insert(target, id);
            save_order(&tx, &order)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn reorder(&self, expected: &[i64], order: &[i64]) -> Result<()> {
        let tx = self.write()?;
        let mut ids = pending_order(&tx)?;
        ensure!(ids == expected, "Queue changed. Review the new order and try again.");
        ids.sort_unstable();
        let mut proposed = order.to_vec();
        proposed.sort_unstable();
        ensure!(ids == proposed, "Reorder must contain every pending task exactly once");
        save_order(&tx, order)?;
        tx.commit()?;
        Ok(())
    }

    pub fn pass(&self, id: i64, expected_agent: &str, target: &str) -> Result<Task> {
        let expected_agent = field(expected_agent, "current agent")?;
        let target = field(target, "target agent")?;
        ensure!(expected_agent != target, "this agent already owns the task");
        let tx = self.write()?;
        let task = tx.query_row(
            "UPDATE tasks SET agent = ?1 WHERE id = ?2 AND agent = ?3 AND status = 'active'
             RETURNING id, title, agent, check_cmd, status",
            params![target, id, expected_agent],
            read_task,
        ).optional()?.context("active task or its agent changed; refresh before passing")?;
        tx.execute(
            "INSERT INTO passes(task_id, from_agent, to_agent) VALUES (?1, ?2, ?3)",
            params![id, expected_agent, target],
        )?;
        tx.commit()?;
        Ok(task)
    }

    /// The caller verifies the stopping condition before invoking this operation.
    /// Returns the next task only when this transaction also starts it.
    pub fn finish(&self, id: i64, expected_agent: &str, auto: bool) -> Result<Option<Task>> {
        let expected_agent = field(expected_agent, "current agent")?;
        let tx = self.write()?;
        let changed = tx.execute(
            "UPDATE tasks SET status = 'completed',
             finished_order = (SELECT COALESCE(MAX(finished_order), 0) + 1 FROM tasks)
             WHERE id = ?1 AND agent = ?2 AND status = 'active'",
            params![id, expected_agent],
        )?;
        ensure!(changed == 1, "active task or its agent changed; refresh before finishing");
        let paused: bool = tx.query_row("SELECT paused FROM settings WHERE id = 1", [], |row| row.get(0))?;
        let next = if auto && !paused { start_first(&tx)? } else { None };
        tx.commit()?;
        Ok(next)
    }
}

fn pending_order(tx: &Transaction<'_>) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare("SELECT id FROM tasks WHERE status = 'pending' ORDER BY position, id")?;
    let rows = stmt.query_map([], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn save_order(tx: &Transaction<'_>, order: &[i64]) -> Result<()> {
    let mut change = tx.prepare("UPDATE tasks SET position = ?1 WHERE id = ?2")?;
    for (position, task_id) in order.iter().enumerate() {
        change.execute(params![i64::try_from(position)?, task_id])?;
    }
    Ok(())
}

fn field<'a>(value: &'a str, name: &str) -> Result<&'a str> {
    let value = value.trim();
    ensure!(!value.is_empty(), "{name} is required");
    ensure!(!value.contains('\0'), "{name} contains a null byte");
    Ok(value)
}

fn read_task(row: &Row<'_>) -> rusqlite::Result<Task> {
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        agent: row.get(2)?,
        check_cmd: row.get(3)?,
        status: row.get(4)?,
    })
}

fn start_first(tx: &Transaction<'_>) -> Result<Option<Task>> {
    Ok(tx.query_row(
        "UPDATE tasks SET status = 'active', position = NULL
         WHERE id = (SELECT id FROM tasks WHERE status = 'pending' ORDER BY position, id LIMIT 1)
         RETURNING id, title, agent, check_cmd, status",
        [],
        read_task,
    ).optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::{Arc, Barrier}, thread};
    use tempfile::tempdir;

    #[test]
    fn pass_preserves_task_and_queue_order_across_restart() -> Result<()> {
        let dir = tempdir()?;
        let queue = Queue::open(dir.path())?;
        let fix = queue.add("Fix parser", "claude", "cargo test parser", false)?;
        queue.start()?;
        let docs = queue.add("Update docs", "agy", "", false)?;
        let review = queue.add("Review fix", "grok", "", true)?;
        let lint = queue.add("Run lint", "claude", "", false)?;
        queue.move_before(lint.id, Some(docs.id))?;
        ensure!(queue.move_before(review.id, Some(fix.id)).is_err());
        let passed = queue.pass(fix.id, "claude", "grok")?;
        assert_eq!(passed.id, fix.id);
        assert_eq!(passed.check_cmd, "cargo test parser");
        assert!(queue.finish(fix.id, "claude", true).is_err());
        drop(queue);
        let queue = Queue::open(dir.path())?;
        let state = queue.state()?;
        assert_eq!(state.active.unwrap().agent, "grok");
        assert_eq!(state.pending.iter().map(|t| t.id).collect::<Vec<_>>(), [review.id, lint.id, docs.id]);
        assert_eq!(queue.finish(fix.id, "grok", true)?.unwrap().id, review.id);
        assert!(queue.finish(fix.id, "grok", true).is_err());
        assert_eq!(queue.state()?.history[0].id, fix.id);
        Ok(())
    }

    #[test]
    fn pause_only_suppresses_automatic_starts() -> Result<()> {
        let dir = tempdir()?;
        let queue = Queue::open(dir.path())?;
        queue.add("A", "grok", "", false)?;
        let b = queue.add("B", "grok", "", true)?;
        queue.set_paused(true)?;
        assert!(queue.state()?.paused);
        assert_eq!(queue.start()?.id, b.id);
        assert!(queue.start().is_err());
        assert!(queue.finish(b.id, "grok", true)?.is_none());
        assert_eq!(queue.state()?.pending.len(), 1);
        assert!(queue.state()?.active.is_none());
        assert!(queue.state()?.paused);
        Ok(())
    }

    #[test]
    fn set_check_updates_a_running_task_and_rejects_a_finished_one() -> Result<()> {
        let dir = tempdir()?;
        let queue = Queue::open(dir.path())?;
        let running = queue.add("Run", "grok", "Ran", false)?;
        queue.start()?;
        assert!(queue.set_check(running.id, "  ").is_err());
        let updated = queue.set_check(running.id, "python3 -c 'print(1)'")?;
        assert_eq!(updated.check_cmd, "python3 -c 'print(1)'");
        queue.finish(running.id, "grok", false)?;
        assert!(queue.set_check(running.id, "true").is_err());
        Ok(())
    }

    #[test]
    fn remove_pending_rejects_the_running_task() -> Result<()> {
        let dir = tempdir()?;
        let queue = Queue::open(dir.path())?;
        let running = queue.add("Running", "grok", "true", false)?;
        let waiting = queue.add("Waiting", "grok", "true", false)?;
        queue.start()?;
        assert!(queue.remove_pending(running.id).is_err());
        queue.remove_pending(waiting.id)?;
        assert!(queue.state()?.pending.is_empty());
        assert_eq!(queue.state()?.active.unwrap().id, running.id);
        Ok(())
    }

    #[test]
    fn competing_completions_advance_once() -> Result<()> {
        let dir = tempdir()?;
        let q = Queue::open(dir.path())?;
        let first = q.add("First", "grok", "true", false)?;
        let next = q.add("Second", "grok", "true", false)?;
        q.start()?;
        let a = Queue::open(dir.path())?;
        let b = Queue::open(dir.path())?;
        let barrier = Arc::new(Barrier::new(2));
        let jobs = [a, b].map(|client| {
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                client.finish(first.id, "grok", true).is_ok()
            })
        });
        assert_eq!(jobs.map(|job| job.join().unwrap()).into_iter().filter(|ok| *ok).count(), 1);
        let state = q.state()?;
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.active.unwrap().id, next.id);
        Ok(())
    }
}
