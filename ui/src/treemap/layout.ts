import type { NodeId, TreemapNode } from "../types";
import { joinWinPath } from "../lib/format";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface SquarifyInput {
  id: NodeId;
  value: number;
}

export interface SquarifyRect extends Rect {
  id: NodeId;
  value: number;
}

export interface TreemapRect extends Rect {
  node: TreemapNode;
  parentId: NodeId | null;
  depth: number;
  isLeafRender: boolean;
  path: string;
  hasHeader: boolean;
}

function worstAspectRatio(rowAreas: number[], side: number): number {
  if (rowAreas.length === 0 || side <= 0) return Infinity;
  let sum = 0;
  let max = 0;
  let min = Infinity;
  for (let i = 0; i < rowAreas.length; i += 1) {
    const a = rowAreas[i];
    sum += a;
    if (a > max) max = a;
    if (a < min) min = a;
  }
  if (sum <= 0 || min <= 0) return Infinity;
  const s2 = side * side;
  const sum2 = sum * sum;
  return Math.max((s2 * max) / sum2, sum2 / (s2 * min));
}

/**
 * Pure Bruls-Huizing-van Wijk squarified treemap layout for a flat list of positive values.
 * Output rectangles fit strictly within `bounds`, do not overlap, and have areas proportional to `value`.
 */
export function squarify(
  items: readonly SquarifyInput[],
  bounds: Rect
): SquarifyRect[] {
  if (bounds.w <= 0 || bounds.h <= 0 || items.length === 0) {
    return [];
  }

  const positive = items
    .filter((it) => Number.isFinite(it.value) && it.value > 0)
    .slice()
    .sort((a, b) => b.value - a.value);

  if (positive.length === 0) return [];

  const totalValue = positive.reduce((s, it) => s + it.value, 0);
  if (totalValue <= 0) return [];

  const totalArea = bounds.w * bounds.h;
  const scaled = positive.map((it) => ({
    id: it.id,
    value: it.value,
    area: (it.value / totalValue) * totalArea,
  }));

  const out: SquarifyRect[] = [];
  let rx = bounds.x;
  let ry = bounds.y;
  let rw = bounds.w;
  let rh = bounds.h;

  const commitRow = (row: typeof scaled) => {
    if (row.length === 0) return;
    const rowSum = row.reduce((s, it) => s + it.area, 0);
    if (rowSum <= 0) return;

    if (rw >= rh) {
      // Vertical strip on left
      const stripW = Math.min(rw, rowSum / Math.max(1e-9, rh));
      let curY = ry;
      for (let i = 0; i < row.length; i += 1) {
        const isLast = i === row.length - 1;
        const rawH = stripW > 0 ? row[i].area / stripW : 0;
        const h = isLast
          ? Math.max(0, ry + rh - curY)
          : Math.min(Math.max(0, ry + rh - curY), rawH);
        out.push({
          id: row[i].id,
          value: row[i].value,
          x: rx,
          y: curY,
          w: stripW,
          h,
        });
        curY += h;
      }
      rx += stripW;
      rw = Math.max(0, rw - stripW);
    } else {
      // Horizontal strip on top
      const stripH = Math.min(rh, rowSum / Math.max(1e-9, rw));
      let curX = rx;
      for (let i = 0; i < row.length; i += 1) {
        const isLast = i === row.length - 1;
        const rawW = stripH > 0 ? row[i].area / stripH : 0;
        const w = isLast
          ? Math.max(0, rx + rw - curX)
          : Math.min(Math.max(0, rx + rw - curX), rawW);
        out.push({
          id: row[i].id,
          value: row[i].value,
          x: curX,
          y: ry,
          w,
          h: stripH,
        });
        curX += w;
      }
      ry += stripH;
      rh = Math.max(0, rh - stripH);
    }
  };

  let row: typeof scaled = [];
  let rowAreas: number[] = [];

  for (const item of scaled) {
    const side = Math.min(rw, rh);
    if (row.length === 0) {
      row.push(item);
      rowAreas.push(item.area);
    } else {
      const currentWorst = worstAspectRatio(rowAreas, side);
      const nextAreas = [...rowAreas, item.area];
      const nextWorst = worstAspectRatio(nextAreas, side);
      if (nextWorst <= currentWorst) {
        row.push(item);
        rowAreas = nextAreas;
      } else {
        commitRow(row);
        row = [item];
        rowAreas = [item.area];
      }
    }
  }
  commitRow(row);

  return out;
}

export interface LayoutOptions {
  rootPath?: string;
  headerHeight?: number;
  headerMaxDepth?: number;
}

/**
 * Recursively lays out a hierarchical TreemapNode tree into flat drawable rectangles.
 */
export function layoutTreemap(
  root: TreemapNode,
  bounds: Rect,
  options: LayoutOptions = {}
): TreemapRect[] {
  const headerHeight = options.headerHeight ?? 14;
  const headerMaxDepth = options.headerMaxDepth ?? 2;
  const results: TreemapRect[] = [];

  if (bounds.w <= 1 || bounds.h <= 1 || root.size <= 0) {
    return results;
  }

  const recurse = (
    node: TreemapNode,
    rect: Rect,
    depth: number,
    parentId: NodeId | null,
    path: string
  ) => {
    if (rect.w < 1 || rect.h < 1) return;

    const validChildren = node.isDir
      ? node.children.filter((c) => c.size > 0)
      : [];

    if (!node.isDir || validChildren.length === 0 || rect.w < 4 || rect.h < 4) {
      results.push({
        node,
        parentId,
        depth,
        isLeafRender: true,
        path,
        hasHeader: false,
        ...rect,
      });
      return;
    }

    const showHeader =
      depth > 0 &&
      depth <= headerMaxDepth &&
      rect.w >= 54 &&
      rect.h >= headerHeight + 16;

    if (depth > 0) {
      results.push({
        node,
        parentId,
        depth,
        isLeafRender: false,
        path,
        hasHeader: showHeader,
        ...rect,
      });
    }

    const pad = depth > 0 ? 1 : 0;
    const topPad = showHeader ? headerHeight : pad;
    const inner: Rect = {
      x: rect.x + pad,
      y: rect.y + topPad,
      w: Math.max(0, rect.w - pad * 2),
      h: Math.max(0, rect.h - topPad - pad),
    };

    if (inner.w < 1 || inner.h < 1) return;

    const childById = new Map<NodeId, TreemapNode>();
    const inputs: SquarifyInput[] = [];
    for (const child of validChildren) {
      childById.set(child.id, child);
      inputs.push({ id: child.id, value: child.size });
    }

    const laid = squarify(inputs, inner);
    for (const r of laid) {
      const child = childById.get(r.id);
      if (!child) continue;
      const childPath = joinWinPath(path, child.name);
      recurse(
        child,
        { x: r.x, y: r.y, w: r.w, h: r.h },
        depth + 1,
        node.id,
        childPath
      );
    }
  };

  recurse(root, bounds, 0, null, options.rootPath ?? root.name);
  return results;
}
