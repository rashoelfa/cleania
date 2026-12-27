import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import {
  Button,
  Checkbox,
  InteractionTag,
  InteractionTagPrimary,
  InteractionTagSecondary,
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
  const [searchError, setSearchError] = useState<string | null>(null);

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
