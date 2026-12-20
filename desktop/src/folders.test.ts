import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { folderName, folderParent, isFolderPath, rememberFolder } from "./folders.ts";

describe("folders", () => {
  it("keeps a newly added folder at the front without duplicates", () => {
    assert.deepEqual(rememberFolder(["/work/a", "/work/b"], "/work/b"), ["/work/b", "/work/a"]);
    assert.deepEqual(rememberFolder(["/work/a"], "/work/c"), ["/work/c", "/work/a"]);
  });

  it("rejects a path that is not a folder location", () => {
    assert.equal(isFolderPath("1"), false);
    assert.equal(isFolderPath("/"), false);
    assert.equal(isFolderPath("/tmp/baton-ui-preview"), true);
  });

  it("handles Windows drive paths and network shares", () => {
    assert.equal(isFolderPath("D:\\Dev\\Project"), true);
    assert.equal(isFolderPath("\\\\server\\share\\Repo"), true);
    assert.equal(folderName("D:\\Dev\\Project"), "Project");
    assert.equal(folderParent("D:\\Dev\\Project"), "D:\\Dev");
    assert.equal(folderParent("D:\\Dev"), "D:\\");
  });

  it("shows the folder name and its parent", () => {
    assert.equal(folderName("/tmp/baton-ui-preview"), "baton-ui-preview");
    assert.equal(folderParent("/tmp/baton-ui-preview"), "/tmp");
  });
});
