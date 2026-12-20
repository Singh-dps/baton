import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { nudge, reorder } from "./order.ts";

describe("queue order", () => {
  it("plays a group next by inserting it before an anchor", () => {
    assert.deepEqual(reorder([1, 2, 3, 4], [4, 2], 1), [2, 4, 1, 3]);
  });

  it("appends when the drop target is the end", () => {
    assert.deepEqual(reorder([1, 2, 3], [1], null), [2, 3, 1]);
  });

  it("leaves the order alone when the anchor is inside the group", () => {
    assert.deepEqual(reorder([1, 2, 3], [1, 2], 2), [1, 2, 3]);
  });

  it("nudges a contiguous group down one slot", () => {
    assert.deepEqual(nudge([1, 2, 3, 4], [2, 3], 1), [1, 4, 2, 3]);
  });

  it("nudges a split selection up without losing members", () => {
    assert.deepEqual(nudge([1, 2, 3, 4], [1, 3], -1), [1, 2, 3, 4]);
    assert.deepEqual(nudge([1, 2, 3, 4], [2, 4], -1), [2, 4, 1, 3]);
  });
});
