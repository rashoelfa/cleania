import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Checkbox,
  Tooltip,
  createFocusOutlineStyle,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import {
  ArrowDown12Regular,
  ArrowUp12Regular,
  ChevronRight12Regular,
  Document16Regular,
  Folder16Filled,
} from "@fluentui/react-icons";
import * as ipc from "../../ipc";
import { getExtColorToken } from "../../lib/colors";
import {
  formatBytes,
  formatCount,
  formatFullDate,
  formatPercent,
  formatRelativeTime,
  joinWinPath,
} from "../../lib/format";
import { useAnalyzer } from "../../state/AnalyzerContext";
import type { NodeId, NodeView } from "../../types";

type SortKey = "name" | "percent" | "size" | "files" | "dirs" | "modified";
type SortDir = "asc" | "desc";

interface FlatRow {
  node: NodeView;
  depth: number;
  parentId: NodeId;
  parentSize: number;
  path: string;
  expanded: boolean;
}

const ROW_HEIGHT = 32;

const useStyles = makeStyles({
  root: {
    display: "flex",
    flexDirection: "column",
    height: "100%",
    minWidth: 0,
    minHeight: 0,
    backgroundColor: "transparent",
  },
  header: {
    display: "grid",
    gridTemplateColumns: "minmax(200px, 1fr) 112px 88px 68px 64px 80px",
    alignItems: "center",
    height: "32px",
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    ...typographyStyles.caption1Strong,
    color: tokens.colorNeutralForeground2,
    userSelect: "none",
    flexShrink: 0,
  },
  headerCell: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXS,
    cursor: "pointer",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: "transparent",
    ...shorthands.borderStyle("none"),
    fontFamily: "inherit",
    fontSize: "inherit",
    fontWeight: "inherit",
    lineHeight: "inherit",
    color: "inherit",
    ...createFocusOutlineStyle(),
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
      color: tokens.colorNeutralForeground1,
    },
  },
  headerRight: {
    justifyContent: "flex-end",
  },
  scrollArea: {
    flex: 1,
    minHeight: 0,
    overflowY: "auto",
    overflowX: "hidden",
    ...createFocusOutlineStyle(),
  },
  row: {
    position: "absolute",
    top: 0,
    left: 0,
    width: "100%",
    height: `${ROW_HEIGHT}px`,
    display: "grid",
    gridTemplateColumns: "minmax(200px, 1fr) 112px 88px 68px 64px 80px",
    alignItems: "center",
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground1,
    cursor: "default",
    userSelect: "none",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  rowFocused: {
    backgroundColor: tokens.colorSubtleBackgroundSelected,
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundSelected,
    },
    "@media (forced-colors: active)": {
      backgroundColor: "Highlight",
      color: "HighlightText",
    },
  },
  nameCell: {
    display: "flex",
    alignItems: "center",
    minWidth: 0,
    columnGap: tokens.spacingHorizontalXXS,
  },
  checkbox: {
    marginRight: tokens.spacingHorizontalXXS,
  },
  chevronBtn: {
    width: "20px",
    height: "20px",
    display: "inline-flex",
    alignItems: "center",
    justifyContent: "center",
    ...shorthands.borderStyle("none"),
    backgroundColor: "transparent",
    color: tokens.colorNeutralForeground2,
    ...shorthands.padding(0),
    cursor: "pointer",
    flexShrink: 0,
    borderRadius: tokens.borderRadiusMedium,
    ...createFocusOutlineStyle(),
    transitionProperty: "transform",
    transitionDuration: tokens.durationFaster,
    transitionTimingFunction: tokens.curveEasyEase,
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  chevronExpanded: {
    transform: "rotate(90deg)",
  },
  chevronSpacer: {
    width: "20px",
    height: "20px",
    flexShrink: 0,
  },
  icon: {
    flexShrink: 0,
    marginRight: tokens.spacingHorizontalXS,
    display: "inline-flex",
    alignItems: "center",
  },
  folderIcon: {
    color: tokens.colorPaletteMarigoldForeground1,
  },
  nameText: {
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  pctCell: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
  },
  pctTrack: {
    flex: 1,
    height: "6px",
    borderRadius: tokens.borderRadiusSmall,
    backgroundColor: tokens.colorNeutralBackground6,
    overflow: "hidden",
  },
  pctFill: {
    height: "100%",
    backgroundColor: tokens.colorBrandBackground,
    borderRadius: tokens.borderRadiusSmall,
  },
  pctText: {
    width: "36px",
    textAlign: "right",
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
    flexShrink: 0,
  },
  numCell: {
    textAlign: "right",
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  sizeCell: {
    color: tokens.colorNeutralForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  empty: {
    paddingTop: tokens.spacingVerticalXXL,
    paddingBottom: tokens.spacingVerticalXXL,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    color: tokens.colorNeutralForeground3,
    ...typographyStyles.body1,
    textAlign: "center",
  },
});

function sortSiblings(
  list: NodeView[],
  sortKey: SortKey,
  sortDir: SortDir
): NodeView[] {
  const dir = sortDir === "asc" ? 1 : -1;
  return list.slice().sort((a, b) => {
    let cmp = 0;
    switch (sortKey) {
      case "name":
        cmp = a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
        break;
      case "percent":
      case "size":
        cmp = a.size - b.size;
        break;
      case "files":
        cmp = a.files - b.files;
        break;
      case "dirs":
        cmp = a.dirs - b.dirs;
        break;
      case "modified":
        cmp = a.modified - b.modified;
        break;
    }
    if (cmp !== 0) return cmp * dir;
    return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  });
}

export interface TreeGridProps {
  isDark: boolean;
  revealNodeId: NodeId | null;
  onRevealHandled: () => void;
  onContextMenu: (node: NodeView, path: string, x: number, y: number) => void;
  onCopyPath: (path: string) => void;
}

export function TreeGrid({
  revealNodeId,
  onRevealHandled,
  onContextMenu,
  onCopyPath,
}: TreeGridProps) {
  const styles = useStyles();
  const {
    zoomId,
    zoomNode,
    zoomPath,
    childrenCache,
    loadChildren,
    isNodeChecked,
    toggleSelect,
    zoomTo,
    requestDelete,
  } = useAnalyzer();

  const [expandedIds, setExpandedIds] = useState<Set<NodeId>>(() => new Set());
  const [focusedId, setFocusedId] = useState<NodeId | null>(null);
  const [sortKey, setSortKey] = useState<SortKey>("size");
  const [sortDir, setSortDir] = useState<SortDir>("desc");

  const scrollRef = useRef<HTMLDivElement | null>(null);

  // Reset expansion when zoom root changes
  useEffect(() => {
    setExpandedIds(new Set());
    setFocusedId(null);
    if (zoomId !== null) {
      void loadChildren(zoomId);
    }
  }, [zoomId, loadChildren]);

  const toggleExpand = useCallback(
    async (node: NodeView) => {
      if (!node.isDir || !node.hasChildren) return;
      if (expandedIds.has(node.id)) {
        setExpandedIds((prev) => {
          const next = new Set(prev);
          next.delete(node.id);
          return next;
        });
      } else {
        await loadChildren(node.id);
        setExpandedIds((prev) => {
          const next = new Set(prev);
          next.add(node.id);
          return next;
        });
      }
    },
    [expandedIds, loadChildren]
  );

  // Flatten visible tree rows
  const rows = useMemo<FlatRow[]>(() => {
    if (zoomId === null || !zoomNode) return [];
    const out: FlatRow[] = [];

    const visit = (
      parentId: NodeId,
      parentSize: number,
      parentPath: string,
      depth: number
    ) => {
      const rawChildren = childrenCache.get(parentId);
      if (!rawChildren || rawChildren.length === 0) return;
      const sorted = sortSiblings(rawChildren, sortKey, sortDir);
      for (const child of sorted) {
        const path = joinWinPath(parentPath, child.name);
        const expanded = child.isDir && expandedIds.has(child.id);
        out.push({
          node: child,
          depth,
          parentId,
          parentSize,
          path,
          expanded,
        });
        if (expanded) {
          visit(child.id, child.size, path, depth + 1);
        }
      }
    };

    visit(zoomId, zoomNode.size, zoomPath || zoomNode.name, 0);
    return out;
  }, [zoomId, zoomNode, zoomPath, childrenCache, expandedIds, sortKey, sortDir]);

  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
  });

  // Reveal a node clicked in the treemap: expand ancestors and scroll into view
  useEffect(() => {
    if (revealNodeId === null || zoomId === null) return;
    let cancelled = false;
    (async () => {
      try {
        const chain = await ipc.analyzeAncestors(revealNodeId);
        if (cancelled || chain.length === 0) return;
        const zoomIdx = chain.findIndex((n) => n.id === zoomId);
        if (zoomIdx < 0) return;
        const toExpand = chain.slice(zoomIdx + 1, chain.length - 1);
        for (const dir of toExpand) {
          await loadChildren(dir.id);
        }
        if (cancelled) return;
        setExpandedIds((prev) => {
          const next = new Set(prev);
          for (const dir of toExpand) next.add(dir.id);
          return next;
        });
        setFocusedId(revealNodeId);
      } finally {
        if (!cancelled) onRevealHandled();
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [revealNodeId, zoomId, loadChildren, onRevealHandled]);

  // Scroll focused row into view when revealed
  useEffect(() => {
    if (focusedId === null) return;
    const idx = rows.findIndex((r) => r.node.id === focusedId);
    if (idx >= 0) {
      virtualizer.scrollToIndex(idx, { align: "auto" });
    }
  }, [focusedId, rows, virtualizer]);

  const handleSort = (key: SortKey) => {
    if (sortKey === key) {
      setSortDir((d) => (d === "desc" ? "asc" : "desc"));
    } else {
      setSortKey(key);
      setSortDir(key === "name" ? "asc" : "desc");
    }
  };

  const handleKeyDown = async (e: KeyboardEvent<HTMLDivElement>) => {
    if (rows.length === 0) return;
    const currentIdx = rows.findIndex((r) => r.node.id === focusedId);
    const current = currentIdx >= 0 ? rows[currentIdx] : null;

    if (e.key === "ArrowDown") {
      e.preventDefault();
      const nextIdx = Math.min(rows.length - 1, currentIdx + 1);
      setFocusedId(rows[nextIdx].node.id);
      virtualizer.scrollToIndex(nextIdx, { align: "auto" });
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      const nextIdx = currentIdx <= 0 ? 0 : currentIdx - 1;
      setFocusedId(rows[nextIdx].node.id);
      virtualizer.scrollToIndex(nextIdx, { align: "auto" });
    } else if (e.key === "ArrowRight" && current) {
      e.preventDefault();
      if (current.node.isDir && current.node.hasChildren) {
        if (!current.expanded) {
          await toggleExpand(current.node);
        } else if (
          currentIdx + 1 < rows.length &&
          rows[currentIdx + 1].depth > current.depth
        ) {
          setFocusedId(rows[currentIdx + 1].node.id);
        }
      }
    } else if (e.key === "ArrowLeft" && current) {
      e.preventDefault();
      if (current.expanded) {
        await toggleExpand(current.node);
      } else if (current.depth > 0) {
        setFocusedId(current.parentId);
      }
    } else if (e.key === " " && current) {
      e.preventDefault();
      const { inherited } = isNodeChecked(current.node.id);
      if (!inherited) {
        toggleSelect(current.node, current.path);
      }
    } else if (e.key === "Enter" && current) {
      e.preventDefault();
      if (current.node.isDir) {
        void zoomTo(current.node.id);
      } else {
        void ipc.openPath(current.path);
      }
    } else if (e.key === "Delete" && current) {
      e.preventDefault();
      void requestDelete([current.node.id], e.shiftKey);
    } else if (
      (e.ctrlKey || e.metaKey) &&
      e.key.toLowerCase() === "c" &&
      current
    ) {
      e.preventDefault();
      onCopyPath(current.path);
    }
  };

  const renderSortIcon = (key: SortKey) => {
    if (sortKey !== key) return null;
    return sortDir === "desc" ? <ArrowDown12Regular /> : <ArrowUp12Regular />;
  };

  const handleRowContextMenu = (e: MouseEvent, row: FlatRow) => {
    e.preventDefault();
    setFocusedId(row.node.id);
    onContextMenu(row.node, row.path, e.clientX, e.clientY);
  };

  return (
    <div className={styles.root}>
      <div className={styles.header} role="row">
        <button
          type="button"
          className={styles.headerCell}
          role="columnheader"
          onClick={() => handleSort("name")}
        >
          Name {renderSortIcon("name")}
        </button>
        <button
          type="button"
          className={mergeClasses(styles.headerCell, styles.headerRight)}
          role="columnheader"
          onClick={() => handleSort("percent")}
        >
          % of parent {renderSortIcon("percent")}
        </button>
        <button
          type="button"
          className={mergeClasses(styles.headerCell, styles.headerRight)}
          role="columnheader"
          onClick={() => handleSort("size")}
        >
          Size {renderSortIcon("size")}
        </button>
        <button
          type="button"
          className={mergeClasses(styles.headerCell, styles.headerRight)}
          role="columnheader"
          onClick={() => handleSort("files")}
        >
          Files {renderSortIcon("files")}
        </button>
        <button
          type="button"
          className={mergeClasses(styles.headerCell, styles.headerRight)}
          role="columnheader"
          onClick={() => handleSort("dirs")}
        >
          Folders {renderSortIcon("dirs")}
        </button>
        <button
          type="button"
          className={mergeClasses(styles.headerCell, styles.headerRight)}
          role="columnheader"
          onClick={() => handleSort("modified")}
        >
          Modified {renderSortIcon("modified")}
        </button>
      </div>

      <div
        ref={scrollRef}
        className={styles.scrollArea}
        role="treegrid"
        aria-label="Disk usage tree"
        tabIndex={0}
        onKeyDown={handleKeyDown}
      >
        {rows.length === 0 ? (
          <div className={styles.empty}>This folder is empty.</div>
        ) : (
          <div
            style={{
              height: `${virtualizer.getTotalSize()}px`,
              width: "100%",
              position: "relative",
            }}
          >
            {virtualizer.getVirtualItems().map((vRow) => {
              const row = rows[vRow.index];
              const { node } = row;
              const { checked, inherited } = isNodeChecked(node.id);
              const pct =
                row.parentSize > 0
                  ? Math.min(100, (node.size / row.parentSize) * 100)
                  : 0;
              const isFocused = focusedId === node.id;

              return (
                <div
                  key={node.id}
                  role="row"
                  aria-level={row.depth + 1}
                  aria-expanded={node.isDir ? row.expanded : undefined}
                  aria-selected={isFocused}
                  className={mergeClasses(
                    styles.row,
                    isFocused && styles.rowFocused
                  )}
                  style={{
                    transform: `translateY(${vRow.start}px)`,
                  }}
                  onClick={() => setFocusedId(node.id)}
                  onDoubleClick={() => {
                    if (node.isDir) {
                      void zoomTo(node.id);
                    } else {
                      void ipc.openPath(row.path);
                    }
                  }}
                  onContextMenu={(e) => handleRowContextMenu(e, row)}
                >
                  <div
                    role="gridcell"
                    className={styles.nameCell}
                    style={{ paddingLeft: `${row.depth * 16}px` }}
                  >
                    <Checkbox
                      size="medium"
                      className={styles.checkbox}
                      checked={checked}
                      disabled={inherited}
                      aria-label={`Select ${node.name}`}
                      onClick={(e) => e.stopPropagation()}
                      onChange={() => toggleSelect(node, row.path)}
                    />
                    {node.isDir && node.hasChildren ? (
                      <button
                        type="button"
                        className={mergeClasses(
                          styles.chevronBtn,
                          row.expanded && styles.chevronExpanded
                        )}
                        aria-label={row.expanded ? "Collapse" : "Expand"}
                        onClick={(e) => {
                          e.stopPropagation();
                          void toggleExpand(node);
                        }}
                      >
                        <ChevronRight12Regular />
                      </button>
                    ) : (
                      <span className={styles.chevronSpacer} />
                    )}
                    <span className={styles.icon}>
                      {node.isDir ? (
                        <Folder16Filled className={styles.folderIcon} />
                      ) : (
                        <Document16Regular
                          style={{ color: getExtColorToken(node.ext) }}
                        />
                      )}
                    </span>
                    <span className={styles.nameText} title={row.path}>
                      {node.name}
                    </span>
                  </div>

                  <div role="gridcell" className={styles.pctCell}>
                    <div className={styles.pctTrack}>
                      <div
                        className={styles.pctFill}
                        style={{ width: `${pct.toFixed(1)}%` }}
                      />
                    </div>
                    <span className={styles.pctText}>
                      {formatPercent(node.size, row.parentSize)}
                    </span>
                  </div>

                  <div
                    role="gridcell"
                    className={mergeClasses(styles.numCell, styles.sizeCell)}
                  >
                    {formatBytes(node.size)}
                  </div>

                  <div role="gridcell" className={styles.numCell}>
                    {node.isDir ? formatCount(node.files) : "—"}
                  </div>

                  <div role="gridcell" className={styles.numCell}>
                    {node.isDir ? formatCount(node.dirs) : "—"}
                  </div>

                  <div role="gridcell" className={styles.numCell}>
                    <Tooltip
                      content={formatFullDate(node.modified)}
                      relationship="label"
                    >
                      <span>{formatRelativeTime(node.modified)}</span>
                    </Tooltip>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
