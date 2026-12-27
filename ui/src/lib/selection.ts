import type { NodeId, NodeView } from "../types";

export type ParentLookup = (id: NodeId) => NodeId | null | undefined;

/**
 * Returns true if any strict ancestor of `id` is in `checkedIds`.
 */
export function hasCheckedAncestor(
  id: NodeId,
  checkedIds: ReadonlySet<NodeId>,
  getParentId: ParentLookup
): boolean {
  let cur = getParentId(id);
  let guard = 0;
  while (cur != null && guard < 256) {
    if (checkedIds.has(cur)) return true;
    cur = getParentId(cur);
    guard += 1;
  }
  return false;
}

/**
 * Minimises a checked set by dropping any node whose ancestor is also checked.
 * Preserves iteration order of remaining nodes.
 */
export function minimizeSelection(
  checkedIds: ReadonlySet<NodeId>,
  getParentId: ParentLookup
): NodeId[] {
  const result: NodeId[] = [];
  for (const id of checkedIds) {
    if (!hasCheckedAncestor(id, checkedIds, getParentId)) {
      result.push(id);
    }
  }
  return result;
}

export interface SelectionSummary {
  ids: NodeId[];
  count: number;
  totalBytes: number;
}

export function computeSelectionSummary(
  checkedMap: ReadonlyMap<NodeId, NodeView>,
  getParentId: ParentLookup
): SelectionSummary {
  const idSet = new Set<NodeId>(checkedMap.keys());
  const ids = minimizeSelection(idSet, getParentId);
  let totalBytes = 0;
  for (const id of ids) {
    const node = checkedMap.get(id);
    if (node) {
      totalBytes += node.allocated;
    }
  }
  return {
    ids,
    count: ids.length,
    totalBytes,
  };
}
