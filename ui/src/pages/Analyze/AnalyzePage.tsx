import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import {
  Button,
  Dropdown,
  Input,
  Option,
  ProgressBar,
  makeStyles,
  tokens,
} from "@fluentui/react-components";
import {
  ChevronRight12Regular,
  Dismiss12Regular,
  FolderOpen20Regular,
  HardDrive20Regular,
  Play20Regular,
  Search16Regular,
  Stop20Regular,
} from "@fluentui/react-icons";
import {
  NodeContextMenu,
  type ContextMenuState,
} from "../../components/NodeContextMenu";
import { SelectionBar } from "../../components/SelectionBar";
import * as ipc from "../../ipc";
import { formatBytes, formatCount, truncateMiddle } from "../../lib/format";
import { useAnalyzer, type ToastNotice } from "../../state/AnalyzerContext";
import { Treemap } from "../../treemap/Treemap";
import type { DriveView, NodeId, NodeView } from "../../types";

const SPLITTER_KEY = "cleania.treemapHeight";

const useStyles = makeStyles({
  root: {
    display: "flex",
    flexDirection: "column",
    height: "100%",
    minHeight: 0,
    minWidth: 0,
  },
  toolbar: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
    height: "44px",
    padding: "0 12px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    flexShrink: 0,
  },
  driveDropdown: {
    minWidth: "250px",
  },
  driveOption: {
    display: "flex",
    flexDirection: "column",
    gap: "4px",
    width: "100%",
    padding: "2px 0",
  },
  driveOptionTop: {
    display: "flex",
    justifyContent: "space-between",
    gap: "12px",
    fontSize: tokens.fontSizeBase200,
    fontVariantNumeric: "tabular-nums",
  },
  driveBarTrack: {
    height: "4px",
    width: "100%",
    borderRadius: "2px",
    backgroundColor: tokens.colorNeutralBackground4,
    overflow: "hidden",
  },
  driveBarFill: {
    height: "100%",
    backgroundColor: tokens.colorBrandBackground,
  },
  spacer: {
    flex: 1,
  },
  searchInput: {
    width: "240px",
  },
  progressStrip: {
    display: "flex",
    flexDirection: "column",
    gap: "4px",
    padding: "6px 12px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground2,
    flexShrink: 0,
  },
  progressMeta: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "12px",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  progressPath: {
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    color: tokens.colorNeutralForeground3,
  },
  breadcrumbBar: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "12px",
    minHeight: "30px",
    padding: "2px 12px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    fontSize: tokens.fontSizeBase200,
    flexShrink: 0,
  },
  crumbs: {
    display: "flex",
    alignItems: "center",
    gap: "2px",
    overflowX: "auto",
    whiteSpace: "nowrap",
  },
  crumbBtn: {
    border: "none",
    background: "transparent",
    color: tokens.colorNeutralForeground2,
    cursor: "pointer",
    padding: "2px 5px",
    borderRadius: tokens.borderRadiusSmall,
    fontSize: tokens.fontSizeBase200,
    fontFamily: "inherit",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
      color: tokens.colorNeutralForeground1,
    },
  },
  crumbCurrent: {
    color: tokens.colorNeutralForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  stats: {
    color: tokens.colorNeutralForeground3,
    fontVariantNumeric: "tabular-nums",
    whiteSpace: "nowrap",
    flexShrink: 0,
  },
  workspace: {
    flex: 1,
    minHeight: 0,
    display: "flex",
    flexDirection: "column",
  },
  topSplit: {
    flex: 1,
    minHeight: "140px",
    display: "flex",
    minWidth: 0,
  },
  treeWrap: {
    flex: 1,
    minWidth: 0,
    minHeight: 0,
  },
  splitter: {
    height: "5px",
    cursor: "row-resize",
    backgroundColor: tokens.colorNeutralStroke2,
    flexShrink: 0,
    ":hover": {
      backgroundColor: tokens.colorBrandBackground,
    },
  },
  treemapWrap: {
    flexShrink: 0,
    minHeight: "120px",
    width: "100%",
  },
  emptyState: {
    flex: 1,
    display: "flex",
    flexDirection: "column",
    alignItems: "center",
    justifyContent: "center",
    padding: "32px 24px",
  },
  emptyInner: {
    width: "100%",
    maxWidth: "560px",
    display: "flex",
    flexDirection: "column",
    gap: "12px",
  },
  emptyTitle: {
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    fontSize: tokens.fontSizeBase500,
    fontWeight: tokens.fontWeightSemibold,
    color: tokens.colorNeutralForeground1,
    margin: 0,
  },
  emptyDesc: {
    fontSize: tokens.fontSizeBase300,
    color: tokens.colorNeutralForeground2,
    margin: 0,
  },
  driveList: {
    display: "flex",
    flexDirection: "column",
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    borderRadius: tokens.borderRadiusMedium,
    overflow: "hidden",
    backgroundColor: tokens.colorNeutralBackground1,
  },
  driveRow: {
    display: "flex",
    alignItems: "center",
    gap: "12px",
    padding: "12px 16px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    ":last-child": {
      borderBottom: "none",
    },
  },
  driveRowInfo: {
    flex: 1,
    minWidth: 0,
    display: "flex",
    flexDirection: "column",
    gap: "6px",
  },
  driveRowHeader: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    gap: "8px",
  },
  driveRowName: {
    fontSize: tokens.fontSizeBase300,
    fontWeight: tokens.fontWeightSemibold,
    color: tokens.colorNeutralForeground1,
  },
  driveRowMeta: {
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
});

import { SidePane } from "./SidePane";
import { TreeGrid } from "./TreeGrid";

function readInitialTreemapHeight(): number {
  try {
    const raw = window.localStorage.getItem(SPLITTER_KEY);
    if (raw) {
      const n = Number(raw);
      if (Number.isFinite(n) && n >= 120 && n <= 520) return n;
    }
  } catch {
    // ignore storage errors
  }
  return 300;
}

function formatDriveSummary(d: DriveView): string {
  const letter = d.path.replace(/\\$/, "");
  return `${letter}  ${formatBytes(d.freeBytes)} free of ${formatBytes(d.totalBytes)}`;
}

export interface AnalyzePageProps {
  isDark: boolean;
  onToast: (toast: ToastNotice) => void;
}

export function AnalyzePage({ isDark, onToast }: AnalyzePageProps) {
  const styles = useStyles();
  const {
    drives,
    selectedDrivePath,
    setSelectedDrivePath,
    scanRoot,
    zoomId,
    zoomNode,
    zoomPath,
    ancestors,
    scanning,
    scanProgress,
    revision,
    selectionSummary,
    startScan,
    cancelScan,
    zoomTo,
    clearSelection,
    requestDelete,
  } = useAnalyzer();

  const [treemapHeight, setTreemapHeight] = useState<number>(
    readInitialTreemapHeight
  );
  const [highlightExt, setHighlightExt] = useState<string | null>(null);
  const [revealNodeId, setRevealNodeId] = useState<NodeId | null>(null);
  const [searchInput, setSearchInput] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null);

  const dragRef = useRef<{ startY: number; startHeight: number } | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => {
      setDebouncedSearch(searchInput);
    }, 250);
    return () => window.clearTimeout(timer);
  }, [searchInput]);

  useEffect(() => {
    setHighlightExt(null);
  }, [zoomId]);

  const handleSplitterMouseDown = (e: ReactMouseEvent) => {
    e.preventDefault();
    dragRef.current = { startY: e.clientY, startHeight: treemapHeight };

    const onMove = (ev: MouseEvent) => {
      if (!dragRef.current) return;
      const delta = dragRef.current.startY - ev.clientY;
      const next = Math.max(
        120,
        Math.min(520, dragRef.current.startHeight + delta)
      );
      setTreemapHeight(next);
    };

    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
      if (dragRef.current) {
        dragRef.current = null;
      }
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  useEffect(() => {
    try {
      window.localStorage.setItem(SPLITTER_KEY, String(treemapHeight));
    } catch {
      // ignore
    }
  }, [treemapHeight]);

  const handleChooseFolder = async () => {
    const picked = await ipc.pickFolder();
    if (picked) {
      await startScan(picked);
    }
  };

  const handleCopyPath = useCallback(
    async (path: string) => {
      try {
        await navigator.clipboard.writeText(path);
        onToast({ intent: "info", title: "Path copied to clipboard" });
      } catch {
        onToast({ intent: "info", title: path });
      }
    },
    [onToast]
  );

  const handleContextMenu = useCallback(
    (node: NodeView, path: string, x: number, y: number) => {
      setContextMenu({ node, path, x, y });
    },
    []
  );

  const selectedDrive = drives.find((d) => d.path === selectedDrivePath);

  return (
    <div className={styles.root}>
      {/* Toolbar */}
      <div className={styles.toolbar}>
        <Dropdown
          size="small"
          className={styles.driveDropdown}
          aria-label="Select drive"
          value={
            selectedDrive
              ? formatDriveSummary(selectedDrive)
              : selectedDrivePath || "Select a drive"
          }
          selectedOptions={selectedDrivePath ? [selectedDrivePath] : []}
          onOptionSelect={(_ev, data) => {
            if (data.optionValue) {
              setSelectedDrivePath(data.optionValue);
            }
          }}
          disabled={scanning}
        >
          {drives.map((d) => {
            const usedPct =
              d.totalBytes > 0
                ? ((d.totalBytes - d.freeBytes) / d.totalBytes) * 100
                : 0;
            return (
              <Option
                key={d.path}
                value={d.path}
                text={formatDriveSummary(d)}
              >
                <div className={styles.driveOption}>
                  <div className={styles.driveOptionTop}>
                    <span>
                      <strong>{d.path.replace(/\\$/, "")}</strong>{" "}
                      {d.label ? `(${d.label})` : ""}
                    </span>
                    <span>
                      {formatBytes(d.freeBytes)} free of{" "}
                      {formatBytes(d.totalBytes)}
                    </span>
                  </div>
                  <div className={styles.driveBarTrack}>
                    <div
                      className={styles.driveBarFill}
                      style={{ width: `${Math.min(100, usedPct).toFixed(1)}%` }}
                    />
                  </div>
                </div>
              </Option>
            );
          })}
        </Dropdown>

        <Button
          size="small"
          appearance="secondary"
          icon={<FolderOpen20Regular />}
          onClick={handleChooseFolder}
          disabled={scanning}
        >
          Choose folder…
        </Button>

        {scanning ? (
          <Button
            size="small"
            appearance="secondary"
            icon={<Stop20Regular />}
            onClick={cancelScan}
          >
            Stop
          </Button>
        ) : (
          <Button
            size="small"
            appearance="primary"
            icon={<Play20Regular />}
            onClick={() => void startScan(selectedDrivePath)}
            disabled={!selectedDrivePath}
          >
            Scan
          </Button>
        )}

        <div className={styles.spacer} />

        <Input
          size="small"
          className={styles.searchInput}
          placeholder="Search files and folders"
          value={searchInput}
          disabled={!scanRoot}
          contentBefore={<Search16Regular />}
          contentAfter={
            searchInput ? (
              <Button
                size="small"
                appearance="transparent"
                icon={<Dismiss12Regular />}
                aria-label="Clear search"
                onClick={() => {
                  setSearchInput("");
                  setDebouncedSearch("");
                }}
              />
            ) : undefined
          }
          onChange={(_ev, data) => setSearchInput(data.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              setSearchInput("");
              setDebouncedSearch("");
            }
          }}
        />
      </div>

      {/* Scan progress */}
      {scanning && scanProgress && scanRoot && (
        <div className={styles.progressStrip} role="status" aria-live="polite">
          <ProgressBar />
          <div className={styles.progressMeta}>
            <span>
              {formatCount(scanProgress.files)} files ·{" "}
              {formatCount(scanProgress.dirs)} folders ·{" "}
              {formatBytes(scanProgress.bytes)}
            </span>
            <span className={styles.progressPath} title={scanProgress.current}>
              {truncateMiddle(scanProgress.current, 64)}
            </span>
          </div>
        </div>
      )}

      {/* Main body: empty state or results */}
      {!scanRoot && scanning ? (
        <div className={styles.emptyState}>
          <div className={styles.emptyInner} role="status" aria-live="polite">
            <h1 className={styles.emptyTitle}>Scanning</h1>
            <p className={styles.emptyDesc}>
              {scanProgress
                ? `${formatBytes(scanProgress.bytes)} in ${formatCount(scanProgress.files)} files and ${formatCount(scanProgress.dirs)} folders so far`
                : "Reading folders"}
            </p>
            <ProgressBar />
            <p className={styles.progressPath} title={scanProgress?.current}>
              {scanProgress ? truncateMiddle(scanProgress.current, 72) : "\u00a0"}
            </p>
          </div>
        </div>
      ) : !scanRoot || zoomId === null || !zoomNode ? (
        <div className={styles.emptyState}>
          <div className={styles.emptyInner}>
            <h1 className={styles.emptyTitle}>Analyze disk space</h1>
            <p className={styles.emptyDesc}>
              Select a drive or choose a folder to see where your space is going.
            </p>
            <div className={styles.driveList}>
              {drives.map((d) => {
                const used = Math.max(0, d.totalBytes - d.freeBytes);
                const usedPct =
                  d.totalBytes > 0 ? (used / d.totalBytes) * 100 : 0;
                return (
                  <div key={d.path} className={styles.driveRow}>
                    <HardDrive20Regular />
                    <div className={styles.driveRowInfo}>
                      <div className={styles.driveRowHeader}>
                        <span className={styles.driveRowName}>
                          {d.label
                            ? `${d.label} (${d.path.replace(/\\$/, "")})`
                            : d.path}
                        </span>
                        <span className={styles.driveRowMeta}>
                          {formatBytes(d.freeBytes)} free of{" "}
                          {formatBytes(d.totalBytes)}
                        </span>
                      </div>
                      <div className={styles.driveBarTrack}>
                        <div
                          className={styles.driveBarFill}
                          style={{
                            width: `${Math.min(100, usedPct).toFixed(1)}%`,
                          }}
                        />
                      </div>
                    </div>
                    <Button
                      size="small"
                      appearance="primary"
                      disabled={scanning}
                      onClick={() => void startScan(d.path)}
                    >
                      Scan
                    </Button>
                  </div>
                );
              })}
            </div>
          </div>
        </div>
      ) : (
        <>
          {/* Breadcrumb + stats */}
          <div className={styles.breadcrumbBar}>
            <nav className={styles.crumbs} aria-label="Folder path">
              {ancestors.map((crumb, idx) => {
                const isLast = idx === ancestors.length - 1;
                return (
                  <span
                    key={crumb.id}
                    style={{ display: "inline-flex", alignItems: "center" }}
                  >
                    {idx > 0 && (
                      <ChevronRight12Regular
                        style={{
                          color: tokens.colorNeutralForeground3,
                          margin: "0 2px",
                        }}
                      />
                    )}
                    <button
                      type="button"
                      className={
                        isLast
                          ? `${styles.crumbBtn} ${styles.crumbCurrent}`
                          : styles.crumbBtn
                      }
                      onClick={() => {
                        if (!isLast) void zoomTo(crumb.id);
                      }}
                    >
                      {crumb.name}
                    </button>
                  </span>
                );
              })}
            </nav>
            <div className={styles.stats}>
              {formatBytes(zoomNode.size)} · {formatCount(zoomNode.files)} files
              {" · "}
              {formatCount(zoomNode.dirs)} folders
            </div>
          </div>

          <div className={styles.workspace}>
            <div className={styles.topSplit}>
              <div className={styles.treeWrap}>
                <TreeGrid
                  isDark={isDark}
                  revealNodeId={revealNodeId}
                  onRevealHandled={() => setRevealNodeId(null)}
                  onContextMenu={handleContextMenu}
                  onCopyPath={(p) => void handleCopyPath(p)}
                />
              </div>
              <SidePane
                zoomId={zoomId}
                zoomSize={zoomNode.size}
                isDark={isDark}
                revision={revision}
                searchQuery={debouncedSearch}
                onClearSearch={() => {
                  setSearchInput("");
                  setDebouncedSearch("");
                }}
                highlightExt={highlightExt}
                onSelectExt={setHighlightExt}
                onContextMenu={handleContextMenu}
              />
            </div>

            <div
              className={styles.splitter}
              role="separator"
              aria-orientation="horizontal"
              aria-label="Resize treemap"
              onMouseDown={handleSplitterMouseDown}
            />

            <div
              className={styles.treemapWrap}
              style={{ height: `${treemapHeight}px` }}
            >
              <Treemap
                zoomId={zoomId}
                rootSize={zoomNode.size}
                rootPath={zoomPath || zoomNode.name}
                isDark={isDark}
                highlightExt={highlightExt}
                revision={revision}
                onSelectNode={(id) => setRevealNodeId(id)}
                onZoomDir={(id) => void zoomTo(id)}
              />
            </div>
          </div>

          <SelectionBar
            count={selectionSummary.count}
            totalBytes={selectionSummary.totalBytes}
            onRecycle={() => void requestDelete(selectionSummary.ids, false)}
            onDeletePermanent={() =>
              void requestDelete(selectionSummary.ids, true)
            }
            onClear={clearSelection}
          />
        </>
      )}

      <NodeContextMenu
        state={contextMenu}
        onClose={() => setContextMenu(null)}
        onOpen={(path) => void ipc.openPath(path)}
        onReveal={(path) => void ipc.reveal(path)}
        onCopyPath={(path) => void handleCopyPath(path)}
        onZoom={(node) => void zoomTo(node.id)}
        onRecycle={(node) => void requestDelete([node.id], false)}
        onDeletePermanent={(node) => void requestDelete([node.id], true)}
      />
    </div>
  );
}
