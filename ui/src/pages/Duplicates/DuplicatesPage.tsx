import { useEffect, useMemo, useState } from "react";
import {
  Button,
  Card,
  Checkbox,
  Field,
  ProgressBar,
  SpinButton,
  Text,
  Toolbar,
  ToolbarButton,
  ToolbarDivider,
  Tooltip,
  makeStyles,
  shorthands,
  tokens,
  typographyStyles,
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
  scopeLabel: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    maxWidth: "260px",
  },
  minSizeField: {
    display: "inline-flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
  },
  minSizeInput: {
    width: "84px",
  },
  spacer: {
    flex: 1,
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
    justifyContent: "space-between",
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  body: {
    flex: 1,
    minHeight: 0,
    overflowY: "auto",
    paddingTop: tokens.spacingVerticalL,
    paddingBottom: tokens.spacingVerticalXXL,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  summaryLine: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  emptyState: {
    flex: 1,
    display: "flex",
    flexDirection: "column",
    alignItems: "center",
    justifyContent: "center",
    rowGap: tokens.spacingVerticalMNudge,
    paddingTop: tokens.spacingVerticalXXXL,
    paddingBottom: tokens.spacingVerticalXXXL,
    paddingLeft: tokens.spacingHorizontalXXL,
    paddingRight: tokens.spacingHorizontalXXL,
    textAlign: "center",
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
    maxWidth: "420px",
  },
  groupCard: {
    flexShrink: 0,
    ...shorthands.padding(0),
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    overflow: "hidden",
    rowGap: 0,
  },
  groupHeader: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    backgroundColor: tokens.colorNeutralBackground2,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
  },
  groupTitle: {
    ...typographyStyles.body1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
  },
  groupMeta: {
    ...typographyStyles.caption1,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
  },
  row: {
    display: "grid",
    gridTemplateColumns: "32px minmax(200px, 1fr) 96px auto",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    minHeight: "36px",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    ...typographyStyles.caption1,
    ":last-child": {
      borderBottomStyle: "none",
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

  const [minSizeMb, setMinSizeMb] = useState<number>(1);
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
    const mb = Math.max(0, Number.isFinite(minSizeMb) ? minSizeMb : 0);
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
      <Toolbar
        size="small"
        className={styles.toolbar}
        aria-label="Duplicates actions"
      >
        <Text className={styles.scopeLabel} title={zoomPath}>
          Scope: <strong>{zoomPath}</strong>
        </Text>

        <ToolbarDivider />

        <Field
          orientation="horizontal"
          label="Min size (MB)"
          size="small"
          className={styles.minSizeField}
        >
          <SpinButton
            size="small"
            min={0}
            step={1}
            className={styles.minSizeInput}
            value={minSizeMb}
            disabled={searching}
            onChange={(_ev, data) => {
              if (data.value !== undefined && data.value !== null) {
                setMinSizeMb(Math.max(0, data.value));
              } else if (data.displayValue !== undefined) {
                const parsed = Number(data.displayValue);
                if (Number.isFinite(parsed) && parsed >= 0) {
                  setMinSizeMb(parsed);
                }
              }
            }}
          />
        </Field>

        {searching ? (
          <ToolbarButton
            appearance="subtle"
            icon={<Stop20Regular />}
            onClick={handleStop}
          >
            Stop
          </ToolbarButton>
        ) : (
          <ToolbarButton
            appearance="primary"
            icon={<Search20Regular />}
            onClick={handleFind}
          >
            Find duplicates
          </ToolbarButton>
        )}

        <div className={styles.spacer} />

        {groups && groups.length > 0 && (
          <>
            <ToolbarButton
              appearance="subtle"
              icon={<CheckmarkSquare20Regular />}
              onClick={handleSelectAllButNewest}
            >
              Select all but newest in each group
            </ToolbarButton>
            <ToolbarButton
              appearance="subtle"
              icon={<Dismiss16Regular />}
              onClick={clearSelection}
              disabled={selectionSummary.count === 0}
            >
              Clear
            </ToolbarButton>
          </>
        )}
      </Toolbar>

      {searching && progress && (
        <div className={styles.progressStrip} role="status" aria-live="polite">
          <Field
            validationState="none"
            hint={
              <div className={styles.progressMeta}>
                <span>
                  Checked {formatBytes(progress.doneBytes)}
                  {progress.totalBytes > 0
                    ? ` of ${formatBytes(progress.totalBytes)}`
                    : ""}
                </span>
                <span>{formatCount(progress.groups)} groups found</span>
              </div>
            }
          >
            <ProgressBar
              value={
                progress.totalBytes > 0
                  ? Math.min(1, progress.doneBytes / progress.totalBytes)
                  : undefined
              }
            />
          </Field>
        </div>
      )}

      {groups === null && !searching ? (
        <div className={styles.emptyState}>
          <h2 className={styles.emptyTitle}>Ready to search {zoomPath}</h2>
          <p className={styles.emptyDesc}>
            Files with identical size and content hash will be grouped by
            reclaimable space.
          </p>
          <Button
            appearance="primary"
            icon={<Search20Regular />}
            onClick={handleFind}
          >
            Find duplicates
          </Button>
        </div>
      ) : groups && groups.length === 0 ? (
        <div className={styles.emptyState}>
          <h2 className={styles.emptyTitle}>No duplicates found</h2>
          <p className={styles.emptyDesc}>
            No duplicate files at or above {minSizeMb} MB were found in{" "}
            {zoomPath}.
          </p>
        </div>
      ) : (
        <div className={styles.body}>
          {groups && groups.length > 0 && (
            <Text className={styles.summaryLine}>
              {formatCount(groups.length)} duplicate{" "}
              {groups.length === 1 ? "group" : "groups"} ·{" "}
              <strong>{formatBytes(totalReclaimable)}</strong> reclaimable
            </Text>
          )}

          {groups?.map((group) => {
            const reclaimable = group.size * (group.files.length - 1);
            return (
              <Card
                key={group.hash}
                appearance="outline"
                className={styles.groupCard}
              >
                <div className={styles.groupHeader}>
                  <Text className={styles.groupTitle}>
                    {formatCount(group.files.length)} copies ·{" "}
                    {formatBytes(group.size)} each
                  </Text>
                  <Text className={styles.groupMeta}>
                    {formatBytes(reclaimable)} reclaimable
                  </Text>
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
              </Card>
            );
          })}
        </div>
      )}

      <SelectionBar
        count={selectionSummary.count}
        totalBytes={selectionSummary.totalBytes}
        onRecycle={() => void requestDelete(selectionSummary.ids, false)}
        onDeletePermanent={() =>
          void requestDelete(selectionSummary.ids, true)
        }
        onClear={clearSelection}
      />
    </div>
  );
}
