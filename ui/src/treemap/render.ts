import { getExtColor } from "../lib/colors";
import type { TreemapRect } from "./layout";

export function renderBaseLayer(
  ctx: CanvasRenderingContext2D,
  rects: readonly TreemapRect[],
  width: number,
  height: number,
  isDark: boolean,
  highlightExt: string | null
): void {
  ctx.clearRect(0, 0, width, height);
  ctx.fillStyle = isDark ? "#1B1B1B" : "#ECECEC";
  ctx.fillRect(0, 0, width, height);

  const frameStroke = isDark ? "rgba(255,255,255,0.22)" : "rgba(0,0,0,0.28)";
  const headerBg = isDark ? "rgba(32,32,32,0.92)" : "rgba(243,243,243,0.94)";
  const headerFg = isDark ? "#E6E6E6" : "#242424";
  const leafBorder = isDark ? "rgba(0,0,0,0.45)" : "rgba(0,0,0,0.22)";

  // First pass: draw all filled leaf rectangles
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (!r.isLeafRender) continue;

    const dimmed =
      highlightExt !== null && r.node.ext.toLowerCase() !== highlightExt;

    ctx.save();
    if (dimmed) {
      ctx.globalAlpha = 0.2;
    }

    ctx.fillStyle = getExtColor(r.node.ext, isDark);
    ctx.fillRect(r.x, r.y, r.w, r.h);

    // Cushion shading: subtle diagonal highlight-to-shadow gradient
    if (r.w >= 4 && r.h >= 4) {
      const grad = ctx.createLinearGradient(r.x, r.y, r.x + r.w, r.y + r.h);
      grad.addColorStop(0, "rgba(255,255,255,0.22)");
      grad.addColorStop(0.45, "rgba(255,255,255,0.0)");
      grad.addColorStop(1, "rgba(0,0,0,0.26)");
      ctx.fillStyle = grad;
      ctx.fillRect(r.x, r.y, r.w, r.h);

      ctx.strokeStyle = leafBorder;
      ctx.lineWidth = 1;
      ctx.strokeRect(r.x + 0.5, r.y + 0.5, r.w - 1, r.h - 1);
    }

    // Optional file label on large leaves
    if (r.w >= 64 && r.h >= 22 && !dimmed) {
      ctx.fillStyle = "rgba(255,255,255,0.95)";
      ctx.font = '600 11px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
      ctx.textBaseline = "top";
      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x + 3, r.y + 2, r.w - 6, r.h - 4);
      ctx.clip();
      ctx.shadowColor = "rgba(0,0,0,0.55)";
      ctx.shadowBlur = 2;
      ctx.fillText(r.node.name, r.x + 4, r.y + 3);
      ctx.restore();
    }

    ctx.restore();
  }

  // Second pass: folder headers and 1px frames
  ctx.font = '600 10px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
  ctx.textBaseline = "middle";
  for (let i = 0; i < rects.length; i += 1) {
    const r = rects[i];
    if (r.isLeafRender) continue;

    if (r.hasHeader) {
      ctx.fillStyle = headerBg;
      ctx.fillRect(r.x + 1, r.y + 1, Math.max(0, r.w - 2), 13);

      ctx.save();
      ctx.beginPath();
      ctx.rect(r.x + 3, r.y + 1, Math.max(0, r.w - 6), 13);
      ctx.clip();
      ctx.fillStyle = headerFg;
      ctx.fillText(r.node.name, r.x + 4, r.y + 7.5);
      ctx.restore();
    }

    ctx.strokeStyle = frameStroke;
    ctx.lineWidth = 1;
    ctx.strokeRect(r.x + 0.5, r.y + 0.5, Math.max(0, r.w - 1), Math.max(0, r.h - 1));
  }
}

export function renderHoverOverlay(
  ctx: CanvasRenderingContext2D,
  baseCanvas: HTMLCanvasElement,
  hovered: TreemapRect | null,
  width: number,
  height: number,
  isDark: boolean
): void {
  ctx.clearRect(0, 0, width, height);
  ctx.drawImage(baseCanvas, 0, 0, width, height);

  if (!hovered) return;

  ctx.save();
  ctx.strokeStyle = isDark ? "#FFFFFF" : "#0F6CBD";
  ctx.lineWidth = 2;
  ctx.strokeRect(
    hovered.x + 1,
    hovered.y + 1,
    Math.max(0, hovered.w - 2),
    Math.max(0, hovered.h - 2)
  );
  ctx.fillStyle = isDark ? "rgba(255,255,255,0.12)" : "rgba(15,108,189,0.12)";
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
