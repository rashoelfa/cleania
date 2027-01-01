import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Button,
  Checkbox,
  Dropdown,
  InteractionTag,
  InteractionTagPrimary,
  InteractionTagSecondary,
  Option,
  Spinner,
  Tab,
  TabList,
  Text,
  createFocusOutlineStyle,
  makeStyles,
  mergeClasses,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { Dismiss12Regular } from "@fluentui/react-icons";
import * as ipc from "../../ipc";
import { formatExtLabel, getExtColorToken } from "../../lib/colors";
import {
  formatBytes,
  formatChangeKind,
  formatChangeSummary,
  formatCount,
  formatFullDate,
  formatPercent,
  formatSignedBytes,
} from "../../lib/format";
import { useAnalyzer } from "../../state/AnalyzerContext";
import type {
  Comparison,
  ExtStat,
  FileView,
  NodeId,
  NodeView,
  SnapshotInfo,
} from "../../types";

const useStyles = makeStyles({
  root: {
    display: "flex",
    flexDirection: "column",
    width: "340px",
    flexShrink: 0,
    minHeight: 0,
    borderLeftWidth: tokens.strokeWidthThin,
    borderLeftStyle: "solid",
    borderLeftColor: tokens.colorNeutralStroke2,
  },
  header: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    minHeight: "36px",
    flexShrink: 0,
  },
  searchTitle: {
    ...typographyStyles.caption1Strong,
    color: tokens.colorNeutralForeground1,
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
  },
  filterBar: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    flexShrink: 0,
  },
  listScroll: {
    flex: 1,
    minHeight: 0,
    overflowY: "auto",
    overflowX: "hidden",
  },
  extRow: {
    display: "grid",
    gridTemplateColumns: "14px minmax(60px, 1fr) 74px 44px 64px",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    height: "30px",
    paddingLeft: tokens.spacingHorizontalMNudge,
    paddingRight: tokens.spacingHorizontalMNudge,
    ...typographyStyles.caption1,
    cursor: "pointer",
    userSelect: "none",
    ...createFocusOutlineStyle(),
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  extRowActive: {
    backgroundColor: tokens.colorSubtleBackgroundSelected,
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundSelected,
    },
    "@media (forced-colors: active)": {
      backgroundColor: "Highlight",
      color: "HighlightText",
    },
  },
  swatch: {
    width: "10px",
    height: "10px",
    borderRadius: tokens.borderRadiusSmall,
    flexShrink: 0,
    display: "inline-block",
  },
  extName: {
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    color: tokens.colorNeutralForeground1,
    fontWeight: tokens.fontWeightMedium,
  },
  num: {
    textAlign: "right",
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
    whiteSpace: "nowrap",
  },
  sizeStrong: {
    color: tokens.colorNeutralForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  fileRow: {
    position: "absolute",
    top: 0,
    left: 0,
    width: "100%",
    height: "44px",
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    userSelect: "none",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  fileMeta: {
    flex: 1,
    minWidth: 0,
    display: "flex",
    flexDirection: "column",
  },
  fileTop: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalS,
  },
  fileName: {
    ...typographyStyles.caption1Strong,
    color: tokens.colorNeutralForeground1,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  filePath: {
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  empty: {
    paddingTop: tokens.spacingVerticalXL,
    paddingBottom: tokens.spacingVerticalXL,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    textAlign: "center",
    color: tokens.colorNeutralForeground3,
    ...typographyStyles.caption1,
  },
  changesControls: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    flexShrink: 0,
  },
  compareLabel: {
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
  },
  compareDropdown: {
    width: "100%",
    minWidth: 0,
  },
  changeSummary: {
    ...typographyStyles.caption1Strong,
    color: tokens.colorNeutralForeground1,
  },
  changeRow: {
    display: "flex",
    flexDirection: "column",
    rowGap: "2px",
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    userSelect: "none",
  },
  changeRowInteractive: {
    cursor: "pointer",
    ...createFocusOutlineStyle(),
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  changeKindLine: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalS,
  },
  changeKind: {
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
    whiteSpace: "nowrap",
    flexShrink: 0,
  },
  deltaPos: {
    color: tokens.colorPaletteRedForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  deltaNeg: {
    color: tokens.colorPaletteGreenForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
});

function folderNameFromPath(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.length > 0 ? parts[parts.length - 1] : path;
}

export interface SidePaneProps {
  zoomId: NodeId;
  zoomSize: number;
  isDark: boolean;
  revision: number;
  searchQuery: string;
  onClearSearch: () => void;
  highlightExt: string | null;
  onSelectExt: (ext: string | null) => void;
  onOpenFolder: (id: NodeId) => void;
  onContextMenu: (node: NodeView, path: string, x: number, y: number) => void;
}

export function SidePane({
  zoomId,
  zoomSize,
  revision,
  searchQuery,
  onClearSearch,
  highlightExt,
  onSelectExt,
  onOpenFolder,
  onContextMenu,
}: SidePaneProps) {
  const styles = useStyles();
  const { isNodeChecked, toggleSelect, registerFileViews } = useAnalyzer();

  const [tab, setTab] = useState<"types" | "largest" | "changes">("types");
  const [extStats, setExtStats] = useState<ExtStat[]>([]);
  const [largestFiles, setLargestFiles] = useState<FileView[]>([]);
  const [searchResults, setSearchResults] = useState<FileView[]>([]);
  const [searchError, setSearchError] = useState<string | null>(null);

  const [history, setHistory] = useState<SnapshotInfo[]>([]);
  const [historyLoading, setHistoryLoading] = useState(false);
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [selectedSnapshotId, setSelectedSnapshotId] = useState<string | null>(
    null
  );
  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [compareLoading, setCompareLoading] = useState(false);
  const [compareError, setCompareError] = useState<string | null>(null);

  const isSearching = searchQuery.trim().length >= 2;
  const listScrollRef = useRef<HTMLDivElement | null>(null);

  // Fetch file types
  useEffect(() => {
    let cancelled = false;
    ipc
      .analyzeExtensions(zoomId)
      .then((stats) => {
        if (!cancelled) setExtStats(stats);
      })
      .catch(() => {
        if (!cancelled) setExtStats([]);
      });
    return () => {
      cancelled = true;
    };
  }, [zoomId, revision]);

  // Fetch largest files (filtered by highlightExt if set)
  useEffect(() => {
    let cancelled = false;
    ipc
      .analyzeLargest(zoomId, 200, highlightExt)
      .then((files) => {
        if (!cancelled) {
          setLargestFiles(files);
          registerFileViews(files);
        }
      })
      .catch(() => {
        if (!cancelled) setLargestFiles([]);
      });
    return () => {
      cancelled = true;
    };
  }, [zoomId, highlightExt, revision, registerFileViews]);

  // Fetch search results
  useEffect(() => {
    const q = searchQuery.trim();
    if (q.length < 2) {
      setSearchResults([]);
      setSearchError(null);
      return;
    }
    let cancelled = false;
    setSearchError(null);
    ipc
      .analyzeSearch(zoomId, q, 500)
      .then((results) => {
        if (!cancelled) {
          setSearchError(null);
          setSearchResults(results);
          registerFileViews(results);
        }
      })
      .catch((err) => {
        if (!cancelled) {
          setSearchResults([]);
          setSearchError(typeof err === "string" ? err : String(err));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [zoomId, searchQuery, revision, registerFileViews]);

  // Fetch history when Changes tab is shown or revision changes
  useEffect(() => {
    if (tab !== "changes" || isSearching) return;
    let cancelled = false;
    setHistoryLoading(true);
    setHistoryError(null);
    ipc
      .analyzeHistory()
      .then((items) => {
        if (cancelled) return;
        setHistory(items);
        setSelectedSnapshotId((prev) =>
          prev && items.some((s) => s.id === prev)
            ? prev
            : (items[0]?.id ?? null)
        );
      })
      .catch((err) => {
        if (cancelled) return;
        setHistory([]);
        setSelectedSnapshotId(null);
        setComparison(null);
        setHistoryError(typeof err === "string" ? err : String(err));
      })
      .finally(() => {
        if (!cancelled) setHistoryLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [tab, revision, isSearching]);

  // Runs after the history above has loaded, which happens on every revision: a snapshot of a
  // previously scanned drive must never be compared with this one.
  useEffect(() => {
    if (tab !== "changes" || isSearching) return;
    if (!history.some((h) => h.id === selectedSnapshotId)) {
      setComparison(null);
      setCompareError(null);
      setCompareLoading(false);
      return;
    }
    let cancelled = false;
    setCompareLoading(true);
    setCompareError(null);
    ipc
      .analyzeCompare(selectedSnapshotId!)
      .then((cmp) => {
        if (!cancelled) setComparison(cmp);
      })
      .catch((err) => {
        if (!cancelled) {
          setComparison(null);
          setCompareError(typeof err === "string" ? err : String(err));
        }
      })
      .finally(() => {
        if (!cancelled) setCompareLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [tab, selectedSnapshotId, history, isSearching]);

  const activeFileList = isSearching ? searchResults : largestFiles;

  const fileVirtualizer = useVirtualizer({
    count: activeFileList.length,
    getScrollElement: () => listScrollRef.current,
    estimateSize: () => 44,
    overscan: 10,
  });

  const handleExtClick = (ext: string) => {
    if (highlightExt === ext) {
      onSelectExt(null);
    } else {
      onSelectExt(ext);
      setTab("largest");
    }
  };

  return (
    <aside className={styles.root} aria-label="Details">
      <div className={styles.header}>
        {isSearching ? (
          <>
            <Text className={styles.searchTitle}>
              Search results ({formatCount(searchResults.length)})
            </Text>
            <Button
              size="small"
              appearance="subtle"
              icon={<Dismiss12Regular />}
              onClick={onClearSearch}
              aria-label="Clear search"
            >
              Clear
            </Button>
          </>
        ) : (
          <TabList
            size="small"
            selectedValue={tab}
            onTabSelect={(_ev, data) =>
              setTab(data.value as "types" | "largest" | "changes")
            }
          >
            <Tab value="types">File types</Tab>
            <Tab value="largest">Largest files</Tab>
            <Tab value="changes">Changes</Tab>
          </TabList>
        )}
      </div>

      {!isSearching && tab === "largest" && highlightExt !== null && (
        <div className={styles.filterBar}>
          <span>Filtered by</span>
          <InteractionTag size="extra-small" appearance="brand">
            <InteractionTagPrimary
              hasSecondaryAction
              icon={
                <span
                  className={styles.swatch}
                  style={{ backgroundColor: getExtColorToken(highlightExt) }}
                />
              }
            >
              {formatExtLabel(highlightExt)}
            </InteractionTagPrimary>
            <InteractionTagSecondary
              aria-label="Remove filter"
              onClick={() => onSelectExt(null)}
            />
          </InteractionTag>
        </div>
      )}

      {!isSearching && tab === "changes" ? (
        <>
          {history.length > 0 && (
            <div className={styles.changesControls}>
              {history.length > 1 && (
                <>
                  <span className={styles.compareLabel}>Compared with</span>
                  <Dropdown
                    size="small"
                    className={styles.compareDropdown}
                    aria-label="Compared with"
                    value={formatFullDate(
                      history.find((s) => s.id === selectedSnapshotId)
                        ?.takenMs ?? history[0].takenMs
                    )}
                    selectedOptions={
                      selectedSnapshotId ? [selectedSnapshotId] : []
                    }
                    onOptionSelect={(_ev, data) => {
                      if (data.optionValue) {
                        setSelectedSnapshotId(data.optionValue);
                      }
                    }}
                  >
                    {history.map((snap) => (
                      <Option key={snap.id} value={snap.id}>
                        {formatFullDate(snap.takenMs)}
                      </Option>
                    ))}
                  </Dropdown>
                </>
              )}
              {comparison && (
                <Text className={styles.changeSummary}>
                  {formatChangeSummary(
                    comparison.beforeBytes,
                    comparison.afterBytes,
                    comparison.takenMs
                  )}
                </Text>
              )}
            </div>
          )}
          <div className={styles.listScroll}>
            {historyLoading || compareLoading ? (
              <div className={styles.empty}>
                <Spinner size="tiny" label="Loading…" />
              </div>
            ) : historyError || compareError ? (
              <div className={styles.empty} role="alert">
                {historyError ?? compareError}
              </div>
            ) : history.length === 0 ? (
              <div className={styles.empty}>
                Nothing to compare yet. Scan this drive again later to see what
                changed.
              </div>
            ) : !comparison || comparison.rows.length === 0 ? (
              <div className={styles.empty}>
                No folder changed by more than 10 MB.
              </div>
            ) : (
              comparison.rows.map((row) => {
                const name = folderNameFromPath(row.path);
                const interactive = row.id !== null;
                return (
                  <div
                    key={`${row.kind}:${row.path}`}
                    role={interactive ? "button" : undefined}
                    tabIndex={interactive ? 0 : undefined}
                    className={mergeClasses(
                      styles.changeRow,
                      interactive && styles.changeRowInteractive
                    )}
                    onClick={
                      interactive ? () => onOpenFolder(row.id!) : undefined
                    }
                    onKeyDown={
                      interactive
                        ? (e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault();
                              onOpenFolder(row.id!);
                            }
                          }
                        : undefined
                    }
                  >
                    <div className={styles.fileTop}>
                      <span className={styles.fileName} title={name}>
                        {name}
                      </span>
                      <span
                        className={mergeClasses(
                          styles.num,
                          row.delta > 0
                            ? styles.deltaPos
                            : row.delta < 0
                              ? styles.deltaNeg
                              : styles.sizeStrong
                        )}
                      >
                        {formatSignedBytes(row.delta)}
                      </span>
                    </div>
                    <div className={styles.changeKindLine}>
                      <span className={styles.filePath} title={row.path}>
                        {row.path}
                      </span>
                      <span className={styles.changeKind}>
                        {formatChangeKind(row.kind)}
                      </span>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </>
      ) : !isSearching && tab === "types" ? (
        <div className={styles.listScroll}>
          {extStats.length === 0 ? (
            <div className={styles.empty}>No files in this folder.</div>
          ) : (
            extStats.map((stat) => {
              const active = highlightExt === stat.ext;
              return (
                <div
                  key={stat.ext || "__none__"}
                  role="button"
                  tabIndex={0}
                  aria-pressed={active}
                  className={mergeClasses(
                    styles.extRow,
                    active && styles.extRowActive
                  )}
                  onClick={() => handleExtClick(stat.ext)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      handleExtClick(stat.ext);
                    }
                  }}
                  title={`${formatExtLabel(stat.ext)} — ${formatBytes(stat.bytes)} (${formatCount(stat.files)} files)`}
                >
                  <span
                    className={styles.swatch}
                    style={{ backgroundColor: getExtColorToken(stat.ext) }}
                  />
                  <span className={styles.extName}>
                    {formatExtLabel(stat.ext)}
                  </span>
                  <span className={mergeClasses(styles.num, styles.sizeStrong)}>
                    {formatBytes(stat.bytes)}
                  </span>
                  <span className={styles.num}>
                    {formatPercent(stat.bytes, zoomSize)}
                  </span>
                  <span className={styles.num}>
                    {formatCount(stat.files)}
                  </span>
                </div>
              );
            })
          )}
        </div>
      ) : (
        <div ref={listScrollRef} className={styles.listScroll}>
          {isSearching && searchError ? (
            <div className={styles.empty} role="alert">
              {searchError}
            </div>
          ) : activeFileList.length === 0 ? (
            <div className={styles.empty}>
              {isSearching
                ? `No matches for "${searchQuery.trim()}".`
                : "No files to show."}
            </div>
          ) : (
            <div
              style={{
                height: `${fileVirtualizer.getTotalSize()}px`,
                width: "100%",
                position: "relative",
              }}
            >
              {fileVirtualizer.getVirtualItems().map((vRow) => {
                const file = activeFileList[vRow.index];
                const { checked, inherited } = isNodeChecked(file.id);
                return (
                  <div
                    key={file.id}
                    className={styles.fileRow}
                    style={{ transform: `translateY(${vRow.start}px)` }}
                    onContextMenu={(e) => {
                      e.preventDefault();
                      onContextMenu(file, file.path, e.clientX, e.clientY);
                    }}
                  >
                    <Checkbox
                      size="medium"
                      checked={checked}
                      disabled={inherited}
                      aria-label={`Select ${file.name}`}
                      onChange={() => toggleSelect(file, file.path)}
                    />
                    <div className={styles.fileMeta}>
                      <div className={styles.fileTop}>
                        <span className={styles.fileName} title={file.name}>
                          {file.name}
                        </span>
                        <span
                          className={mergeClasses(
                            styles.num,
                            styles.sizeStrong
                          )}
                        >
                          {formatBytes(file.allocated)}
                        </span>
                      </div>
                      <span className={styles.filePath} title={file.path}>
                        {file.path}
                      </span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      )}
    </aside>
  );
}
