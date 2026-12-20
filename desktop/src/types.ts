export type Task = {
  id: number;
  title: string;
  agent: string;
  check_cmd: string;
  status: string;
};

export type QueueState = {
  active: Task | null;
  pending: Task[];
  history: Task[];
  paused: boolean;
  interruption?: string | null;
};

export type Action =
  | { kind: "status" }
  | { kind: "add"; title: string; agent: string; check: string; next: boolean }
  | { kind: "reorder"; expected: string; order: string }
  | { kind: "rollback"; checkpoint: string | null }
  | { kind: "remove"; id: number }
  | { kind: "set_check"; id: number; check: string }
  | { kind: "pause"; paused: boolean }
  | { kind: "start" }
  | { kind: "pass"; agent: string }
  | { kind: "verify"; advance: boolean }
  | { kind: "handoff" };

export const AGENTS = [
  { id: "claude", label: "Claude Code" },
  { id: "grok-build", label: "Grok Build" },
  { id: "antigravity", label: "Antigravity" },
] as const;

export function agentLabel(id: string): string {
  return AGENTS.find((agent) => agent.id === id)?.label ?? id;
}
