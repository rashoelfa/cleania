import { useEffect, useRef, useState } from "react";
import {
  makeStyles,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import * as ipc from "../ipc";
import { formatBytes } from "../lib/format";
import type { NodeId, TreemapNode } from "../types";
import { layoutTreemap, type TreemapRect } from "./layout";
import {
  buildDeletedRectSet,
  hitTestTreemap,
  renderBaseLayer,
  renderHoverOverlay,
} from "./render";

const useStyles = makeStyles({
  root: {
    position: "relative",
    width: "100%",
    height: "100%",
    overflow: "hidden",
    userSelect: "none",
    backgroundColor: tokens.colorNeutralBackground3,
  },
  canvas: {
    display: "block",
    width: "100%",
    height: "100%",
    cursor: "pointer",
  },
  empty: {
    position: "absolute",
    inset: 0,
    display: "flex",
    alignItems: "center",
    justifyContent: "center",
    color: tokens.colorNeutralForeground3,
    ...typographyStyles.caption1,
  },
  tooltip: {
    position: "absolute",
    pointerEvents: "none",
    zIndex: 20,
    maxWidth: "360px",
    paddingTop: tokens.spacingVerticalSNudge,
    paddingBottom: tokens.spacingVerticalSNudge,
    paddingLeft: tokens.spacingHorizontalMNudge,
    paddingRight: tokens.spacingHorizontalMNudge,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground1,
    color: tokens.colorNeutralForeground1,
    ...shorthands.border(
      tokens.strokeWidthThin,
      "solid",
      tokens.colorNeutralStroke1
    ),
    boxShadow: tokens.shadow16,
    ...typographyStyles.caption1,
  },
  tooltipHeader: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    fontWeight: tokens.fontWeightSemibold,
  },
  tooltipSize: {
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorBrandForeground1,
    whiteSpace: "nowrap",
  },
  tooltipPath: {
    marginTop: tokens.spacingVerticalXXS,
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
});

export interface TreemapProps {
  zoomId: NodeId;
  rootSize: number;
  rootPath: string;
  isDark: boolean;
  highlightExt: string | null;
  revision: number;
  deletedIds: ReadonlySet<NodeId>;
  onSelectNode: (id: NodeId) => void;
  onZoomDir: (id: NodeId) => void;
  onContextMenu: (id: NodeId, x: number, y: number) => void;
}

export function Treemap({
  zoomId,
  rootSize,
  rootPath,
  isDark,
  highlightExt,
  revision,
  deletedIds,
  onSelectNode,
  onZoomDir,
  onContextMenu,
}: TreemapProps) {
  const styles = useStyles();
  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const baseCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const rectsRef = useRef<TreemapRect[]>([]);
  const markedDeletedRef = useRef<Set<NodeId>>(new Set());
  const hoveredRef = useRef<TreemapRect | null>(null);
  const rafRef = useRef<number | null>(null);
  const rootSizeRef = useRef(rootSize);
  rootSizeRef.current = rootSize;

  const [size, setSize] = useState({ w: 0, h: 0 });
  const [tree, setTree] = useState<TreemapNode | null>(null);
  const [tooltip, setTooltip] = useState<{
    rect: TreemapRect;
    x: number;
    y: number;
  } | null>(null);

  // Observe container size
  useEffect(() => {
    const el = containerRef.current;
    if (!el) return;
    const ro = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (!entry) return;
      const w = Math.floor(entry.contentRect.width);
      const h = Math.floor(entry.contentRect.height);
      setSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Fetch treemap data
  useEffect(() => {
    // Root size is read through a ref: a delete shrinks it, and must not refetch
    // (the old tree keeps the deleted boxes on screen to paint them red).
    if (size.w < 10 || size.h < 10 || rootSizeRef.current <= 0) {
      setTree(null);
      return;
    }
    let cancelled = false;
    const minBytes = Math.max(
      1024,
      Math.floor((rootSizeRef.current * 12) / Math.max(1, size.w * size.h))
    );
    ipc
      .analyzeTreemap(zoomId, 8, minBytes)
      .then((data) => {
        if (!cancelled) setTree(data);
      })
      .catch(() => {
        if (!cancelled) setTree(null);
      });
    return () => {
      cancelled = true;
    };
  }, [zoomId, size.w, size.h, revision]);

  // Compute layout and render base layer into offscreen canvas
  useEffect(() => {
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (!canvas || size.w < 4 || size.h < 4) return;

    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(size.w * dpr);
    canvas.height = Math.round(size.h * dpr);

    if (!baseCanvasRef.current) {
      baseCanvasRef.current = document.createElement("canvas");
    }
    const base = baseCanvasRef.current;
    base.width = canvas.width;
    base.height = canvas.height;

    const baseCtx = base.getContext("2d");
    const ctx = canvas.getContext("2d");
    if (!baseCtx || !ctx) return;

    const rects = tree
      ? layoutTreemap(tree, { x: 0, y: 0, w: size.w, h: size.h }, { rootPath })
      : [];
    rectsRef.current = rects;
    markedDeletedRef.current = buildDeletedRectSet(rects, deletedIds);
    hoveredRef.current = null;
    setTooltip(null);

    baseCtx.save();
    baseCtx.scale(dpr, dpr);
    renderBaseLayer(
      baseCtx,
      rects,
      size.w,
      size.h,
      highlightExt,
      markedDeletedRef.current,
      container
    );
    baseCtx.restore();

    ctx.save();
    ctx.scale(dpr, dpr);
    renderHoverOverlay(ctx, base, null, size.w, size.h, container);
    ctx.restore();
  }, [tree, size.w, size.h, isDark, highlightExt, rootPath, deletedIds]);

  const scheduleHoverRedraw = () => {
    if (rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const canvas = canvasRef.current;
      const base = baseCanvasRef.current;
      const container = containerRef.current;
      if (!canvas || !base || size.w < 4 || size.h < 4) return;
      const ctx = canvas.getContext("2d");
      if (!ctx) return;
      const dpr = window.devicePixelRatio || 1;
      ctx.save();
      ctx.scale(dpr, dpr);
      renderHoverOverlay(
        ctx,
        base,
        hoveredRef.current,
        size.w,
        size.h,
        container
      );
      ctx.restore();
    });
  };

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    };
  }, []);

  const handleMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const y = e.clientY - rect.top;
    const hit = hitTestTreemap(rectsRef.current, x, y);
    if (hit !== hoveredRef.current) {
      hoveredRef.current = hit;
      scheduleHoverRedraw();
    }
    if (hit) {
      setTooltip({ rect: hit, x, y });
    } else {
      setTooltip(null);
    }
  };

  const handleMouseLeave = () => {
    if (hoveredRef.current !== null) {
      hoveredRef.current = null;
      scheduleHoverRedraw();
    }
    setTooltip(null);
  };

  const handleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const hit = hitTestTreemap(
      rectsRef.current,
      e.clientX - rect.left,
      e.clientY - rect.top
    );
    if (hit && !markedDeletedRef.current.has(hit.node.id)) {
      onSelectNode(hit.node.id);
    }
  };

  const handleDoubleClick = (e: React.MouseEvent<HTMLCanvasElement>) => {
    const rect = e.currentTarget.getBoundingClientRect();
    const hit = hitTestTreemap(
      rectsRef.current,
      e.clientX - rect.left,
      e.clientY - rect.top
    );
    if (!hit || markedDeletedRef.current.has(hit.node.id)) return;
    if (hit.node.isDir) {
      onZoomDir(hit.node.id);
    } else if (hit.parentId !== null && hit.parentId !== zoomId) {
      onZoomDir(hit.parentId);
    }
  };

  const handleContextMenu = (e: React.MouseEvent<HTMLCanvasElement>) => {
    // Always suppress the webview's own "Save image as" menu for the canvas.
    e.preventDefault();
    const rect = e.currentTarget.getBoundingClientRect();
    const hit = hitTestTreemap(
      rectsRef.current,
      e.clientX - rect.left,
      e.clientY - rect.top
    );
    if (
      !hit ||
      hit.node.id === zoomId ||
      markedDeletedRef.current.has(hit.node.id)
    ) {
      return;
    }
    setTooltip(null);
    onContextMenu(hit.node.id, e.clientX, e.clientY);
  };

  // Position tooltip inside container bounds
  let tipLeft = 0;
  let tipTop = 0;
  if (tooltip) {
    tipLeft = Math.min(Math.max(8, tooltip.x + 14), Math.max(8, size.w - 320));
    tipTop =
      tooltip.y + 68 > size.h
        ? Math.max(8, tooltip.y - 58)
        : tooltip.y + 14;
  }

  return (
    <div ref={containerRef} className={styles.root}>
      <canvas
        ref={canvasRef}
        className={styles.canvas}
        onMouseMove={handleMouseMove}
        onMouseLeave={handleMouseLeave}
        onClick={handleClick}
        onDoubleClick={handleDoubleClick}
        onContextMenu={handleContextMenu}
      />
      {!tree && <div className={styles.empty}>No treemap data</div>}
      {tooltip && (
        <div
          className={styles.tooltip}
          style={{ left: `${tipLeft}px`, top: `${tipTop}px` }}
        >
          <div className={styles.tooltipHeader}>
            <span>
              {tooltip.rect.node.name}
              {markedDeletedRef.current.has(tooltip.rect.node.id)
                ? " (deleted)"
                : ""}
            </span>
            <span className={styles.tooltipSize}>
              {formatBytes(tooltip.rect.node.size)}
            </span>
          </div>
          <div className={styles.tooltipPath}>{tooltip.rect.path}</div>
        </div>
      )}
    </div>
  );
}
