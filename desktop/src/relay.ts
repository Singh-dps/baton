import { invoke } from "@tauri-apps/api/core";
import { explainFailure } from "./failure";
import type { Action, QueueState } from "./types";

export async function relay(workspace: string, action: Action): Promise<string> {
  return invoke<string>("relay", { workspace, action });
}

export async function readQueue(workspace: string): Promise<QueueState> {
  const text = await relay(workspace, { kind: "status" });
  return JSON.parse(text) as QueueState;
}

export function errorText(error: unknown): string {
  if (typeof error === "string" && error.trim()) return explainFailure(error.trim());
  if (error instanceof Error && error.message.trim()) return explainFailure(error.message.trim());
  return "The relay command failed.";
}
