import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { explainFailure } from "./failure.ts";

describe("verification errors", () => {
  it("says when the acceptance command is not a program", () => {
    const raw = "verification failed (exit status: 127). sh: Ran: command not found Evidence: /tmp/evidence";
    assert.equal(
      explainFailure(raw),
      "Ran is not a command. Enter a shell command that exits 0, then verify again.",
    );
  });

  it("keeps a real command failure and drops the evidence path", () => {
    const raw = "verification failed (exit status: 1). assertion failed Evidence: /tmp/evidence";
    assert.equal(explainFailure(raw), "Acceptance command failed (exit status: 1). assertion failed");
  });
});
