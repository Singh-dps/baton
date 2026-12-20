export function explainFailure(text: string): string {
  const missing = text.match(/sh:\s*([^:]+):\s*command not found/);
  if (missing) {
    const command = missing[1].trim();
    return `${command} is not a command. Enter a shell command that exits 0, then verify again.`;
  }
  if (text.includes("acceptance command is empty")) {
    return "This task has no acceptance command. Enter a shell command that exits 0, then verify again.";
  }
  const failed = text.match(/verification failed \(([^)]+)\)\.\s*([\s\S]*?)(?:\s*Evidence:|$)/);
  if (failed) {
    const detail = failed[2].trim();
    return detail
      ? `Acceptance command failed (${failed[1]}). ${detail}`
      : `Acceptance command failed (${failed[1]}).`;
  }
  return text;
}
