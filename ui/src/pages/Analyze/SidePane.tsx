import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Button,
  Checkbox,
  Tab,
  TabList,
  makeStyles,
  mergeClasses,
  tokens,
} from "@fluentui/react-components";
import { Dismiss12Regular } from "@fluentui/react-icons";
import * as ipc from "../../ipc";
import { formatExtLabel, getExtColor } from "../../lib/colors";
import { formatBytes, formatCount, formatPercent } from "../../lib/format";
import { useAnalyzer } from "../../state/AnalyzerContext";
import type { ExtStat, FileView, NodeId, NodeView } from "../../types";

const useStyles = makeStyles({
  root: {
    display: "flex",
    flexDirection: "column",
    width: "340px",
    flexShrink: 0,
    minHeight: 0,
    borderLeft: `1px solid ${tokens.colorNeutralStroke2}`,
  },
  header: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    padding: "2px 8px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    minHeight: "36px",
    flexShrink: 0,
  },
  searchTitle: {
    fontSize: tokens.fontSizeBase200,
    fontWeight: tokens.fontWeightSemibold,
    color: tokens.colorNeutralForeground1,
    padding: "4px 4px",
  },
  filterBar: {
    display: "flex",
    alignItems: "center",
    gap: "6px",
    padding: "4px 8px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground2,
    fontSize: tokens.fontSizeBase200,
    flexShrink: 0,
  },
  filterChip: {
    display: "inline-flex",
    alignItems: "center",
    gap: "4px",
    padding: "2px 6px",
    borderRadius: tokens.borderRadiusSmall,
    backgroundColor: tokens.colorBrandBackground2,
    color: tokens.colorBrandForeground2,
    fontWeight: tokens.fontWeightSemibold,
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
    gap: "6px",
    height: "28px",
    padding: "0 10px",
    fontSize: tokens.fontSizeBase200,
    cursor: "pointer",
    userSelect: "none",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  extRowActive: {
    backgroundColor: tokens.colorSubtleBackgroundSelected,
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundSelected,
    },
  },
  swatch: {
    width: "10px",
    height: "10px",
    borderRadius: "2px",
    flexShrink: 0,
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
    fontWeight: tokens.fontWeightMedium,
  },
  fileRow: {
    position: "absolute",
    top: 0,
    left: 0,
    width: "100%",
    height: "42px",
    display: "flex",
    alignItems: "center",
    gap: "6px",
    padding: "0 8px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke3}`,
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
    gap: "8px",
  },
  fileName: {
    fontSize: tokens.fontSizeBase200,
    fontWeight: tokens.fontWeightMedium,
    color: tokens.colorNeutralForeground1,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  filePath: {
    fontSize: tokens.fontSizeBase100,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  empty: {
    padding: "20px 12px",
    textAlign: "center",
    color: tokens.colorNeutralForeground3,
    fontSize: tokens.fontSizeBase200,
  },
});

export interface SidePaneProps {
  zoomId: NodeId;
  zoomSize: number;
  isDark: boolean;
  revision: number;
  searchQuery: string;
  onClearSearch: () => void;
  highlightExt: string | null;
  onSelectExt: (ext: string | null) => void;
  onContextMenu: (node: NodeView, path: string, x: number, y: number) => void;
}

export function SidePane({
  zoomId,
  zoomSize,
  isDark,
  revision,
  searchQuery,
  onClearSearch,
  highlightExt,
  onSelectExt,
  onContextMenu,
}: SidePaneProps) {
  const styles = useStyles();
  const { isNodeChecked, toggleSelect, registerFileViews } = useAnalyzer();

  const [tab, setTab] = useState<"types" | "largest">("types");
  const [extStats, setExtStats] = useState<ExtStat[]>([]);
  const [largestFiles, setLargestFiles] = useState<FileView[]>([]);
  const [searchResults, setSearchResults] = useState<FileView[]>([]);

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
      return;
    }
    let cancelled = false;
    ipc
      .analyzeSearch(zoomId, q, 500)
      .then((results) => {
        if (!cancelled) {
          setSearchResults(results);
          registerFileViews(results);
        }
      })
      .catch(() => {
        if (!cancelled) setSearchResults([]);
      });
    return () => {
      cancelled = true;
    };
  }, [zoomId, searchQuery, revision, registerFileViews]);

  const activeFileList = isSearching ? searchResults : largestFiles;

  const fileVirtualizer = useVirtualizer({
    count: activeFileList.length,
    getScrollElement: () => listScrollRef.current,
    estimateSize: () => 42,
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
            <span className={styles.searchTitle}>
              Search results ({formatCount(searchResults.length)})
            </span>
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
              setTab(data.value as "types" | "largest")
            }
          >
            <Tab value="types">File types</Tab>
            <Tab value="largest">Largest files</Tab>
          </TabList>
        )}
      </div>

      {!isSearching && tab === "largest" && highlightExt !== null && (
        <div className={styles.filterBar}>
          <span>Filtered by</span>
          <span className={styles.filterChip}>
            <span
              className={styles.swatch}
              style={{ backgroundColor: getExtColor(highlightExt, isDark) }}
            />
            {formatExtLabel(highlightExt)}
            <Button
              size="small"
              appearance="transparent"
              icon={<Dismiss12Regular />}
              onClick={() => onSelectExt(null)}
              aria-label="Remove filter"
              style={{ minWidth: "16px", padding: 0, height: "16px" }}
            />
          </span>
        </div>
      )}

      {!isSearching && tab === "types" ? (
        <div className={styles.listScroll}>
          {extStats.length === 0 ? (
            <div className={styles.empty}>No files in this folder.</div>
          ) : (
            extStats.map((stat) => {
              const active = highlightExt === stat.ext;
              return (
                <div
                  key={stat.ext || "__none__"}
                  className={mergeClasses(
                    styles.extRow,
                    active && styles.extRowActive
                  )}
                  onClick={() => handleExtClick(stat.ext)}
                  title={`${formatExtLabel(stat.ext)} — ${formatBytes(stat.bytes)} (${formatCount(stat.files)} files)`}
                >
                  <span
                    className={styles.swatch}
                    style={{ backgroundColor: getExtColor(stat.ext, isDark) }}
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
          {activeFileList.length === 0 ? (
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
                          className={mergeClasses(styles.num, styles.sizeStrong)}
                        >
                          {formatBytes(file.size)}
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
