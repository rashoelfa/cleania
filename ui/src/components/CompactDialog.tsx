import { useEffect, useRef, useState } from "react";
import {
  Button,
  Dialog,
  DialogActions,
  DialogBody,
  DialogContent,
  DialogSurface,
  DialogTitle,
  MessageBar,
  MessageBarBody,
  ProgressBar,
  Text,
  makeStyles,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { formatBytes } from "../lib/format";
import type {
  CleanResponse,
  CompactEvent,
  CompactResponse,
  CompactResult,
  WslDisk,
} from "../types";

type Stage = "confirm" | "running" | "done";
type CleanStatus = "idle" | "cleaning" | "done" | "failed";
type DiskStatus = "waiting" | "ready" | "compacting" | "done" | "failed";

interface DiskState {
  distro: string;
  status: DiskStatus;
  percent: number | null;
  result: CompactResult | null;
}

interface LogEntry {
  id: number;
  time: string;
  text: string;
}

const PROGRESS_MILESTONES = [25, 50, 75] as const;

function formatTime(date: Date): string {
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

function initialDiskStates(disks: WslDisk[]): DiskState[] {
  return disks.map((d) => ({
    distro: d.distro,
    status: "waiting",
    percent: null,
    result: null,
  }));
}

const useStyles = makeStyles({
  title: {
    ...typographyStyles.subtitle1,
  },
  content: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  stepLine: {
    ...typographyStyles.body1,
    color: tokens.colorNeutralForeground2,
  },
  diskList: {
    listStyleType: "none",
    ...shorthands.margin(0),
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalMNudge,
    paddingRight: tokens.spacingHorizontalMNudge,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground3,
    ...shorthands.border(
      tokens.strokeWidthThin,
      "solid",
      tokens.colorNeutralStroke2
    ),
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalS,
  },
  diskRow: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
  },
  diskHeader: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
  },
  diskName: {
    ...typographyStyles.body1Strong,
    color: tokens.colorNeutralForeground1,
  },
  diskMeta: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
    whiteSpace: "nowrap",
  },
  diskStateOk: {
    color: tokens.colorStatusSuccessForeground1,
  },
  diskStateErr: {
    color: tokens.colorStatusDangerForeground1,
  },
  errorText: {
    overflowWrap: "anywhere",
    whiteSpace: "normal",
  },
  logBox: {
    height: "180px",
    overflowY: "auto",
    ...typographyStyles.caption1,
    fontFamily: tokens.fontFamilyMonospace,
    lineHeight: tokens.lineHeightBase200,
    color: tokens.colorNeutralForeground2,
    backgroundColor: tokens.colorNeutralBackground3,
    borderRadius: tokens.borderRadiusMedium,
    ...shorthands.border(
      tokens.strokeWidthThin,
      "solid",
      tokens.colorNeutralStroke2
    ),
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalMNudge,
    paddingRight: tokens.spacingHorizontalMNudge,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
    ":focus-visible": {
      outlineWidth: tokens.strokeWidthThick,
      outlineStyle: "solid",
      outlineColor: tokens.colorStrokeFocus2,
      outlineOffset: "1px",
    },
  },
  logLine: {
    whiteSpace: "pre-wrap",
    overflowWrap: "anywhere",
    fontVariantNumeric: "tabular-nums",
  },
  caption: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground3,
  },
  actionBtn: {
    whiteSpace: "nowrap",
    minWidth: "fit-content",
  },
});

export interface CompactDialogProps {
  open: boolean;
  disks: WslDisk[];
  letter: string;
  cleanFirst?: {
    bytes: number;
    run: (
      onProgress: (done: number, total: number) => void
    ) => Promise<CleanResponse & { failed?: number }>;
  };
  onCompact: (
    onEvent: (event: CompactEvent) => void
  ) => Promise<CompactResponse>;
  onClose: () => void;
}

export function CompactDialog({
  open,
  disks,
  letter,
  cleanFirst,
  onCompact,
  onClose,
}: CompactDialogProps) {
  const styles = useStyles();

  const [stage, setStage] = useState<Stage>("confirm");
  const [diskStates, setDiskStates] = useState<DiskState[]>(() =>
    initialDiskStates(disks)
  );
  const [stepText, setStepText] = useState("Shutting down WSL");
  const [shuttingDown, setShuttingDown] = useState(false);
  const [cleanStatus, setCleanStatus] = useState<CleanStatus>("idle");
  const [cleanProgress, setCleanProgress] = useState({ done: 0, total: 0 });
  const [cleanFreed, setCleanFreed] = useState<number | null>(null);
  const [cleanFailed, setCleanFailed] = useState(0);
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [callError, setCallError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const logBoxRef = useRef<HTMLDivElement | null>(null);
  const stickToBottomRef = useRef(true);
  const closeBtnRef = useRef<HTMLButtonElement | null>(null);
  const nextLogIdRef = useRef(1);
  const milestonesRef = useRef<Map<string, Set<number>>>(new Map());
  const copyTimerRef = useRef<number | null>(null);
  const runIdRef = useRef(0);

  const disksRef = useRef(disks);
  disksRef.current = disks;

  // Reset state each time the dialog opens (not when parent updates disks mid-run/done).
  useEffect(() => {
    if (!open) return;
    runIdRef.current += 1;
    setStage("confirm");
    setDiskStates(initialDiskStates(disksRef.current));
    setStepText("Shutting down WSL");
    setShuttingDown(false);
    setCleanStatus("idle");
    setCleanProgress({ done: 0, total: 0 });
    setCleanFreed(null);
    setCleanFailed(0);
    setLogs([]);
    setCallError(null);
    setCopied(false);
    stickToBottomRef.current = true;
    nextLogIdRef.current = 1;
    milestonesRef.current = new Map();
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
  }, [open]);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  useEffect(() => {
    // The button that had focus is gone after each stage change.
    if (stage === "running") logBoxRef.current?.focus();
    if (stage === "done") closeBtnRef.current?.focus();
  }, [stage]);

  useEffect(() => {
    const el = logBoxRef.current;
    if (el && stickToBottomRef.current) {
      el.scrollTop = el.scrollHeight;
    }
  }, [logs]);

  const appendLog = (text: string) => {
    const entry: LogEntry = {
      id: nextLogIdRef.current++,
      time: formatTime(new Date()),
      text,
    };
    setLogs((prev) => [...prev, entry]);
  };

  const handleStart = async () => {
    const runId = runIdRef.current;
    setStage("running");
    setShuttingDown(!cleanFirst);
    setStepText(cleanFirst ? "Cleaning selected items" : "Shutting down WSL");
    setCallError(null);
    setLogs([]);
    setDiskStates(initialDiskStates(disks));
    setCleanStatus(cleanFirst ? "cleaning" : "idle");
    setCleanProgress({ done: 0, total: 0 });
    setCleanFreed(null);
    milestonesRef.current = new Map();
    stickToBottomRef.current = true;

    if (cleanFirst) {
      appendLog("Cleaning selected items");
      try {
        const cleanRes = await cleanFirst.run((done, total) => {
          if (runId !== runIdRef.current) return;
          setCleanProgress({ done, total });
        });
        if (runId !== runIdRef.current) return;
        setCleanFreed(cleanRes.freedBytes);
        setCleanFailed(cleanRes.failed ?? 0);
        setCleanStatus("done");
        setCleanProgress((p) => ({ done: p.total || 1, total: p.total || 1 }));
        appendLog(`Cleaned. Freed ${formatBytes(cleanRes.freedBytes)}`);
        if (cleanRes.failed && cleanRes.failed > 0) {
          appendLog(
            `${cleanRes.failed} ${cleanRes.failed === 1 ? "item" : "items"} could not be cleaned`
          );
        }
        setShuttingDown(true);
        setStepText("Shutting down WSL");
      } catch (err) {
        if (runId !== runIdRef.current) return;
        const msg = String(err);
        setCleanStatus("failed");
        setShuttingDown(false);
        setCallError(msg);
        appendLog(msg);
        setStage("done");
        return;
      }
    }

    const diskBytesByDistro = new Map(disks.map((d) => [d.distro, d.fileBytes]));

    try {
      const res = await onCompact((ev) => {
        if (runId !== runIdRef.current) return;

        if (ev.type === "shuttingDownWsl") {
          setShuttingDown(true);
          if (ev.round > 1) {
            setStepText(
              `Another program restarted WSL. Trying again (attempt ${ev.round} of 3)`
            );
            appendLog(
              `Another program restarted WSL. Trying again (attempt ${ev.round} of 3)`
            );
          } else {
            setStepText("Shutting down WSL");
            appendLog("Shutting down WSL");
          }
          return;
        }

        if (ev.type === "diskLocked") {
          setShuttingDown(false);
          setStepText(`Preparing ${ev.distro}`);
          setDiskStates((prev) =>
            prev.map((d) =>
              d.distro === ev.distro ? { ...d, status: "ready" } : d
            )
          );
          appendLog(`${ev.distro}: disk is ready`);
          return;
        }

        if (ev.type === "diskStarted") {
          setShuttingDown(false);
          setStepText(`Compacting ${ev.distro}`);
          setDiskStates((prev) =>
            prev.map((d) =>
              d.distro === ev.distro
                ? { ...d, status: "compacting", percent: null }
                : d
            )
          );
          const size = diskBytesByDistro.get(ev.distro);
          appendLog(
            size !== undefined
              ? `${ev.distro}: compacting (${formatBytes(size)})`
              : `${ev.distro}: compacting`
          );
          return;
        }

        if (ev.type === "diskProgress") {
          const pct = Math.max(0, Math.min(100, Math.round(ev.percent)));
          setDiskStates((prev) =>
            prev.map((d) =>
              d.distro === ev.distro
                ? { ...d, status: "compacting", percent: pct }
                : d
            )
          );
          let seen = milestonesRef.current.get(ev.distro);
          if (!seen) {
            seen = new Set();
            milestonesRef.current.set(ev.distro, seen);
          }
          for (const milestone of PROGRESS_MILESTONES) {
            if (ev.percent >= milestone && !seen.has(milestone)) {
              seen.add(milestone);
              appendLog(`${ev.distro}: ${milestone}%`);
            }
          }
          return;
        }

        if (ev.type === "diskDone") {
          const r = ev.result;
          // A distro the scan couldn't read has no row yet; its result still counts.
          setDiskStates((prev) => {
            const done: DiskState = {
              distro: r.distro,
              status: r.error ? "failed" : "done",
              percent: 100,
              result: r,
            };
            return prev.some((d) => d.distro === r.distro)
              ? prev.map((d) => (d.distro === r.distro ? done : d))
              : [...prev, done];
          });
          if (r.error) {
            appendLog(`${r.distro}: failed. ${r.error}`);
          } else {
            const freed = Math.max(0, r.beforeBytes - r.afterBytes);
            appendLog(
              `${r.distro}: ${formatBytes(r.beforeBytes)} to ${formatBytes(r.afterBytes)}, freed ${formatBytes(freed)}`
            );
          }
        }
      });

      if (runId !== runIdRef.current) return;
      if (res.results.length === 0) {
        throw "Couldn't read the list of WSL distros from Windows. Nothing was changed.";
      }
      setShuttingDown(false);
      appendLog(
        `Finished. ${formatBytes(res.drive.freeBytes)} free on ${res.drive.letter || letter}`
      );
      setStage("done");
    } catch (err) {
      if (runId !== runIdRef.current) return;
      const msg = String(err);
      setShuttingDown(false);
      setCallError(msg);
      appendLog(msg);
      setStage("done");
    }
  };

  const handleCopyLog = async () => {
    const text = logs.map((l) => `${l.time}  ${l.text}`).join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        setCopied(false);
        copyTimerRef.current = null;
      }, 2000);
    } catch {
      // Clipboard may be unavailable in restricted contexts.
    }
  };

  const failedDisks = diskStates.filter((d) => d.result?.error);
  const doneResults = diskStates
    .map((d) => d.result)
    .filter((r): r is CompactResult => r !== null);
  const succeededCount = doneResults.filter((r) => !r.error).length;
  const totalFreed = doneResults.reduce(
    (sum, r) => (r.error ? sum : sum + Math.max(0, r.beforeBytes - r.afterBytes)),
    0
  );

  let title = cleanFirst ? "Clean and compact?" : "Compact WSL disks?";
  if (stage === "running") {
    title = cleanFirst ? "Cleaning and compacting" : "Compacting WSL disks";
  } else if (stage === "done") {
    if (cleanStatus === "failed") {
      title = "Couldn't clean the selected items";
    } else if (callError || (doneResults.length > 0 && succeededCount === 0)) {
      title = "Couldn't compact WSL disks";
    } else if (failedDisks.length > 0) {
      title = `Compacted ${succeededCount} of ${doneResults.length} disks`;
    } else if (cleanFirst) {
      title = "Cleaned and compacted";
    } else {
      title = `Freed ${formatBytes(totalFreed)}`;
    }
  }

  return (
    <Dialog
      modalType="alert"
      open={open}
      onOpenChange={(_ev, data) => {
        if (!data.open && stage !== "running") onClose();
      }}
    >
      <DialogSurface>
        <DialogBody>
          <DialogTitle className={styles.title}>{title}</DialogTitle>
          <DialogContent className={styles.content}>
            {stage === "confirm" && (
              <>
                {cleanFirst && (
                  <Text className={styles.stepLine}>
                    {cleanFirst.bytes > 0
                      ? `${formatBytes(cleanFirst.bytes)} of selected items will be cleaned first.`
                      : "Selected items will be cleaned first."}
                  </Text>
                )}
                <ul className={styles.diskList}>
                  {disks.map((d) => {
                    const freeable = Math.max(0, d.fileBytes - d.usedBytes);
                    return (
                      <li key={d.distro} className={styles.diskRow}>
                        <div className={styles.diskHeader}>
                          <Text className={styles.diskName}>{d.distro}</Text>
                          <Text className={styles.diskMeta}>
                            {formatBytes(d.fileBytes)} (about{" "}
                            {formatBytes(freeable)} can be freed)
                          </Text>
                        </div>
                      </li>
                    );
                  })}
                </ul>
                <MessageBar intent="warning" layout="multiline">
                  <MessageBarBody>
                    This shuts down WSL. Every WSL terminal, editor session and
                    container closes, so save your work first.
                  </MessageBarBody>
                </MessageBar>
              </>
            )}

            {stage === "running" && (
              <>
                <Text className={styles.stepLine}>{stepText}</Text>
                {cleanFirst && (
                  <ul className={styles.diskList}>
                    <li className={styles.diskRow}>
                      <div className={styles.diskHeader}>
                        <Text className={styles.diskName}>
                          {cleanStatus === "done" ? "Cleaned" : "Cleaning"}
                        </Text>
                        <Text
                          className={
                            cleanStatus === "done"
                              ? `${styles.diskMeta} ${styles.diskStateOk}`
                              : styles.diskMeta
                          }
                        >
                          {cleanStatus === "done" && cleanFreed !== null
                            ? `Freed ${formatBytes(cleanFreed)}`
                            : cleanProgress.total > 0
                              ? `${cleanProgress.done} of ${cleanProgress.total}`
                              : "Starting"}
                        </Text>
                      </div>
                      <ProgressBar
                        value={
                          cleanStatus === "done"
                            ? 1
                            : cleanProgress.total > 0
                              ? cleanProgress.done / cleanProgress.total
                              : 0
                        }
                        color={cleanStatus === "done" ? "success" : "brand"}
                      />
                    </li>
                  </ul>
                )}
                <ul className={styles.diskList}>
                  {diskStates.map((d) => {
                    let stateLabel = "Waiting";
                    let barValue: number | undefined = shuttingDown
                      ? undefined
                      : 0;
                    let barColor: "brand" | "success" | "error" = "brand";
                    let stateClass: string | undefined;

                    if (d.status === "ready") {
                      stateLabel = "Ready";
                      barValue = undefined;
                    } else if (d.status === "compacting") {
                      stateLabel =
                        d.percent === null
                          ? "Compacting"
                          : `Compacting ${d.percent}%`;
                      barValue =
                        d.percent === null ? undefined : d.percent / 100;
                    } else if (d.status === "done" && d.result) {
                      const freed = Math.max(
                        0,
                        d.result.beforeBytes - d.result.afterBytes
                      );
                      stateLabel = `Freed ${formatBytes(freed)}`;
                      barValue = 1;
                      barColor = "success";
                      stateClass = styles.diskStateOk;
                    } else if (d.status === "failed") {
                      stateLabel = "Failed";
                      barValue = 1;
                      barColor = "error";
                      stateClass = styles.diskStateErr;
                    }

                    return (
                      <li key={d.distro} className={styles.diskRow}>
                        <div className={styles.diskHeader}>
                          <Text className={styles.diskName}>{d.distro}</Text>
                          <Text
                            className={
                              stateClass
                                ? `${styles.diskMeta} ${stateClass}`
                                : styles.diskMeta
                            }
                          >
                            {stateLabel}
                          </Text>
                        </div>
                        <ProgressBar value={barValue} color={barColor} />
                      </li>
                    );
                  })}
                </ul>
              </>
            )}

            {stage === "done" && (
              <>
                {cleanFirst && cleanFreed !== null && (
                  <Text className={styles.stepLine}>
                    {!callError &&
                    failedDisks.length === 0 &&
                    succeededCount > 0
                      ? `Cleaning freed ${formatBytes(cleanFreed)}. Compacting returned ${formatBytes(totalFreed)} to ${letter}.`
                      : `Cleaning freed ${formatBytes(cleanFreed)}.`}
                    {cleanFailed > 0 &&
                      ` ${cleanFailed} ${cleanFailed === 1 ? "item" : "items"} could not be cleaned.`}
                  </Text>
                )}
                {callError && (
                  <MessageBar intent="error" layout="multiline">
                    <MessageBarBody className={styles.errorText}>
                      {callError}
                    </MessageBarBody>
                  </MessageBar>
                )}
                {failedDisks.map((d) => (
                  <MessageBar
                    key={d.distro}
                    intent="error"
                    layout="multiline"
                  >
                    <MessageBarBody className={styles.errorText}>
                      <strong>{d.distro}:</strong> {d.result?.error}
                    </MessageBarBody>
                  </MessageBar>
                ))}
              </>
            )}

            {(stage === "running" || stage === "done") && (
              <div
                ref={logBoxRef}
                role="log"
                tabIndex={0}
                aria-label="Compact log"
                className={styles.logBox}
                onScroll={(ev) => {
                  const el = ev.currentTarget;
                  stickToBottomRef.current =
                    el.scrollHeight - el.scrollTop - el.clientHeight <= 8;
                }}
              >
                {logs.map((entry) => (
                  <div key={entry.id} className={styles.logLine}>
                    {entry.time}  {entry.text}
                  </div>
                ))}
              </div>
            )}

            {stage === "running" && (
              <Text className={styles.caption}>
                This can take several minutes. Keep Cleania open.
              </Text>
            )}
          </DialogContent>
          <DialogActions position="end">
            {stage === "confirm" && (
              <>
                <Button
                  appearance="secondary"
                  className={styles.actionBtn}
                  onClick={onClose}
                >
                  Cancel
                </Button>
                <Button
                  appearance="primary"
                  className={styles.actionBtn}
                  onClick={() => void handleStart()}
                >
                  {cleanFirst
                    ? "Clean, shut down WSL and compact"
                    : "Shut down WSL and compact"}
                </Button>
              </>
            )}
            {stage === "running" && (
              <Button appearance="secondary" className={styles.actionBtn} disabled>
                Close
              </Button>
            )}
            {stage === "done" && (
              <>
                <Button
                  appearance="secondary"
                  className={styles.actionBtn}
                  onClick={() => void handleCopyLog()}
                >
                  {copied ? "Copied" : "Copy log"}
                </Button>
                <Button
                  ref={closeBtnRef}
                  appearance="primary"
                  className={styles.actionBtn}
                  onClick={onClose}
                >
                  Close
                </Button>
              </>
            )}
          </DialogActions>
        </DialogBody>
      </DialogSurface>
    </Dialog>
  );
}
