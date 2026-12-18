import { tokens } from "@fluentui/react-components";
import { getExtColor, resolveTokenColor } from "../lib/colors";
import type { NodeId } from "../types";
import type { TreemapRect } from "./layout";

export interface TreemapThemeColors {
  canvasBg: string;
  frameStroke: string;
  headerBg: string;
  headerFg: string;
  leafBorder: string;
  highlightColor: string;
  shadowColor: string;
  labelFg: string;
  hoverStroke: string;
  hoverFill: string;
  deletedFill: string;
  fontFamily: string;
  caption1Size: string;
  caption2Size: string;
}

export function resolveTreemapTheme(el?: Element | null): TreemapThemeColors {
  return {
    canvasBg: resolveTokenColor(tokens.colorNeutralBackground3, el),
    frameStroke: resolveTokenColor(tokens.colorNeutralStroke1, el),
    headerBg: resolveTokenColor(tokens.colorNeutralBackground2, el),
    headerFg: resolveTokenColor(tokens.colorNeutralForeground1, el),
    leafBorder: resolveTokenColor(tokens.colorNeutralStroke2, el),
    highlightColor: resolveTokenColor(tokens.colorNeutralForegroundOnBrand, el),
    shadowColor: resolveTokenColor(tokens.colorNeutralForeground1Static, el),
    labelFg: resolveTokenColor(tokens.colorNeutralForegroundOnBrand, el),
    hoverStroke: resolveTokenColor(tokens.colorBrandStroke1, el),
    hoverFill: resolveTokenColor(tokens.colorBrandBackground, el),
    deletedFill: resolveTokenColor(tokens.colorPaletteRedBackground3, el),
    fontFamily: resolveTokenColor(tokens.fontFamilyBase, el),
    caption1Size: resolveTokenColor(tokens.fontSizeBase200, el),
    caption2Size: resolveTokenColor(tokens.fontSizeBase100, el),
  };
}

export function buildDeletedRectSet(
  rects: readonly TreemapRect[],
  deletedIds: ReadonlySet<NodeId>
): Set<NodeId> {
  const marked = new Set<NodeId>();
  if (deletedIds.size === 0) return marked;
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (
      deletedIds.has(r.node.id) ||
      (r.parentId !== null && marked.has(r.parentId))
    ) {
      marked.add(r.node.id);
    }
  }
  return marked;
}

export function renderBaseLayer(
  ctx: CanvasRenderingContext2D,
  rects: readonly TreemapRect[],
  width: number,
  height: number,
  highlightExt: string | null,
  markedDeleted: ReadonlySet<NodeId>,
  themeEl?: Element | null
): void {
  const theme = resolveTreemapTheme(themeEl);
  const extColorCache = new Map<string, string>();
  const getLeafFill = (ext: string): string => {
    const key = ext.toLowerCase();
    let color = extColorCache.get(key);
    if (!color) {
      color = getExtColor(key, themeEl);
      extColorCache.set(key, color);
    }
    return color;
  };

  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = theme.canvasBg;
  ctx.fillRect(0, 0, width, height);

  // First pass: draw all filled leaf rectangles
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (!r.isLeafRender) continue;

    const isDeleted = markedDeleted.has(r.node.id);
    const dimmed =
      !isDeleted &&
      highlightExt !== null &&
      r.node.ext.toLowerCase() !== highlightExt;

    ctx.save();
    if (dimmed) {
      ctx.globalAlpha = 0.2;
    }

    ctx.fillStyle = isDeleted ? theme.deletedFill : getLeafFill(r.node.ext);
    ctx.fillRect(r.x, r.y, r.w, r.h);

    // Diagonal hatch so deleted boxes don't read as a red file-type colour.
    // Lines sit on a global 8px grid, so adjacent deleted leaves form one pattern.
    if (isDeleted) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x, r.y, r.w, r.h);
      ctx.clip();
      ctx.beginPath();
      const start = Math.floor((r.x + r.y) / 8) * 8;
      for (let d = start; d < r.x + r.w + r.y + r.h; d += 8) {
        ctx.moveTo(d - r.y, r.y);
        ctx.lineTo(d - r.y - r.h, r.y + r.h);
      }
      ctx.globalAlpha *= 0.35;
      ctx.strokeStyle = theme.highlightColor;
      ctx.lineWidth = 2;
      ctx.stroke();
      ctx.restore();
    }

    // Subtle cushion shading using resolved Fluent neutral tokens + globalAlpha
    if (r.w >= 4 && r.h >= 4) {
      const baseAlpha = ctx.globalAlpha;

      const lightGrad = ctx.createLinearGradient(
        r.x,
        r.y,
        r.x + r.w,
        r.y + r.h
      );
      lightGrad.addColorStop(0, theme.highlightColor);
      lightGrad.addColorStop(0.5, "transparent");
      ctx.globalAlpha = baseAlpha * 0.16;
      ctx.fillStyle = lightGrad;
      ctx.fillRect(r.x, r.y, r.w, r.h);

      const darkGrad = ctx.createLinearGradient(
        r.x,
        r.y,
        r.x + r.w,
        r.y + r.h
      );
      darkGrad.addColorStop(0.5, "transparent");
      darkGrad.addColorStop(1, theme.shadowColor);
      ctx.globalAlpha = baseAlpha * 0.2;
      ctx.fillStyle = darkGrad;
      ctx.fillRect(r.x, r.y, r.w, r.h);

      ctx.globalAlpha = baseAlpha * 0.35;
      ctx.strokeStyle = theme.shadowColor;
      ctx.lineWidth = 1;
      ctx.strokeRect(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1);

      ctx.globalAlpha = baseAlpha;
    }

    // Optional file label on large leaves (caption1)
    if (r.w >= 64 && r.h >= 22 && !dimmed) {
      ctx.fillStyle = theme.labelFg;
      ctx.font = `600 ${theme.caption1Size} ${theme.fontFamily}`;
      ctx.textBaseline = "top";
      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x + 3, r.y + 2, r.w - 6, r.h - 4);
      ctx.clip();
      ctx.shadowColor = theme.shadowColor;
      ctx.shadowBlur = 2;
      ctx.fillText(r.node.name, r.x + 4, r.y + 3);
      ctx.restore();
    }

    ctx.restore();
  }

  // Second pass: folder headers and 1px neutral frames (caption2)
  ctx.font = `600 ${theme.caption2Size} ${theme.fontFamily}`;
  ctx.textBaseline = "middle";
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (r.isLeafRender) continue;

    if (r.hasHeader) {
      ctx.save();
      ctx.globalAlpha = 0.94;
      ctx.fillStyle = theme.headerBg;
      ctx.fillRect(r.x + 1, r.y + 1, Math.max(0, r.w - 2), 13);
      ctx.restore();

      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x + 3, r.y + 1, Math.max(0, r.w - 6), 13);
      ctx.clip();
      ctx.fillStyle = theme.headerFg;
      ctx.fillText(r.node.name, r.x + 4, r.y + 7.5);
      ctx.restore();
    }

    ctx.strokeStyle = markedDeleted.has(r.node.id)
      ? theme.deletedFill
      : theme.frameStroke;
    ctx.lineWidth = 1;
    ctx.strokeRect(
      r.x + 0.5,
      r.y + 0.5,
      Math.max(0, r.w - 1),
      Math.max(0, r.h - 1)
    );
  }
}

export function renderHoverOverlay(
  ctx: CanvasRenderingContext2D,
  baseCanvas: HTMLCanvasElement,
  hovered: TreemapRect | null,
  width: number,
  height: number,
  themeEl?: Element | null
): void {
  ctx.clearRect(0, 0, width, height);
  ctx.drawImage(baseCanvas, 0, 0, width, height);

  if (!hovered) return;

  const theme = resolveTreemapTheme(themeEl);

  ctx.save();
  ctx.strokeStyle = theme.hoverStroke;
  ctx.lineWidth = 2;
  ctx.strokeRect(
    hovered.x + 1,
    hovered.y + 1,
    Math.max(0, hovered.w - 2),
    Math.max(0, hovered.h - 2)
  );
  ctx.globalAlpha = 0.14;
  ctx.fillStyle = theme.hoverFill;
  ctx.fillRect(hovered.x, hovered.y, hovered.w, hovered.h);
  ctx.restore();
}

export function hitTestTreemap(
  rects: readonly TreemapRect[],
  x: number,
  y: number
): TreemapRect | null {
  let best: TreemapRect | null = null;
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h) {
      if (
        !best ||
        (r.isLeafRender && !best.isLeafRender) ||
        (r.isLeafRender === best.isLeafRender && r.depth >= best.depth)
      ) {
        best = r;
      }
    }
  }
  return best;
}
