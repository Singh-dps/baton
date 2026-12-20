import { useEffect, useRef, useState, type FormEvent, type MouseEvent } from "react";
import { Brief } from "./brief";
import { chooseFolders } from "./dialog";
import { folderName, folderParent, isFolderPath, loadFolders, rememberFolder, saveFolders } from "./folders";
import { nudge, reorder } from "./order";
import { errorText, readQueue, relay } from "./relay";
import { AGENTS, agentLabel, type QueueState, type Task } from "./types";

const WORKSPACE_KEY = "baton.workspace";

type Undo = { id: number; title: string; position: number };

function AgentChip({ id }: { id: string }) {
  return (
    <span className="agent" data-agent={id}>
      <i aria-hidden="true" />
      {agentLabel(id)}
    </span>
  );
}

function Grip() {
  return (
    <span className="grip" aria-hidden="true">
      <i /><i /><i /><i /><i /><i />
    </span>
  );
}

export function App() {
  const [folders, setFolders] = useState(loadFolders);
  const [connected, setConnected] = useState("");
  const [queue, setQueue] = useState<QueueState | null>(null);
  const [error, setError] = useState("");
  const [undo, setUndo] = useState<Undo | null>(null);
  const [busy, setBusy] = useState(false);
  const [selected, setSelected] = useState<number[]>([]);
  const [anchor, setAnchor] = useState<number | null>(null);
  const [dropBefore, setDropBefore] = useState<number | null | undefined>(undefined);
  const [dragging, setDragging] = useState(false);
  const [handoff, setHandoff] = useState("");
  const [passAgent, setPassAgent] = useState("grok-build");
  const [checkDraft, setCheckDraft] = useState("");
  const [rollback, setRollback] = useState({ text: "", checkpoint: "" });
  const preview = useRef<HTMLDialogElement>(null);

  async function refresh(path: string) {
    const next = await readQueue(path);
    setQueue(next);
    setConnected(path);
    localStorage.setItem(WORKSPACE_KEY, path);
  }

  useEffect(() => {
    setCheckDraft(queue?.active?.check_cmd ?? "");
  }, [queue?.active?.id, queue?.active?.check_cmd]);

  useEffect(() => {
    const stored = localStorage.getItem(WORKSPACE_KEY) ?? "";
    if (!isFolderPath(stored)) {
      if (stored) localStorage.removeItem(WORKSPACE_KEY);
      return;
    }
    setFolders((current) => {
      const next = rememberFolder(current, stored);
      saveFolders(next);
      return next;
    });
    refresh(stored).catch((caught) => setError(errorText(caught)));
  }, []);

  function keepFolders(next: string[]) {
    setFolders(next);
    saveFolders(next);
  }

  async function openFolder(path: string) {
    setBusy(true);
    setError("");
    setUndo(null);
    setSelected([]);
    setAnchor(null);
    setHandoff("");
    try {
      await refresh(path);
    } catch (caught) {
      setError(errorText(caught));
    } finally {
      setBusy(false);
    }
  }

  async function addFolders() {
    setError("");
    try {
      const picked = await chooseFolders();
      if (picked.length === 0) return;
      const next = [...picked].reverse().reduce(rememberFolder, folders);
      keepFolders(next);
      await openFolder(picked[0]);
    } catch (caught) {
      setError(errorText(caught));
    }
  }

  function removeFolder(path: string) {
    const next = folders.filter((item) => item !== path);
    keepFolders(next);
    if (connected !== path) return;
    setQueue(null);
    setConnected("");
    setHandoff("");
    setUndo(null);
    localStorage.removeItem(WORKSPACE_KEY);
    const fallback = next[0];
    if (fallback) void openFolder(fallback);
  }

  async function run(task: () => Promise<string | void>, options?: { keepUndo?: boolean }) {
    const path = connected.trim();
    if (!path) {
      setError("Add a folder before changing its queue.");
      return;
    }
    setBusy(true);
    setError("");
    if (!options?.keepUndo) setUndo(null);
    try {
      await task();
      await refresh(path);
    } catch (caught) {
      setError(errorText(caught));
      if (connected) await refresh(connected).catch(() => undefined);
    } finally {
      setBusy(false);
    }
  }

  async function verify(advance: boolean) {
    const active = queue?.active;
    const check = checkDraft.trim();
    if (active && check !== active.check_cmd && !check) {
      setError("An acceptance command has to be a shell command.");
      return;
    }
    await run(async () => {
      if (active && check !== active.check_cmd) {
        await relay(connected, { kind: "set_check", id: active.id, check });
      }
      await relay(connected, { kind: "verify", advance });
    });
  }

  async function enqueue(form: HTMLFormElement, next: boolean) {
    const data = new FormData(form);
    const title = String(data.get("title") ?? "").trim();
    const agent = String(data.get("agent") ?? "claude");
    const check = String(data.get("check") ?? "").trim();
    if (!title || !check) {
      setError("A task needs a title and an acceptance command.");
      return;
    }
    await run(async () => {
      const text = await relay(connected, {
        kind: "add",
        title,
        agent,
        check,
        next,
      });
      const added = text.match(/Added #(\d+) at position (\d+)/);
      if (added) setUndo({ id: Number(added[1]), title, position: Number(added[2]) });
      form.reset();
    }, { keepUndo: true });
  }

  async function applyOrder(nextIds: number[]) {
    const path = connected.trim();
    const current = queue?.pending.map((task) => task.id) ?? [];
    if (busy || !path || nextIds.join() === current.join()) return;
    await run(() => relay(path, { kind: "reorder", expected: current.join(), order: nextIds.join() }));
  }

  async function restore(checkpoint: string | null) {
    await run(async () => {
      const result = await relay(connected, { kind: "rollback", checkpoint });
      const ref = result.match(/^Checkpoint (refs\/baton\/pre-pass-\d+-\d+)$/m);
      setRollback({
        text: result.split("Preview only.")[0].trim(),
        checkpoint: !checkpoint && result.includes("Preview only.") ? ref?.[1] ?? "" : "",
      });
      preview.current?.showModal();
    });
  }

  function choose(task: Task, event: MouseEvent<HTMLElement>) {
    const ids = queue?.pending.map((item) => item.id) ?? [];
    if (event.shiftKey && anchor !== null) {
      const start = ids.indexOf(anchor);
      const end = ids.indexOf(task.id);
      if (start >= 0 && end >= 0) {
        const [from, to] = start < end ? [start, end] : [end, start];
        setSelected(ids.slice(from, to + 1));
        return;
      }
    }
    if (event.metaKey || event.ctrlKey) {
      setSelected((current) =>
        current.includes(task.id) ? current.filter((id) => id !== task.id) : [...current, task.id],
      );
    } else {
      setSelected([task.id]);
    }
    setAnchor(task.id);
  }

  function readDrag(event: { dataTransfer: DataTransfer }) {
    const ids = event.dataTransfer.getData("application/x-baton-ids");
    return ids ? ids.split(",").map(Number) : selected;
  }

  const pending = queue?.pending ?? [];
  const others = AGENTS.filter((agent) => agent.id !== queue?.active?.agent);
  const passTarget = others.some((agent) => agent.id === passAgent) ? passAgent : others[0]?.id ?? "";
  const folder = folderName(connected);

  return (
    <div className="app">
      <dialog ref={preview} aria-labelledby="restore-heading">
        <h2 id="restore-heading">Restore workspace</h2>
        <pre>{rollback.text}</pre>
        {rollback.checkpoint && (
          <p>Stop any running agents before restoring. Baton will save a recovery checkpoint and restore the listed file and staging changes.</p>
        )}
        <div className="actions">
          <button type="button" autoFocus onClick={() => preview.current?.close()}>
            {rollback.checkpoint ? "Cancel" : "Close"}
          </button>
          {rollback.checkpoint && (
            <button type="button" className="primary" disabled={busy} onClick={() => {
              preview.current?.close();
              void restore(rollback.checkpoint);
            }}>Restore checkpoint</button>
          )}
        </div>
      </dialog>
      <header className="top">
        <div className="brand">
          <span className="mark" aria-hidden="true">B</span>
          <div>
            <h1>Baton</h1>
            <p>{folder ? folder : "One queue. Whichever agent is free."}</p>
          </div>
        </div>
        <div className="actions">
          {connected && <button type="button" disabled={busy} onClick={() => run(async () => { setHandoff(""); })}>Refresh</button>}
          <button className="primary" type="button" disabled={busy} onClick={() => void addFolders()}>
            Add folder
          </button>
        </div>
      </header>

      <div className="workspace-body">
      {folders.length > 0 ? (
        <section className="folders" aria-label="Folders">
          {folders.map((path) => (
            <div key={path} className={path === connected ? "folder active" : "folder"}>
              <button type="button" className="folder-open" disabled={busy} onClick={() => { keepFolders(rememberFolder(folders, path)); void openFolder(path); }}>
                <strong>{folderName(path)}</strong>
                <small>{folderParent(path)}</small>
              </button>
              <button type="button" className="folder-remove" aria-label={`Remove ${folderName(path)}`} disabled={busy} onClick={() => removeFolder(path)}>
                ×
              </button>
            </div>
          ))}
        </section>
      ) : null}
      {error ? <p className="alert" role="alert">{error}</p> : null}
      {undo ? (
        <p className="toast">
          <span>Added “{undo.title}” at position {undo.position}.</span>
          <button
            type="button"
            disabled={busy}
            onClick={() => run(async () => {
              await relay(connected, { kind: "remove", id: undo.id });
              setUndo(null);
            }, { keepUndo: true })}
          >
            Undo
          </button>
        </p>
      ) : null}

      {queue ? (
        <main className="board">
          <section className={queue.active ? "stage live" : "stage"} aria-label="Now running">
            <div className="stage-kicker">
              <span className="eyebrow">Now running</span>
              {queue.active ? <span className="pulse" aria-hidden="true" /> : null}
            </div>
            {queue.active ? (
              <>
                <h2>{queue.active.title}</h2>
                <div className="facts">
                  <AgentChip id={queue.active.agent} />
                </div>
                {queue.interruption && <p className="alert" role="status">{queue.interruption}</p>}
                <label className="check-edit">
                  <span>Acceptance command</span>
                  <input
                    value={checkDraft}
                    spellCheck={false}
                    aria-label="Acceptance command"
                    onChange={(event) => setCheckDraft(event.target.value)}
                  />
                </label>
                <p className="hint">A shell command in this folder. It passes only when it exits 0.</p>
                <div className="actions">
                  <button type="button" disabled={busy} onClick={() => void verify(false)}>
                    Verify
                  </button>
                  <button type="button" disabled={busy} onClick={() => void verify(true)}>
                    Verify and play next
                  </button>
                </div>
                <div className="pass-row">
                  <label>
                    <span>Pass to</span>
                    <select aria-label="Pass to agent" value={passTarget} onChange={(event) => setPassAgent(event.target.value)}>
                      {others.map((agent) => (
                        <option key={agent.id} value={agent.id}>{agent.label}</option>
                      ))}
                    </select>
                  </label>
                  <button
                    type="button"
                    className="primary"
                    disabled={busy || !passTarget}
                    onClick={() => run(async () => {
                      await relay(connected, { kind: "pass", agent: passTarget });
                      setHandoff(await relay(connected, { kind: "handoff" }));
                    })}
                  >
                    Pass baton
                  </button>
                </div>
                <p className="hint">Review the handoff, then run the pass-on script in your terminal.</p>
              </>
            ) : (
              <>
                <h2>Nothing is on stage.</h2>
                <p className="hint">Start the first queued task when you are ready. Baton will not open an agent for you.</p>
                <button
                  type="button"
                  className="primary"
                  disabled={busy || pending.length === 0}
                  onClick={() => run(() => relay(connected, { kind: "start" }))}
                >
                  Start first task
                </button>
              </>
            )}
            <button type="button" className="quiet" disabled={busy} onClick={() => void restore(null)}>
              Preview rollback
            </button>
            {handoff ? <>
              <button type="button" className="quiet" onClick={() => setHandoff("")}>Close handoff</button>
              <Brief source={handoff} />
            </> : (
              <button
                type="button"
                className="quiet"
                disabled={busy}
                onClick={() => run(async () => setHandoff(await relay(connected, { kind: "handoff" })))}
              >
                Read last handoff
              </button>
            )}
            <div className="pause">
              <span>{queue.paused ? <><strong>Auto-advance is paused.</strong> Verify will not start the next task.</> : "After a passing verify, the next task can start on its own."}</span>
              <button
                type="button"
                className="quiet"
                aria-pressed={queue.paused}
                disabled={busy}
                onClick={() => run(() => relay(connected, { kind: "pause", paused: !queue.paused }))}
              >
                {queue.paused ? "Resume" : "Pause"}
              </button>
            </div>
          </section>

          <section className="queue-panel" aria-label="Queue">
            <form
              className="composer"
              onSubmit={(event: FormEvent<HTMLFormElement>) => {
                event.preventDefault();
                void enqueue(event.currentTarget, false);
              }}
            >
              <label>
                <span>Title</span>
                <input name="title" aria-label="Task title" placeholder="Fix the parser" />
              </label>
              <label>
                <span>Agent</span>
                <select name="agent" aria-label="Agent" defaultValue="claude">
                  {AGENTS.map((agent) => <option key={agent.id} value={agent.id}>{agent.label}</option>)}
                </select>
              </label>
              <label>
                <span>Acceptance command</span>
                <input name="check" aria-label="Acceptance command" placeholder="cargo test parser" spellCheck={false} />
              </label>
              <button
                className="primary play"
                type="button"
                disabled={busy}
                onClick={(event) => {
                  const form = event.currentTarget.form;
                  if (form) void enqueue(form, true);
                }}
              >
                Play next
              </button>
              <button className="add" type="submit" disabled={busy}>Add to queue</button>
            </form>

            <div className="queue-main">
            <div className="queue-head">
              <div>
                <span className="eyebrow">Up next</span>
                <p>{pending.length === 0 ? "No tasks waiting." : `${pending.length} waiting`}</p>
              </div>
              <div className="queue-tools">
                <button type="button" disabled={busy || selected.length === 0} onClick={() => applyOrder(nudge(pending.map((task) => task.id), selected, -1))}>
                  Move up
                </button>
                <button type="button" disabled={busy || selected.length === 0} onClick={() => applyOrder(nudge(pending.map((task) => task.id), selected, 1))}>
                  Move down
                </button>
                <span className="quiet"><kbd>Alt</kbd> <kbd>↑</kbd> <kbd>↓</kbd></span>
              </div>
            </div>

            <div
              className="list"
              tabIndex={0}
              aria-label="Pending tasks"
              onDragOver={(event) => event.preventDefault()}
              onKeyDown={(event) => {
                if (!event.altKey || (event.key !== "ArrowUp" && event.key !== "ArrowDown")) return;
                event.preventDefault();
                const direction: -1 | 1 = event.key === "ArrowUp" ? -1 : 1;
                void applyOrder(nudge(pending.map((task) => task.id), selected, direction));
              }}
            >
              {pending.length === 0 ? <p className="empty">Play a task next, or add one to the end.</p> : null}
              {pending.map((task, index) => (
                <article
                  key={task.id}
                  className={`row${selected.includes(task.id) ? " selected" : ""}${dropBefore === task.id ? " drop" : ""}`}
                  onClick={(event) => choose(task, event)}
                  onDragOver={(event) => {
                    event.preventDefault();
                    setDropBefore(task.id);
                  }}
                  onDrop={(event) => {
                    event.preventDefault();
                    const block = readDrag(event);
                    setDropBefore(undefined);
                    setDragging(false);
                    void applyOrder(reorder(pending.map((item) => item.id), block, task.id));
                  }}
                >
                  <button
                    type="button"
                    className="handle"
                    draggable
                    aria-label={`Drag ${task.title}`}
                    onClick={(event) => { event.stopPropagation(); choose(task, event); }}
                    onDragStart={(event) => {
                      const block = selected.includes(task.id) && selected.length > 0 ? selected : [task.id];
                      setSelected(block);
                      setDragging(true);
                      event.dataTransfer.setData("application/x-baton-ids", block.join(","));
                      event.dataTransfer.effectAllowed = "move";
                    }}
                    onDragEnd={() => {
                      setDragging(false);
                      setDropBefore(undefined);
                    }}
                  >
                    <Grip />
                  </button>
                  <span className="index">{index + 1}</span>
                  <div className="row-copy">
                    {index === 0 ? <span className="upnext">Up next</span> : null}
                    <b>{task.title}</b>
                    <div className="facts">
                      <AgentChip id={task.agent} />
                      <span className="command" title={task.check_cmd}><code>{task.check_cmd}</code></span>
                    </div>
                  </div>
                </article>
              ))}
              {dragging ? (
                <div
                  className={dropBefore === null ? "end-drop drop" : "end-drop"}
                  onDragOver={(event) => {
                    event.preventDefault();
                    setDropBefore(null);
                  }}
                  onDrop={(event) => {
                    event.preventDefault();
                    const block = readDrag(event);
                    setDropBefore(undefined);
                    setDragging(false);
                    void applyOrder(reorder(pending.map((item) => item.id), block, null));
                  }}
                >
                  Move to the end
                </div>
              ) : null}
            </div>
            </div>

            <div className="history">
              <span className="eyebrow">History</span>
              {queue.history.length === 0 ? <p className="quiet">Finished tasks land here.</p> : (
                <ul>
                  {queue.history.slice(0, 6).map((task) => (
                    <li key={task.id}>
                      <span className="check" aria-hidden="true">✓</span>
                      <span>{task.title}</span>
                      <span>{agentLabel(task.agent)}</span>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </section>
        </main>
      ) : (
        <section className="gate">
          {folders.length === 0 ? (
            <>
              <h2>Add a folder.</h2>
              <p className="quiet">Choose one or more project folders. Each keeps its own queue and handoff.</p>
              <button className="primary" type="button" disabled={busy} onClick={() => void addFolders()}>
                Add folder
              </button>
            </>
          ) : (
            <>
              <h2>Choose a folder.</h2>
              <p className="quiet">Select one above to open its queue.</p>
            </>
          )}
        </section>
      )}
      </div>
    </div>
  );
}
