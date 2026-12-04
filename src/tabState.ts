/**
 * Pure editor-tab state helpers.
 *
 * Kept free of React so the "is this buffer unsaved?" and "would saving here
 * destroy another buffer?" rules can be tested directly.
 */

export interface TabStateLike {
  id: string;
  path: string | null;
  content: string;
  savedContent: string;
}

/** A tab that was never saved is dirty as soon as it has any content. */
export function isTabDirty(tab: TabStateLike): boolean {
  return tab.path === null ? tab.content.length > 0 : tab.content !== tab.savedContent;
}

/**
 * Returns another open tab that has unsaved edits for `targetPath`, if any.
 *
 * Saving over that path would either discard those edits or leave two tabs for
 * one file, so callers must refuse instead of silently dropping the buffer.
 */
export function findUnsavedTabForPath<T extends TabStateLike>(
  tabs: T[],
  currentTabId: string | null,
  targetPath: string,
): T | null {
  return (
    tabs.find(
      (tab) => tab.id !== currentTabId && tab.path === targetPath && isTabDirty(tab),
    ) ?? null
  );
}
