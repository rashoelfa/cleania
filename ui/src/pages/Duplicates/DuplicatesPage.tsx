import { useEffect, useMemo, useState } from "react";
import {
  Button,
  Checkbox,
  Input,
  ProgressBar,
  Tooltip,
  makeStyles,
  tokens,
} from "@fluentui/react-components";
import {
  CheckmarkSquare20Regular,
  Dismiss16Regular,
  FolderOpen16Regular,
  Search20Regular,
  Stop20Regular,
} from "@fluentui/react-icons";
import { SelectionBar } from "../../components/SelectionBar";
import * as ipc from "../../ipc";
import {
  formatBytes,
  formatCount,
  formatFullDate,
  formatRelativeTime,
} from "../../lib/format";
import { useAnalyzer, type ToastNotice } from "../../state/AnalyzerContext";
import type { DupGroup, DupProgress, NodeId } from "../../types";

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
  scopeLabel: {
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    maxWidth: "280px",
  },
  minSizeWrap: {
    display: "flex",
    alignItems: "center",
    gap: "6px",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
  },
  minSizeInput: {
    width: "74px",
  },
  spacer: {
    flex: 1,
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
    justifyContent: "space-between",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  body: {
    flex: 1,
    minHeight: 0,
    overflowY: "auto",
    padding: "12px",
    display: "flex",
    flexDirection: "column",
    gap: "12px",
  },
  emptyState: {
    flex: 1,
    display: "flex",
    flexDirection: "column",
    alignItems: "center",
    justifyContent: "center",
    gap: "10px",
    padding: "32px 24px",
    textAlign: "center",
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
    maxWidth: "420px",
  },
  groupCard: {
    flexShrink: 0,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground1,
    overflow: "hidden",
  },
  groupHeader: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    padding: "6px 12px",
    backgroundColor: tokens.colorNeutralBackground2,
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
    fontSize: tokens.fontSizeBase200,
    fontWeight: tokens.fontWeightSemibold,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
  },
  row: {
    display: "grid",
    gridTemplateColumns: "28px minmax(200px, 1fr) 90px auto",
    alignItems: "center",
    gap: "8px",
    minHeight: "30px",
    padding: "2px 10px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke3}`,
    fontSize: tokens.fontSizeBase200,
    ":last-child": {
      borderBottom: "none",
    },
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  pathText: {
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    color: tokens.colorNeutralForeground1,
  },
  dateCell: {
    textAlign: "right",
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
    whiteSpace: "nowrap",
  },
});

export interface DuplicatesPageProps {
  onGoAnalyze: () => void;
  onToast: (toast: ToastNotice) => void;
}

export function DuplicatesPage({ onGoAnalyze, onToast }: DuplicatesPageProps) {
  const styles = useStyles();
  const {
    scanRoot,
    zoomId,
    zoomPath,
    selectionSummary,
    isNodeChecked,
    toggleSelect,
    selectNodes,
    clearSelection,
    registerFileViews,
    requestDelete,
    lastDeleteReport,
  } = useAnalyzer();

  const [minSizeMb, setMinSizeMb] = useState("1");
  const [searching, setSearching] = useState(false);
  const [progress, setProgress] = useState<DupProgress | null>(null);
  const [groups, setGroups] = useState<DupGroup[] | null>(null);

  // Drop deleted files from groups when a delete completes
  useEffect(() => {
    if (!lastDeleteReport) return;
    const deleted = new Set<NodeId>();
    for (const r of lastDeleteReport.results) {
      if (!r.error) deleted.add(r.id);
    }
    if (deleted.size === 0) return;
    setGroups((prev) => {
      if (!prev) return prev;
      return prev
        .map((g) => ({
          ...g,
          files: g.files.filter((f) => !deleted.has(f.id)),
        }))
        .filter((g) => g.files.length >= 2);
    });
  }, [lastDeleteReport]);

  // Reset results when zoom scope changes
  useEffect(() => {
    setGroups(null);
  }, [zoomId]);

  const totalReclaimable = useMemo(() => {
    if (!groups) return 0;
    return groups.reduce((s, g) => s + g.size * (g.files.length - 1), 0);
  }, [groups]);

  const handleFind = async () => {
    if (zoomId === null || searching) return;
    const mb = Math.max(0, Number(minSizeMb) || 0);
    const minBytes = Math.round(mb * 1024 * 1024);
    setSearching(true);
    setProgress({ doneBytes: 0, totalBytes: 0, groups: 0 });
    try {
      const res = await ipc.analyzeDuplicates(zoomId, minBytes, (p) => {
        setProgress(p);
      });
      res.sort(
        (a, b) => b.size * (b.files.length - 1) - a.size * (a.files.length - 1)
      );
      for (const g of res) {
        registerFileViews(g.files);
      }
      setGroups(res);
    } catch (err) {
      const msg = String(err);
      if (!msg.toLowerCase().includes("cancel")) {
        onToast({
          intent: "error",
          title: "Duplicate search failed",
          body: msg,
        });
      }
    } finally {
      setSearching(false);
      setProgress(null);
    }
  };

  const handleStop = async () => {
    try {
      await ipc.analyzeCancel();
    } catch {
      // ignore
    }
  };

  const handleSelectAllButNewest = () => {
    if (!groups) return;
    const toSelect: { node: DupGroup["files"][number]; path: string }[] = [];
    for (const g of groups) {
      if (g.files.length < 2) continue;
      let newestIdx = 0;
      for (let i = 1; i < g.files.length; i += 1) {
        if (g.files[i].modified > g.files[newestIdx].modified) {
          newestIdx = i;
        }
      }
      for (let i = 0; i < g.files.length; i += 1) {
        if (i !== newestIdx) {
          toSelect.push({ node: g.files[i], path: g.files[i].path });
        }
      }
    }
    selectNodes(toSelect);
  };

  if (!scanRoot || zoomId === null) {
    return (
      <div className={styles.emptyState}>
        <h1 className={styles.emptyTitle}>Find duplicate files</h1>
        <p className={styles.emptyDesc}>
          Run a disk scan in Analyze first. Duplicate search runs within the
          currently zoomed folder.
        </p>
        <Button appearance="primary" onClick={onGoAnalyze}>
          Go to Analyze
        </Button>
      </div>
    );
  }

  return (
    <div className={styles.root}>
      <div className={styles.toolbar}>
        <span className={styles.scopeLabel} title={zoomPath}>
          Scope: <strong>{zoomPath}</strong>
        </span>

        <label className={styles.minSizeWrap}>
          <span>Min size (MB)</span>
          <Input
            size="small"
            type="number"
            min={0}
            step={1}
            className={styles.minSizeInput}
            value={minSizeMb}
            disabled={searching}
            onChange={(_ev, data) => setMinSizeMb(data.value)}
          />
        </label>

        {searching ? (
          <Button
            size="small"
            appearance="secondary"
            icon={<Stop20Regular />}
            onClick={handleStop}
          >
            Stop
          </Button>
        ) : (
          <Button
            size="small"
            appearance="primary"
            icon={<Search20Regular />}
            onClick={handleFind}
          >
            Find duplicates
          </Button>
        )}

        <div className={styles.spacer} />

        {groups && groups.length > 0 && (
          <>
            <Button
              size="small"
              appearance="secondary"
              icon={<CheckmarkSquare20Regular />}
              onClick={handleSelectAllButNewest}
            >
              Select all but newest in each group
            </Button>
            <Button
              size="small"
              appearance="subtle"
              icon={<Dismiss16Regular />}
              onClick={clearSelection}
              disabled={selectionSummary.count === 0}
            >
              Clear
            </Button>
          </>
        )}
      </div>

      {searching && progress && (
        <div className={styles.progressStrip} role="status" aria-live="polite">
          <ProgressBar
            value={
              progress.totalBytes > 0
                ? Math.min(1, progress.doneBytes / progress.totalBytes)
                : undefined
            }
          />
          <div className={styles.progressMeta}>
            <span>
              Checked {formatBytes(progress.doneBytes)}
              {progress.totalBytes > 0
                ? ` of ${formatBytes(progress.totalBytes)}`
                : ""}
            </span>
            <span>{formatCount(progress.groups)} groups found</span>
          </div>
        </div>
      )}

      {groups === null && !searching ? (
        <div className={styles.emptyState}>
          <h2 className={styles.emptyTitle}>Ready to search {zoomPath}</h2>
          <p className={styles.emptyDesc}>
            Files with identical size and content hash will be grouped by
            reclaimable space.
          </p>
        </div>
      ) : groups && groups.length === 0 ? (
        <div className={styles.emptyState}>
          <h2 className={styles.emptyTitle}>No duplicates found</h2>
          <p className={styles.emptyDesc}>
            No duplicate files at or above {minSizeMb || "0"} MB were found in{" "}
            {zoomPath}.
          </p>
        </div>
      ) : (
        <div className={styles.body}>
          {groups && groups.length > 0 && (
            <div
              style={{
                fontSize: tokens.fontSizeBase200,
                color: tokens.colorNeutralForeground2,
                fontVariantNumeric: "tabular-nums",
              }}
            >
              {formatCount(groups.length)} duplicate{" "}
              {groups.length === 1 ? "group" : "groups"} ·{" "}
              <strong>{formatBytes(totalReclaimable)}</strong> reclaimable
            </div>
          )}

          {groups?.map((group) => {
            const reclaimable = group.size * (group.files.length - 1);
            return (
              <section key={group.hash} className={styles.groupCard}>
                <div className={styles.groupHeader}>
                  <span>
                    {formatCount(group.files.length)} copies ·{" "}
                    {formatBytes(group.size)} each · {formatBytes(reclaimable)}{" "}
                    reclaimable
                  </span>
                </div>
                {group.files.map((file) => {
                  const { checked, inherited } = isNodeChecked(file.id);
                  return (
                    <div key={file.id} className={styles.row}>
                      <Checkbox
                        size="medium"
                        checked={checked}
                        disabled={inherited}
                        aria-label={`Select ${file.path}`}
                        onChange={() => toggleSelect(file, file.path)}
                      />
                      <span className={styles.pathText} title={file.path}>
                        {file.path}
                      </span>
                      <span className={styles.dateCell}>
                        <Tooltip
                          content={formatFullDate(file.modified)}
                          relationship="label"
                        >
                          <span>{formatRelativeTime(file.modified)}</span>
                        </Tooltip>
                      </span>
                      <Button
                        size="small"
                        appearance="subtle"
                        icon={<FolderOpen16Regular />}
                        onClick={() => void ipc.reveal(file.path)}
                      >
                        Show in Explorer
                      </Button>
                    </div>
                  );
                })}
              </section>
            );
          })}
        </div>
      )}

      <SelectionBar
        count={selectionSummary.count}
        totalBytes={selectionSummary.totalBytes}
        onRecycle={() => void requestDelete(selectionSummary.ids, false)}
        onDeletePermanent={() => void requestDelete(selectionSummary.ids, true)}
        onClear={clearSelection}
      />
    </div>
  );
}
