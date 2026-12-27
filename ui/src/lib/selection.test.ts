import { describe, expect, it } from "vitest";
import type { NodeId, NodeView } from "../types";
import {
  computeSelectionSummary,
  hasCheckedAncestor,
  minimizeSelection,
} from "./selection";

function makeNode(
  id: NodeId,
  size: number,
  isDir = false,
  allocated = size,
  cloud = false
): NodeView {
  return {
    id,
    name: `node_${id}`,
    isDir,
    size,
    allocated,
    cloud,
    files: isDir ? 1 : 1,
    dirs: 0,
    modified: 0,
    hasChildren: isDir,
    ext: isDir ? "" : "bin",
  };
}

describe("selection minimisation", () => {
  // Tree:
  // 1 (root)
  // ├── 2 (Users)
  // │   ├── 4 (Videos)
  // │   │   ├── 6 (a.mp4)
  // │   │   └── 7 (b.mp4)
  // │   └── 5 (Downloads)
  // │       └── 8 (c.iso)
  // └── 3 (Temp)
  //     └── 9 (d.tmp)
  const parents = new Map<NodeId, NodeId>([
    [2, 1],
    [3, 1],
    [4, 2],
    [5, 2],
    [6, 4],
    [7, 4],
    [8, 5],
    [9, 3],
  ]);
  const getParent = (id: NodeId) => parents.get(id) ?? null;

  it("drops direct children and deep descendants of checked ancestors", () => {
    const checked = new Set<NodeId>([2, 4, 6, 8, 9]);
    const minimized = minimizeSelection(checked, getParent);
    expect(minimized).toEqual([2, 9]);
  });

  it("keeps sibling nodes when their shared parent is not checked", () => {
    const checked = new Set<NodeId>([4, 5, 9]);
    const minimized = minimizeSelection(checked, getParent);
    expect(minimized).toEqual([4, 5, 9]);
  });

  it("detects inherited checked state for descendants", () => {
    const checked = new Set<NodeId>([2]);
    expect(hasCheckedAncestor(2, checked, getParent)).toBe(false);
    expect(hasCheckedAncestor(4, checked, getParent)).toBe(true);
    expect(hasCheckedAncestor(6, checked, getParent)).toBe(true);
    expect(hasCheckedAncestor(9, checked, getParent)).toBe(false);
  });

  it("computes total bytes without double counting descendants", () => {
    const map = new Map<NodeId, NodeView>([
      [4, makeNode(4, 1000, true, 1000)],
      [6, makeNode(6, 600, false, 600)],
      [7, makeNode(7, 400, false, 400)],
      [9, makeNode(9, 250, false, 250)],
    ]);
    const summary = computeSelectionSummary(map, getParent);
    expect(summary.ids).toEqual([4, 9]);
    expect(summary.count).toBe(2);
    expect(summary.totalBytes).toBe(1250);
  });

  it("sums allocated bytes on disk rather than logical size", () => {
    const map = new Map<NodeId, NodeView>([
      [4, makeNode(4, 1000, true, 4096)],
      [6, makeNode(6, 600, false, 0, true)],
      [9, makeNode(9, 5000, false, 0, true)],
    ]);
    const summary = computeSelectionSummary(map, getParent);
    expect(summary.ids).toEqual([4, 9]);
    expect(summary.count).toBe(2);
    expect(summary.totalBytes).toBe(4096);
  });
});
