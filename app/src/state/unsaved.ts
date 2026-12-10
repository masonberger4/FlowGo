// What FlowGo remembers about saving a workspace for FlowJo.
//
// A FlowGo workspace has no save step: every edit is on disk when it is
// made. What can be left unsaved is the FlowJo side. When a workspace was
// opened from a FlowJo file or saved as one, FlowGo remembers the
// workspace's revision at that moment; any change after it is not in a
// FlowJo file yet, and closing the app asks whether to save it first.

import type { WorkspaceState } from "../engine/types";

const PREFIX = "flowgo.flowjo-saved:";

export interface SavedForFlowJo {
  /** The workspace's revision when it last matched a FlowJo file. */
  revision: number;
  /** That FlowJo file. */
  wsp: string;
  /** The file was written by FlowGo, so a save may go to it again. */
  written: boolean;
}

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export function savedForFlowJo(workspacePath: string | null): SavedForFlowJo | null {
  if (workspacePath === null) return null;
  const raw = storage()?.getItem(PREFIX + workspacePath);
  if (raw === null || raw === undefined) return null;
  try {
    const value = JSON.parse(raw) as Partial<SavedForFlowJo>;
    if (typeof value.revision !== "number" || typeof value.wsp !== "string") return null;
    return { revision: value.revision, wsp: value.wsp, written: value.written === true };
  } catch {
    return null;
  }
}

export function markSavedForFlowJo(workspace: WorkspaceState, wsp: string, written: boolean): void {
  if (!workspace.open || workspace.path === null) return;
  const record: SavedForFlowJo = { revision: workspace.revision, wsp, written };
  try {
    storage()?.setItem(PREFIX + workspace.path, JSON.stringify(record));
  } catch {
    // Without storage the app simply does not ask on close.
  }
}

/** The open workspace has changes that are not in its FlowJo file. */
export function unsavedForFlowJo(workspace: WorkspaceState): SavedForFlowJo | null {
  if (!workspace.open) return null;
  const saved = savedForFlowJo(workspace.path);
  return saved !== null && saved.revision !== workspace.revision ? saved : null;
}
