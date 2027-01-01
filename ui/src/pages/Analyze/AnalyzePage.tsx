import {
  Fragment,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import {
  Breadcrumb,
  BreadcrumbButton,
  BreadcrumbDivider,
  BreadcrumbItem,
  Button,
  Card,
  Dropdown,
  Field,
  Option,
  Popover,
  PopoverSurface,
  PopoverTrigger,
  ProgressBar,
  SearchBox,
  Text,
  Toolbar,
  ToolbarButton,
  Tooltip,
  makeStyles,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import {
  ArrowExport16Regular,
  ArrowSync16Regular,
  FolderOpen20Regular,
  HardDrive20Regular,
  Info16Regular,
  Play20Regular,
  Stop20Regular,
} from "@fluentui/react-icons";
import {
  NodeContextMenu,
  type ContextMenuState,
} from "../../components/NodeContextMenu";
import { SelectionBar } from "../../components/SelectionBar";
import * as ipc from "../../ipc";
import { formatBytes, formatCount, truncateMiddle } from "../../lib/format";
import {
  buildPathFromAncestors,
  useAnalyzer,
  type ToastNotice,
} from "../../state/AnalyzerContext";
import { Treemap } from "../../treemap/Treemap";
import type { DriveView, NodeId, NodeView } from "../../types";
import { SidePane } from "./SidePane";
import { TreeGrid } from "./TreeGrid";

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
    columnGap: tokens.spacingHorizontalS,
    minHeight: "48px",
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    flexShrink: 0,
  },
  driveDropdown: {
    minWidth: "260px",
  },
  driveOption: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
    width: "100%",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
  },
  driveOptionTop: {
    display: "flex",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    ...typographyStyles.caption1,
    fontVariantNumeric: "tabular-nums",
  },
  driveBarTrack: {
    height: "4px",
    width: "100%",
    borderRadius: tokens.borderRadiusSmall,
    backgroundColor: tokens.colorNeutralBackground6,
    overflow: "hidden",
  },
  driveBarFill: {
    height: "100%",
    backgroundColor: tokens.colorBrandBackground,
    borderRadius: tokens.borderRadiusSmall,
  },
  spacer: {
    flex: 1,
  },
  searchBox: {
    width: "240px",
  },
  tipsGrid: {
    display: "grid",
    gridTemplateColumns: "auto 1fr",
    columnGap: tokens.spacingHorizontalM,
    rowGap: tokens.spacingVerticalXS,
    alignItems: "baseline",
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
  },
  tipsCode: {
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
    color: tokens.colorNeutralForeground1,
    whiteSpace: "nowrap",
  },
  progressStrip: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
    paddingTop: tokens.spacingVerticalSNudge,
    paddingBottom: tokens.spacingVerticalSNudge,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    flexShrink: 0,
  },
  progressMeta: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  progressPath: {
    ...typographyStyles.caption1,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    color: tokens.colorNeutralForeground3,
  },
  breadcrumbBar: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    minHeight: "36px",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalM,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    flexShrink: 0,
  },
  breadcrumbWrap: {
    minWidth: 0,
    overflowX: "auto",
    whiteSpace: "nowrap",
  },
  breadcrumbMeta: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    flexShrink: 0,
  },
  breadcrumbActions: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXXS,
    flexShrink: 0,
  },
  stats: {
    ...typographyStyles.caption1,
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
    overflowX: "auto",
    overflowY: "hidden",
  },
  splitter: {
    height: "5px",
    cursor: "row-resize",
    backgroundColor: tokens.colorNeutralStroke2,
    flexShrink: 0,
    transitionProperty: "background-color",
    transitionDuration: tokens.durationFaster,
    transitionTimingFunction: tokens.curveEasyEase,
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
    ":hover": {
      backgroundColor: tokens.colorBrandStroke1,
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
    paddingTop: tokens.spacingVerticalXXXL,
    paddingBottom: tokens.spacingVerticalXXXL,
    paddingLeft: tokens.spacingHorizontalXXL,
    paddingRight: tokens.spacingHorizontalXXL,
  },
  emptyInner: {
    width: "100%",
    maxWidth: "560px",
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  emptyHeader: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
    textAlign: "center",
    alignItems: "center",
  },
  emptyTitle: {
    ...typographyStyles.title3,
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    color: tokens.colorNeutralForeground1,
    ...shorthands.margin(0),
  },
  emptyDesc: {
    ...typographyStyles.body1,
    color: tokens.colorNeutralForeground2,
    ...shorthands.margin(0),
  },
  driveCard: {
    ...shorthands.padding(0),
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    overflow: "hidden",
    rowGap: 0,
  },
  driveRow: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalM,
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    ":last-child": {
      borderBottomStyle: "none",
    },
  },
  driveIcon: {
    color: tokens.colorNeutralForeground2,
    flexShrink: 0,
  },
  driveRowInfo: {
    flex: 1,
    minWidth: 0,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalSNudge,
  },
  driveRowHeader: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalS,
  },
  driveRowName: {
    ...typographyStyles.body1Strong,
    color: tokens.colorNeutralForeground1,
  },
  driveRowMeta: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
});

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
    exporting,
    scanProgress,
    revision,
    scanRevision,
    deletedNodes,
    selectionSummary,
    startScan,
    cancelScan,
    rescanFolder,
    exportCsv,
    zoomTo,
    clearSelection,
    registerFileViews,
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

  const deletedIds = useMemo(
    () => new Set(deletedNodes.keys()),
    [deletedNodes]
  );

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

  const handleTreemapContextMenu = async (
    id: NodeId,
    x: number,
    y: number
  ) => {
    try {
      // The tree may not have loaded this node yet; delete needs its name and size.
      // The path comes from the node too: right after a zoom the drawn paths are stale.
      const chain = await ipc.analyzeAncestors(id);
      const node = chain.at(-1);
      if (!node) return;
      const path = buildPathFromAncestors(chain);
      registerFileViews([{ ...node, path }]);
      handleContextMenu(node, path, x, y);
    } catch (err) {
      onToast({ intent: "error", title: String(err) });
    }
  };

  const selectedDrive = drives.find((d) => d.path === selectedDrivePath);

  return (
    <div className={styles.root}>
      {/* Command bar */}
      <Toolbar
        size="small"
        className={styles.toolbar}
        aria-label="Analyze actions"
      >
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

        <ToolbarButton
          appearance="subtle"
          icon={<FolderOpen20Regular />}
          onClick={handleChooseFolder}
          disabled={scanning}
        >
          Choose folder…
        </ToolbarButton>

        {scanning ? (
          <ToolbarButton
            appearance="subtle"
            icon={<Stop20Regular />}
            onClick={cancelScan}
          >
            Stop
          </ToolbarButton>
        ) : (
          <ToolbarButton
            appearance="primary"
            icon={<Play20Regular />}
            onClick={() => void startScan(selectedDrivePath)}
            disabled={!selectedDrivePath}
          >
            Scan
          </ToolbarButton>
        )}

        <div className={styles.spacer} />

        <SearchBox
          size="small"
          className={styles.searchBox}
          placeholder="Search files and folders"
          aria-label="Search files and folders"
          value={searchInput}
          disabled={!scanRoot}
          onChange={(_ev, data) => {
            setSearchInput(data.value);
            if (!data.value) setDebouncedSearch("");
          }}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              setSearchInput("");
              setDebouncedSearch("");
            }
          }}
        />
        <Popover positioning="below-end">
          <PopoverTrigger disableButtonEnhancement>
            <Button
              size="small"
              appearance="subtle"
              icon={<Info16Regular />}
              aria-label="Search tips"
            />
          </PopoverTrigger>
          <PopoverSurface>
            <div className={styles.tipsGrid}>
              <code className={styles.tipsCode}>*.mp4</code>
              <span>files ending in .mp4</span>
              <code className={styles.tipsCode}>*.mp3|*.wav</code>
              <span>either one</span>
              <code className={styles.tipsCode}>report !draft</code>
              <span>contains report, not draft</span>
              <code className={styles.tipsCode}>&quot;my file&quot;</code>
              <span>exact text with spaces</span>
              <code className={styles.tipsCode}>&gt;=500m</code>
              <span>500 MB or larger</span>
              <code className={styles.tipsCode}>a&gt;1g</code>
              <span>more than 1 GB on disk</span>
              <code className={styles.tipsCode}>&lt;2025/01/01</code>
              <span>modified before 2025</span>
              <code className={styles.tipsCode}>&gt;=today-7</code>
              <span>modified in the last 7 days</span>
              <code className={styles.tipsCode}>=folder</code>
              <span>only folders</span>
              <code className={styles.tipsCode}>\Downloads\</code>
              <span>anywhere in the path</span>
              <code className={styles.tipsCode}>/\d&#123;4&#125;</code>
              <span>regular expression</span>
            </div>
          </PopoverSurface>
        </Popover>
      </Toolbar>

      {/* Scan progress */}
      {scanning && scanProgress && scanRoot && (
        <div className={styles.progressStrip}>
          <Field
            validationState="none"
            hint={
              <div className={styles.progressMeta}>
                <span>
                  {scanProgress.percent}% · {formatCount(scanProgress.files)}{" "}
                  files · {formatCount(scanProgress.dirs)} folders ·{" "}
                  {formatBytes(scanProgress.bytes)}
                </span>
                <span
                  className={styles.progressPath}
                  title={scanProgress.current}
                >
                  {truncateMiddle(scanProgress.current, 64)}
                </span>
              </div>
            }
          >
            <ProgressBar
              value={scanProgress.percent / 100}
              aria-label="Scan progress"
            />
          </Field>
        </div>
      )}

      {/* Main body: empty state or results */}
      {!scanRoot && scanning ? (
        <div className={styles.emptyState}>
          <div className={styles.emptyInner}>
            <div className={styles.emptyHeader}>
              <h1 className={styles.emptyTitle}>
                {scanProgress
                  ? `Scanning ${scanProgress.percent}%`
                  : "Scanning"}
              </h1>
              <p className={styles.emptyDesc}>
                {scanProgress
                  ? `${formatBytes(scanProgress.bytes)} in ${formatCount(scanProgress.files)} files and ${formatCount(scanProgress.dirs)} folders so far`
                  : "Reading folders"}
              </p>
            </div>
            <Field
              validationState="none"
              hint={
                <span
                  className={styles.progressPath}
                  title={scanProgress?.current}
                >
                  {scanProgress
                    ? truncateMiddle(scanProgress.current, 72)
                    : "\u00a0"}
                </span>
              }
            >
              <ProgressBar
                value={(scanProgress?.percent ?? 0) / 100}
                aria-label="Scan progress"
              />
            </Field>
          </div>
        </div>
      ) : !scanRoot || zoomId === null || !zoomNode ? (
        <div className={styles.emptyState}>
          <div className={styles.emptyInner}>
            <div className={styles.emptyHeader}>
              <h1 className={styles.emptyTitle}>Analyze disk space</h1>
              <p className={styles.emptyDesc}>
                Select a drive or choose a folder to see where your space is
                going.
              </p>
            </div>
            <Card appearance="outline" className={styles.driveCard}>
              {drives.map((d) => {
                const used = Math.max(0, d.totalBytes - d.freeBytes);
                const usedPct =
                  d.totalBytes > 0 ? (used / d.totalBytes) * 100 : 0;
                return (
                  <div key={d.path} className={styles.driveRow}>
                    <HardDrive20Regular className={styles.driveIcon} />
                    <div className={styles.driveRowInfo}>
                      <div className={styles.driveRowHeader}>
                        <Text className={styles.driveRowName}>
                          {d.label
                            ? `${d.label} (${d.path.replace(/\\$/, "")})`
                            : d.path}
                        </Text>
                        <Text className={styles.driveRowMeta}>
                          {formatBytes(d.freeBytes)} free of{" "}
                          {formatBytes(d.totalBytes)}
                        </Text>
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
            </Card>
          </div>
        </div>
      ) : (
        <>
          {/* Breadcrumb + stats */}
          <div className={styles.breadcrumbBar}>
            <div className={styles.breadcrumbWrap}>
              <Breadcrumb size="small" aria-label="Folder path">
                {ancestors.map((crumb, idx) => {
                  const isLast = idx === ancestors.length - 1;
                  return (
                    <Fragment key={crumb.id}>
                      {idx > 0 && <BreadcrumbDivider />}
                      <BreadcrumbItem>
                        <BreadcrumbButton
                          current={isLast}
                          onClick={() => {
                            if (!isLast) void zoomTo(crumb.id);
                          }}
                        >
                          {crumb.name}
                        </BreadcrumbButton>
                      </BreadcrumbItem>
                    </Fragment>
                  );
                })}
              </Breadcrumb>
            </div>
            <div className={styles.breadcrumbMeta}>
              <Text className={styles.stats}>
                {formatBytes(zoomNode.allocated)} · {formatCount(zoomNode.files)}{" "}
                files
                {" · "}
                {formatCount(zoomNode.dirs)} folders
              </Text>
              <div className={styles.breadcrumbActions}>
                <Tooltip content="Rescan this folder" relationship="label">
                  <Button
                    size="small"
                    appearance="subtle"
                    icon={<ArrowSync16Regular />}
                    aria-label="Rescan this folder"
                    disabled={scanning}
                    onClick={() => void rescanFolder(zoomId)}
                  />
                </Tooltip>
                <Tooltip content="Export to CSV" relationship="label">
                  <Button
                    size="small"
                    appearance="subtle"
                    icon={<ArrowExport16Regular />}
                    aria-label="Export to CSV"
                    disabled={exporting || scanning}
                    onClick={() => void exportCsv(zoomId)}
                  />
                </Tooltip>
              </div>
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
                zoomSize={zoomNode.allocated}
                isDark={isDark}
                revision={revision}
                searchQuery={debouncedSearch}
                onClearSearch={() => {
                  setSearchInput("");
                  setDebouncedSearch("");
                }}
                highlightExt={highlightExt}
                onSelectExt={setHighlightExt}
                onSelectNode={(id) => setRevealNodeId(id)}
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
                rootSize={zoomNode.allocated}
                rootPath={zoomPath || zoomNode.name}
                isDark={isDark}
                highlightExt={highlightExt}
                revision={scanRevision}
                deletedIds={deletedIds}
                onSelectNode={(id) => setRevealNodeId(id)}
                onZoomDir={(id) => void zoomTo(id)}
                onContextMenu={(id, x, y) =>
                  void handleTreemapContextMenu(id, x, y)
                }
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
        onRescan={(node) => void rescanFolder(node.id)}
        onExport={(node) => void exportCsv(node.id)}
        scanning={scanning}
        exporting={exporting}
        onRecycle={(node) => void requestDelete([node.id], false)}
        onDeletePermanent={(node) => void requestDelete([node.id], true)}
      />
    </div>
  );
}
