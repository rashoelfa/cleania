import { describe, expect, it } from "vitest";
import type { TreemapNode } from "../types";
import { layoutTreemap, squarify, type Rect } from "./layout";

describe("squarify", () => {
  const bounds: Rect = { x: 10, y: 20, w: 600, h: 400 };
  const items = [
    { id: 1, value: 6000 },
    { id: 2, value: 6000 },
    { id: 3, value: 4000 },
    { id: 4, value: 3000 },
    { id: 5, value: 2000 },
    { id: 6, value: 2000 },
    { id: 7, value: 1000 },
    { id: 8, value: 500 },
    { id: 9, value: 250 },
  ];

  it("produces areas proportional to sizes within 0.5%", () => {
    const rects = squarify(items, bounds);
    expect(rects).toHaveLength(items.length);

    const totalValue = items.reduce((s, it) => s + it.value, 0);
    const totalArea = bounds.w * bounds.h;

    for (const r of rects) {
      const expectedArea = (r.value / totalValue) * totalArea;
      const actualArea = r.w * r.h;
      const relError = Math.abs(actualArea - expectedArea) / expectedArea;
      expect(relError).toBeLessThan(0.005);
    }

    const sumArea = rects.reduce((s, r) => s + r.w * r.h, 0);
    expect(Math.abs(sumArea - totalArea) / totalArea).toBeLessThan(0.001);
  });

  it("keeps every rectangle strictly inside bounds", () => {
    const rects = squarify(items, bounds);
    const eps = 1e-6;
    for (const r of rects) {
      expect(r.w).toBeGreaterThan(0);
      expect(r.h).toBeGreaterThan(0);
      expect(r.x).toBeGreaterThanOrEqual(bounds.x - eps);
      expect(r.y).toBeGreaterThanOrEqual(bounds.y - eps);
      expect(r.x + r.w).toBeLessThanOrEqual(bounds.x + bounds.w + eps);
      expect(r.y + r.h).toBeLessThanOrEqual(bounds.y + bounds.h + eps);
    }
  });

  it("produces non-overlapping rectangles", () => {
    const rects = squarify(items, bounds);
    const eps = 1e-6;
    for (let i = 0; i < rects.length; i += 1) {
      for (let j = i + 1; j < rects.length; j += 1) {
        const a = rects[i];
        const b = rects[j];
        const overlapX = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
        const overlapY = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
        expect(overlapX <= eps || overlapY <= eps).toBe(true);
      }
    }
  });

  it("handles empty and zero-value inputs", () => {
    expect(squarify([], bounds)).toEqual([]);
    expect(squarify([{ id: 1, value: 0 }], bounds)).toEqual([]);
    expect(squarify(items, { x: 0, y: 0, w: 0, h: 100 })).toEqual([]);
  });
});

describe("layoutTreemap", () => {
  it("lays out nested folders and leaves inside bounds", () => {
    const tree: TreemapNode = {
      id: 1,
      name: "C:\\",
      size: 1000,
      isDir: true,
      ext: "",
      children: [
        {
          id: 2,
          name: "Videos",
          size: 700,
          isDir: true,
          ext: "",
          children: [
            { id: 3, name: "a.mp4", size: 500, isDir: false, ext: "mp4", children: [] },
            { id: 4, name: "b.mkv", size: 200, isDir: false, ext: "mkv", children: [] },
          ],
        },
        { id: 5, name: "pagefile.sys", size: 300, isDir: false, ext: "sys", children: [] },
      ],
    };

    const bounds: Rect = { x: 0, y: 0, w: 800, h: 300 };
    const rects = layoutTreemap(tree, bounds);
    const leaves = rects.filter((r) => r.isLeafRender);
    expect(leaves.map((l) => l.node.id).sort()).toEqual([3, 4, 5]);

    const eps = 1e-6;
    for (const r of rects) {
      expect(r.x).toBeGreaterThanOrEqual(-eps);
      expect(r.y).toBeGreaterThanOrEqual(-eps);
      expect(r.x + r.w).toBeLessThanOrEqual(bounds.w + eps);
      expect(r.y + r.h).toBeLessThanOrEqual(bounds.h + eps);
    }
  });
});
