import { test } from "node:test";
import assert from "node:assert/strict";
import { findUnsavedTabForPath, isTabDirty } from "../src/tabState.ts";

function tab(overrides: Partial<{
  id: string;
  path: string | null;
  content: string;
  savedContent: string;
}> = {}) {
  return {
    id: "/home/user/hyprland.conf",
    path: "/home/user/hyprland.conf",
    content: "monitor = eDP-1\n",
    savedContent: "monitor = eDP-1\n",
    ...overrides,
  };
}

test("a saved tab is dirty only when the buffer differs from disk", () => {
  assert.equal(isTabDirty(tab()), false);
  assert.equal(isTabDirty(tab({ content: "changed\n" })), true);
  assert.equal(
    isTabDirty(tab({ content: "", savedContent: "gone\n" })),
    true,
    "deleting every line is still an unsaved change",
  );
});

test("an untitled tab is dirty as soon as it has content", () => {
  assert.equal(isTabDirty(tab({ id: "untitled-1", path: null, content: "", savedContent: "" })), false);
  assert.equal(
    isTabDirty(tab({ id: "untitled-1", path: null, content: "x", savedContent: "" })),
    true,
  );
});

test("saving over a path open in another dirty tab is reported as a conflict", () => {
  const other = tab({ id: "other-tab", content: "unsaved edit\n" });
  const conflict = findUnsavedTabForPath(
    [other],
    "current",
    "/home/user/hyprland.conf",
  );
  assert.equal(conflict?.id, "other-tab");
});

test("a clean tab for the same path is not a conflict", () => {
  assert.equal(
    findUnsavedTabForPath([tab()], "another-tab", "/home/user/hyprland.conf"),
    null,
  );
});

test("the tab being saved is never its own conflict", () => {
  const current = tab({ id: "current", content: "unsaved edit\n" });
  assert.equal(
    findUnsavedTabForPath([current], "current", "/home/user/hyprland.conf"),
    null,
  );
});

test("a different path is never a conflict", () => {
  assert.equal(
    findUnsavedTabForPath(
      [tab({ id: "other", path: "/home/user/other.conf", content: "x\n" })],
      "current",
      "/home/user/hyprland.conf",
    ),
    null,
  );
});
