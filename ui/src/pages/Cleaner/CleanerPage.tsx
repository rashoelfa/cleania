import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  Card,
  Checkbox,
  Field,
  InteractionTag,
  InteractionTagPrimary,
  InteractionTagSecondary,
  Link,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  ProgressBar,
  Spinner,
  Switch,
  TagGroup,
  Text,
  Tooltip,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import {
  Add16Regular,
  ArrowClockwise16Regular,
  Dismiss12Regular,
} from "@fluentui/react-icons";
import * as ipc from "../../ipc";
import { formatBytes, shortPathLabel } from "../../lib/format";
import type {
  CleanResult,
  Group,
  Item,
  ScanReport,
  Settings,
} from "../../types";

const COLLAPSE_LIMIT = 6;

type Phase = "idle" | "scanning" | "cleaning" | "compacting";

interface ItemProgress {
  status: "cleaning" | "done";
  result?: CleanResult;
}

interface StatusMessage {
  text: string;
  kind: "ok" | "err" | "plain";
}

const useStyles = makeStyles({
  root: {
    display: "flex",
    flexDirection: "column",
    height: "100%",
    minHeight: 0,
    minWidth: 0,
  },
  scrollArea: {
    flex: 1,
    minHeight: 0,
    overflowY: "auto",
    paddingTop: tokens.spacingVerticalL,
    paddingBottom: tokens.spacingVerticalXXL,
    paddingLeft: tokens.spacingHorizontalXL,
    paddingRight: tokens.spacingHorizontalXL,
  },
  inner: {
    maxWidth: "820px",
    marginLeft: "auto",
    marginRight: "auto",
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  meterCard: {
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalMNudge,
  },
  heroRow: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
  },
  heroReading: {
    display: "flex",
    alignItems: "baseline",
    columnGap: tokens.spacingHorizontalS,
  },
  freeValue: {
    ...typographyStyles.title2,
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
  },
  freeLabel: {
    ...typographyStyles.body1,
    color: tokens.colorNeutralForeground2,
  },
  meterBar: {
    height: "10px",
    width: "100%",
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground6,
    overflow: "hidden",
    display: "flex",
  },
  segUsed: {
    height: "100%",
    backgroundColor: tokens.colorNeutralForeground3,
    transitionProperty: "width",
    transitionDuration: tokens.durationNormal,
    transitionTimingFunction: tokens.curveEasyEase,
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
  },
  segSelected: {
    height: "100%",
    backgroundColor: tokens.colorBrandBackground,
    transitionProperty: "width",
    transitionDuration: tokens.durationFast,
    transitionTimingFunction: tokens.curveDecelerateMid,
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
  },
  legend: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalL,
    rowGap: tokens.spacingVerticalXS,
    flexWrap: "wrap",
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  legendItem: {
    display: "inline-flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
  },
  swatch: {
    width: "10px",
    height: "10px",
    borderRadius: tokens.borderRadiusSmall,
  },
  swatchUsed: {
    backgroundColor: tokens.colorNeutralForeground3,
  },
  swatchSelected: {
    backgroundColor: tokens.colorBrandBackground,
  },
  swatchFree: {
    backgroundColor: tokens.colorNeutralBackground6,
  },
  optionsCard: {
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalM,
  },
  switchRow: {
    display: "flex",
    alignItems: "center",
    flexWrap: "wrap",
    columnGap: tokens.spacingHorizontalL,
    rowGap: tokens.spacingVerticalXS,
  },
  foldersRow: {
    display: "flex",
    alignItems: "center",
    flexWrap: "wrap",
    columnGap: tokens.spacingHorizontalS,
    rowGap: tokens.spacingVerticalXS,
  },
  tagGroup: {
    flexWrap: "wrap",
    rowGap: tokens.spacingVerticalXS,
  },
  scanStatus: {
    paddingTop: tokens.spacingVerticalXXL,
    paddingBottom: tokens.spacingVerticalXXL,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    textAlign: "center",
    color: tokens.colorNeutralForeground2,
    ...typographyStyles.body1,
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
    columnGap: tokens.spacingHorizontalMNudge,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalM,
    backgroundColor: tokens.colorNeutralBackground2,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
  },
  groupHeaderLeft: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    flexWrap: "wrap",
  },
  groupTitle: {
    ...typographyStyles.subtitle2,
    color: tokens.colorNeutralForeground1,
    ...shorthands.margin(0),
  },
  groupHeaderRight: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
  },
  groupSize: {
    ...typographyStyles.caption1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
  },
  itemRow: {
    display: "flex",
    alignItems: "flex-start",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    ":last-child": {
      borderBottomStyle: "none",
    },
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  itemDisabled: {
    opacity: 0.65,
  },
  itemMain: {
    display: "flex",
    alignItems: "flex-start",
    columnGap: tokens.spacingHorizontalS,
    minWidth: 0,
    flex: 1,
  },
  itemText: {
    display: "flex",
    flexDirection: "column",
    minWidth: 0,
    rowGap: tokens.spacingVerticalXXS,
    paddingTop: tokens.spacingVerticalXXS,
  },
  itemTitle: {
    ...typographyStyles.body1Strong,
    color: tokens.colorNeutralForeground1,
  },
  itemLocation: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  itemNote: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
  },
  itemSide: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    flexShrink: 0,
    paddingTop: tokens.spacingVerticalXXS,
  },
  itemSizeCol: {
    display: "flex",
    flexDirection: "column",
    alignItems: "flex-end",
    rowGap: tokens.spacingVerticalXXS,
  },
  itemSize: {
    ...typographyStyles.caption1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
    display: "inline-flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    whiteSpace: "nowrap",
  },
  statusOk: {
    color: tokens.colorStatusSuccessForeground1,
  },
  statusErr: {
    color: tokens.colorStatusDangerForeground1,
    maxWidth: "240px",
    whiteSpace: "normal",
    textAlign: "right",
  },
  itemSkipped: {
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
  },
  showMoreRow: {
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalSNudge,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke3,
  },
  footer: {
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalXL,
    paddingRight: tokens.spacingHorizontalXL,
    flexShrink: 0,
  },
  footerInner: {
    maxWidth: "820px",
    marginLeft: "auto",
    marginRight: "auto",
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalS,
  },
  footerNotes: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalSNudge,
  },
  wslNote: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  footerActions: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
  },
  footerLeft: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
  },
});

function buildScanSentence(
  settings: Settings,
  report: ScanReport | null
): string {
  const parts = ["Windows"];
  const distros = new Set<string>();
  if (report?.wslDisks) {
    for (const d of report.wslDisks) {
      if (d.distro) distros.add(d.distro);
    }
  }
  if (distros.size === 0) {
    for (const entry of [...settings.devRoots, ...settings.paths]) {
      const m = /^wsl:([^:]+):/.exec(entry);
      if (m) distros.add(m[1]);
    }
  }
  if (distros.size > 0) {
    for (const d of distros) parts.push(d);
  } else {
    parts.push("WSL");
  }
  if (settings.devRoots.length > 0) parts.push("your project folders");
  if (settings.devCaches) parts.push("package caches");
  if (settings.docker) parts.push("Docker");
  if (settings.paths.length > 0) parts.push("your selections");

  if (parts.length === 1) return `Checking ${parts[0]}`;
  return `Checking ${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
}

export interface CleanerPageProps {
  onAdminChanged: () => void;
  /** Changes whenever Analyze starts a scan; the cleaner rescans alongside it. */
  scanToken: number;
}

export function CleanerPage({ onAdminChanged, scanToken }: CleanerPageProps) {
  const styles = useStyles();

  const [settings, setSettings] = useState<Settings>({
    devRoots: [],
    paths: [],
    devCaches: true,
    docker: false,
  });
  const [report, setReport] = useState<ScanReport | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(
    () => new Set()
  );
  const [phase, setPhase] = useState<Phase>("idle");
  const [itemState, setItemState] = useState<Map<string, ItemProgress>>(
    () => new Map()
  );
  const [compactConfirm, setCompactConfirm] = useState(false);
  const [statusMessage, setStatusMessage] = useState<StatusMessage | null>(
    null
  );
  const [pickError, setPickError] = useState<string | null>(null);
  const [displayedFree, setDisplayedFree] = useState<number | null>(null);

  const pickTimerRef = useRef<number | null>(null);
  const animRef = useRef<number | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const initializedRef = useRef(false);
  // The mount scan covers the token present at mount; only later tokens trigger rescans.
  const lastScanTokenRef = useRef(scanToken);
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const phaseRef = useRef<Phase>("idle");
  phaseRef.current = phase;

  const showPickError = useCallback((reason: string) => {
    setPickError(reason);
    if (pickTimerRef.current !== null)
      window.clearTimeout(pickTimerRef.current);
    pickTimerRef.current = window.setTimeout(() => {
      setPickError(null);
    }, 6000);
  }, []);

  const animateFreeNumber = useCallback((from: number | null, to: number) => {
    if (animRef.current !== null) {
      cancelAnimationFrame(animRef.current);
      animRef.current = null;
    }
    const reduced =
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (reduced || from === null || from === to) {
      setDisplayedFree(to);
      return;
    }
    const duration = 600;
    const start = performance.now();
    const step = (now: number) => {
      const t = Math.min(1, (now - start) / duration);
      const eased = 1 - Math.pow(1 - t, 3);
      setDisplayedFree(from + (to - from) * eased);
      if (t < 1) {
        animRef.current = requestAnimationFrame(step);
      } else {
        animRef.current = null;
        setDisplayedFree(to);
      }
    };
    animRef.current = requestAnimationFrame(step);
  }, []);

  useEffect(() => {
    return () => {
      if (pickTimerRef.current !== null)
        window.clearTimeout(pickTimerRef.current);
      if (animRef.current !== null) cancelAnimationFrame(animRef.current);
    };
  }, []);

  const runScan = useCallback(async (opts: Settings) => {
    setPhase("scanning");
    setCompactConfirm(false);
    setStatusMessage(null);
    setItemState(new Map());
    try {
      const rep = await ipc.cleanerScan({
        devRoots: [...opts.devRoots],
        paths: [...opts.paths],
        devCaches: opts.devCaches,
        docker: opts.docker,
      });
      setReport(rep);
      setDisplayedFree(rep.drive.freeBytes);
      const nextSelected = new Set<string>();
      for (const g of rep.groups) {
        for (const it of g.items) {
          if (it.selected && (!it.needsAdmin || rep.admin)) {
            nextSelected.add(it.id);
          }
        }
      }
      setSelectedIds(nextSelected);
    } catch (err) {
      setStatusMessage({
        text: String(err) || "Something went wrong. Try scanning again.",
        kind: "err",
      });
    } finally {
      setPhase("idle");
    }
  }, []);

  const saveAndScan = useCallback(
    async (next: Settings) => {
      setSettings(next);
      try {
        await ipc.cleanerSaveSettings(next);
      } catch {
        // ignore save error; still scan
      }
      // Option changes refresh existing results; before the first manual scan they only save.
      if (report) await runScan(next);
    },
    [runScan, report]
  );

  // Load settings on first mount. Opening the tab never scans; only the Scan button or an
  // Analyze scan (scanToken > 0 when Analyze mounted this page) does.
  useEffect(() => {
    if (initializedRef.current) return;
    initializedRef.current = true;
    (async () => {
      try {
        const s = await ipc.cleanerSettings();
        setSettings(s);
        if (lastScanTokenRef.current > 0) await runScan(s);
      } catch (err) {
        setStatusMessage({
          text: String(err),
          kind: "err",
        });
      }
    })();
  }, [runScan]);

  useEffect(() => {
    if (scanToken === lastScanTokenRef.current) return;
    lastScanTokenRef.current = scanToken;
    // Never interrupt a clean or compact; a scan already running covers this request.
    if (phaseRef.current !== "idle") return;
    void runScan(settingsRef.current);
  }, [scanToken, runScan]);

  const isSelectable = useCallback(
    (item: Item): boolean => {
      if (!report) return false;
      return !item.needsAdmin || report.admin;
    },
    [report]
  );

  const selectedBytes = useMemo(() => {
    if (!report) return 0;
    let total = 0;
    for (const g of report.groups) {
      for (const it of g.items) {
        if (isSelectable(it) && selectedIds.has(it.id)) {
          total += it.bytes;
        }
      }
    }
    return total;
  }, [report, selectedIds, isSelectable]);

  const handleAddDevRoot = async () => {
    if (phase !== "idle") return;
    const raw = await ipc.pickFolder();
    if (!raw) return;
    try {
      const normalized = await ipc.validateTarget(raw, true);
      if (settings.devRoots.includes(normalized)) return;
      await saveAndScan({
        ...settings,
        devRoots: [...settings.devRoots, normalized],
      });
    } catch (err) {
      showPickError(String(err));
    }
  };

  const handleAddCustom = async (kind: "folder" | "file") => {
    if (phase !== "idle") return;
    const raw =
      kind === "folder" ? await ipc.pickFolder() : await ipc.pickFile();
    if (!raw) return;
    try {
      const normalized = await ipc.validateTarget(raw, false);
      if (settings.paths.includes(normalized)) return;
      await saveAndScan({
        ...settings,
        paths: [...settings.paths, normalized],
      });
    } catch (err) {
      showPickError(String(err));
    }
  };

  const handleClean = async () => {
    if (phase !== "idle" || !report) return;
    const ids: string[] = [];
    for (const g of report.groups) {
      for (const it of g.items) {
        if (isSelectable(it) && selectedIds.has(it.id)) {
          ids.push(it.id);
        }
      }
    }
    if (ids.length === 0) return;

    const prevFree = report.drive.freeBytes;
    setPhase("cleaning");
    setCompactConfirm(false);
    setStatusMessage(null);
    const localStates = new Map<string, ItemProgress>();
    setItemState(new Map());

    try {
      const res = await ipc.cleanerClean(ids, (ev) => {
        if (ev.type === "itemStarted") {
          localStates.set(ev.id, { status: "cleaning" });
        } else if (ev.type === "itemDone") {
          localStates.set(ev.result.id, { status: "done", result: ev.result });
        }
        setItemState(new Map(localStates));
      });

      setReport((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          drive: res.drive,
          groups: prev.groups.map((g) => ({
            ...g,
            items: g.items.map((it) => {
              const st = localStates.get(it.id);
              if (st?.status === "done" && st.result && !st.result.error) {
                return {
                  ...it,
                  bytes: Math.max(0, it.bytes - st.result.freedBytes),
                };
              }
              return it;
            }),
          })),
        };
      });

      setSelectedIds((prev) => {
        const next = new Set(prev);
        for (const [id, st] of localStates.entries()) {
          if (st.status === "done" && st.result && !st.result.error) {
            next.delete(id);
          }
        }
        return next;
      });

      setStatusMessage({
        text: `Freed ${formatBytes(res.freedBytes)}.`,
        kind: "ok",
      });
      scrollRef.current?.scrollTo({ top: 0, behavior: "smooth" });
      animateFreeNumber(prevFree, res.drive.freeBytes);
    } catch (err) {
      setStatusMessage({ text: String(err), kind: "err" });
    } finally {
      setPhase("idle");
    }
  };

  const handleCompact = async () => {
    if (phase !== "idle" || !report) return;
    if (!compactConfirm) {
      setCompactConfirm(true);
      return;
    }

    const prevFree = report.drive.freeBytes;
    setCompactConfirm(false);
    setPhase("compacting");
    setStatusMessage(null);
    try {
      const res = await ipc.cleanerCompact();
      const errors: string[] = [];
      const okParts: string[] = [];

      for (const r of res.results) {
        if (r.error) {
          errors.push(`${r.distro}: ${r.error}`);
        } else {
          const saved = Math.max(0, r.beforeBytes - r.afterBytes);
          okParts.push(
            `Compacted ${r.distro} from ${formatBytes(r.beforeBytes)} to ${formatBytes(r.afterBytes)}, freeing ${formatBytes(saved)}.`
          );
        }
      }

      setReport((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          drive: res.drive,
          wslDisks: prev.wslDisks.map((d) => {
            const match = res.results.find(
              (r) => !r.error && r.distro === d.distro
            );
            return match ? { ...d, fileBytes: match.afterBytes } : d;
          }),
        };
      });

      if (errors.length > 0) {
        setStatusMessage({
          text: `Compact failed: ${errors.join("; ")}`,
          kind: "err",
        });
      } else if (okParts.length > 0) {
        setStatusMessage({ text: okParts.join(" "), kind: "ok" });
      }
      scrollRef.current?.scrollTo({ top: 0, behavior: "smooth" });
      animateFreeNumber(prevFree, res.drive.freeBytes);
    } catch (err) {
      setStatusMessage({ text: String(err), kind: "err" });
    } finally {
      setPhase("idle");
    }
  };

  const handleRelaunchAdmin = async () => {
    if (phase !== "idle") return;
    try {
      await ipc.relaunchAdmin();
      onAdminChanged();
      await runScan(settings);
    } catch (err) {
      setStatusMessage({ text: String(err), kind: "err" });
    }
  };

  const busy = phase !== "idle";
  const letter = report?.drive.letter ?? "C:";
  const totalBytes = Math.max(1, report?.drive.totalBytes ?? 1);
  const freeBytes = Math.min(
    totalBytes,
    Math.max(0, report?.drive.freeBytes ?? 0)
  );
  const usedTotal = Math.max(0, totalBytes - freeBytes);
  const selectedClamped = Math.min(usedTotal, selectedBytes);
  const usedRemaining = Math.max(0, usedTotal - selectedClamped);

  // Prepare display groups (always include "Your selections" before vmdisks or at end)
  const displayGroups = useMemo<Group[]>(() => {
    if (!report) return [];
    const out: Group[] = [];
    const hasCustom = report.groups.some((g) => g.id === "custom");
    let customInserted = hasCustom;
    for (const g of report.groups) {
      if (!customInserted && g.id === "vmdisks") {
        out.push({ id: "custom", title: "Your selections", items: [] });
        customInserted = true;
      }
      out.push(g);
    }
    if (!customInserted) {
      out.push({ id: "custom", title: "Your selections", items: [] });
    }
    return out;
  }, [report]);

  // WSL compact availability
  const disks = report?.wslDisks ?? [];
  let compactAllowed = false;
  let compactReason = "";
  if (report && disks.length > 0) {
    if (report.launchedFromWsl) {
      compactReason =
        "Open this app from Windows, not from a WSL terminal, to compact.";
    } else if (!report.admin) {
      compactReason = "Restart as administrator to compact the WSL disk.";
    } else {
      compactAllowed = true;
    }
  }

  return (
    <div className={styles.root}>
      <div ref={scrollRef} className={styles.scrollArea}>
        <div className={styles.inner}>
          {/* Drive meter card */}
          <Card appearance="outline" className={styles.meterCard}>
            <div className={styles.heroRow}>
              <div className={styles.heroReading} aria-live="polite">
                {phase === "scanning" ? (
                  <Text className={styles.freeValue}>Measuring {letter}</Text>
                ) : !report ? (
                  <Text className={styles.freeValue}>Not scanned yet</Text>
                ) : (
                  <>
                    <Text className={styles.freeValue}>
                      {formatBytes(displayedFree ?? freeBytes)}
                    </Text>
                    <Text className={styles.freeLabel}>free on {letter}</Text>
                  </>
                )}
              </div>
              <Button
                size="small"
                appearance={report ? "secondary" : "primary"}
                icon={<ArrowClockwise16Regular />}
                disabled={busy}
                onClick={() => void runScan(settings)}
              >
                {report ? "Scan again" : "Scan"}
              </Button>
            </div>

            {phase === "scanning" ? (
              <ProgressBar />
            ) : (
              <div
                className={styles.meterBar}
                role="img"
                aria-label={`Drive ${letter} capacity: ${formatBytes(freeBytes)} free, ${formatBytes(selectedClamped)} selected to free, ${formatBytes(usedRemaining)} used.`}
              >
                <div
                  className={styles.segUsed}
                  style={{
                    width: `${((usedRemaining / totalBytes) * 100).toFixed(3)}%`,
                  }}
                />
                <div
                  className={styles.segSelected}
                  style={{
                    width: `${((selectedClamped / totalBytes) * 100).toFixed(3)}%`,
                  }}
                />
              </div>
            )}

            {report && phase !== "scanning" && (
              <div className={styles.legend}>
                <span className={styles.legendItem}>
                  <span
                    className={mergeClasses(styles.swatch, styles.swatchUsed)}
                  />
                  Used <strong>{formatBytes(usedRemaining)}</strong>
                </span>
                <span className={styles.legendItem}>
                  <span
                    className={mergeClasses(
                      styles.swatch,
                      styles.swatchSelected
                    )}
                  />
                  Selected <strong>{formatBytes(selectedClamped)}</strong>
                </span>
                <span className={styles.legendItem}>
                  <span
                    className={mergeClasses(styles.swatch, styles.swatchFree)}
                  />
                  Free <strong>{formatBytes(freeBytes)}</strong>
                </span>
              </div>
            )}
          </Card>

          {/* Options card */}
          <Card appearance="outline" className={styles.optionsCard}>
            <Field label="Also scan">
              <div className={styles.switchRow}>
                <Switch
                  label="Package caches"
                  checked={settings.devCaches}
                  disabled={busy}
                  onChange={(_ev, data) =>
                    void saveAndScan({
                      ...settings,
                      devCaches: data.checked,
                    })
                  }
                />
                <Switch
                  label="Docker"
                  checked={settings.docker}
                  disabled={busy}
                  onChange={(_ev, data) =>
                    void saveAndScan({
                      ...settings,
                      docker: data.checked,
                    })
                  }
                />
              </div>
            </Field>

            <Field label="Project folders">
              <div className={styles.foldersRow}>
                {settings.devRoots.length > 0 && (
                  <TagGroup
                    className={styles.tagGroup}
                    aria-label="Project folders"
                    onDismiss={(_ev, data) => {
                      if (busy) return;
                      void saveAndScan({
                        ...settings,
                        devRoots: settings.devRoots.filter(
                          (r) => r !== data.value
                        ),
                      });
                    }}
                  >
                    {settings.devRoots.map((root) => (
                      <InteractionTag key={root} value={root} size="small">
                        <InteractionTagPrimary hasSecondaryAction title={root}>
                          {shortPathLabel(root)}
                        </InteractionTagPrimary>
                        <InteractionTagSecondary
                          disabled={busy}
                          aria-label={`Remove ${root}`}
                        />
                      </InteractionTag>
                    ))}
                  </TagGroup>
                )}
                <Button
                  size="small"
                  appearance="subtle"
                  icon={<Add16Regular />}
                  disabled={busy}
                  onClick={() => void handleAddDevRoot()}
                >
                  Add project folder
                </Button>
              </div>
            </Field>

            {pickError && (
              <MessageBar intent="error">
                <MessageBarBody>{pickError}</MessageBarBody>
              </MessageBar>
            )}
          </Card>

          {/* Groups sheet */}
          {phase !== "scanning" && !report ? (
            <div className={styles.scanStatus}>
              Click Scan to find junk files you can clean.
            </div>
          ) : phase === "scanning" || !report ? (
            <div className={styles.scanStatus}>
              {buildScanSentence(settings, report)}
            </div>
          ) : (
            <>
              {displayGroups.map((group) => {
                const isCustom = group.id === "custom";
                const selectable = group.items.filter(isSelectable);
                const checkedCount = selectable.filter((it) =>
                  selectedIds.has(it.id)
                ).length;
                const groupChecked: boolean | "mixed" =
                  selectable.length === 0 || checkedCount === 0
                    ? false
                    : checkedCount === selectable.length
                      ? true
                      : "mixed";
                const groupTotal = group.items.reduce(
                  (s, it) => s + it.bytes,
                  0
                );
                const expanded = expandedGroups.has(group.id);
                const shouldCollapse =
                  group.items.length > COLLAPSE_LIMIT && !expanded;
                const visibleItems = shouldCollapse
                  ? group.items.slice(0, COLLAPSE_LIMIT)
                  : group.items;

                return (
                  <Card
                    key={group.id}
                    appearance="outline"
                    className={styles.groupCard}
                  >
                    <div className={styles.groupHeader}>
                      <div className={styles.groupHeaderLeft}>
                        <h2 className={styles.groupTitle}>{group.title}</h2>
                        {isCustom && (
                          <>
                            <Button
                              size="small"
                              appearance="subtle"
                              icon={<Add16Regular />}
                              disabled={busy}
                              onClick={() => void handleAddCustom("folder")}
                            >
                              Add folder
                            </Button>
                            <Button
                              size="small"
                              appearance="subtle"
                              icon={<Add16Regular />}
                              disabled={busy}
                              onClick={() => void handleAddCustom("file")}
                            >
                              Add file
                            </Button>
                          </>
                        )}
                      </div>

                      {group.items.length > 0 && (
                        <div className={styles.groupHeaderRight}>
                          <Text className={styles.groupSize}>
                            {formatBytes(groupTotal)}
                          </Text>
                          <Checkbox
                            aria-label={`Select all in ${group.title}`}
                            checked={groupChecked}
                            disabled={selectable.length === 0 || busy}
                            onChange={() => {
                              setSelectedIds((prev) => {
                                const next = new Set(prev);
                                const allChecked = selectable.every((it) =>
                                  next.has(it.id)
                                );
                                for (const it of selectable) {
                                  if (allChecked) next.delete(it.id);
                                  else next.add(it.id);
                                }
                                return next;
                              });
                            }}
                          />
                        </div>
                      )}
                    </div>

                    {visibleItems.map((item) => {
                      const canSelect = isSelectable(item);
                      const st = itemState.get(item.id);
                      const notes: string[] = [];
                      if (item.needsAdmin && !report.admin) {
                        notes.push("Needs administrator");
                      }
                      if (item.note) notes.push(item.note);

                      return (
                        <div
                          key={item.id}
                          className={mergeClasses(
                            styles.itemRow,
                            !canSelect && styles.itemDisabled
                          )}
                        >
                          <div className={styles.itemMain}>
                            <Checkbox
                              checked={canSelect && selectedIds.has(item.id)}
                              disabled={!canSelect || busy}
                              aria-label={item.title}
                              onChange={(_ev, data) => {
                                setSelectedIds((prev) => {
                                  const next = new Set(prev);
                                  if (data.checked) next.add(item.id);
                                  else next.delete(item.id);
                                  return next;
                                });
                              }}
                            />
                            <div className={styles.itemText}>
                              <span className={styles.itemTitle}>
                                {item.title}
                              </span>
                              {item.location && (
                                <span
                                  className={styles.itemLocation}
                                  title={item.location}
                                >
                                  {item.location}
                                </span>
                              )}
                              {notes.length > 0 && (
                                <span className={styles.itemNote}>
                                  {notes.join(". ")}
                                </span>
                              )}
                            </div>
                          </div>

                          <div className={styles.itemSide}>
                            <div className={styles.itemSizeCol}>
                              {!st ? (
                                <span className={styles.itemSize}>
                                  {formatBytes(item.bytes)}
                                </span>
                              ) : st.status === "cleaning" ? (
                                <span className={styles.itemSize}>
                                  <Spinner size="tiny" /> Cleaning
                                </span>
                              ) : st.result?.error ? (
                                <span
                                  className={mergeClasses(
                                    styles.itemSize,
                                    styles.statusErr
                                  )}
                                >
                                  {st.result.error}
                                </span>
                              ) : (
                                <>
                                  <span
                                    className={mergeClasses(
                                      styles.itemSize,
                                      styles.statusOk
                                    )}
                                  >
                                    Freed{" "}
                                    {formatBytes(st.result?.freedBytes ?? 0)}
                                  </span>
                                  {(st.result?.skipped ?? 0) > 0 && (
                                    <span className={styles.itemSkipped}>
                                      {st.result!.skipped}{" "}
                                      {st.result!.skipped === 1
                                        ? "file in use was skipped"
                                        : "files in use were skipped"}
                                    </span>
                                  )}
                                </>
                              )}
                            </div>

                            {isCustom && (
                              <Tooltip
                                content={`Remove ${item.location}`}
                                relationship="label"
                              >
                                <Button
                                  size="small"
                                  appearance="transparent"
                                  icon={<Dismiss12Regular />}
                                  disabled={busy}
                                  aria-label={`Remove ${item.location}`}
                                  onClick={() =>
                                    void saveAndScan({
                                      ...settings,
                                      paths: settings.paths.filter(
                                        (p) => p !== item.location
                                      ),
                                    })
                                  }
                                />
                              </Tooltip>
                            )}
                          </div>
                        </div>
                      );
                    })}

                    {group.items.length > COLLAPSE_LIMIT && (
                      <div className={styles.showMoreRow}>
                        <Button
                          size="small"
                          appearance="subtle"
                          onClick={() => {
                            setExpandedGroups((prev) => {
                              const next = new Set(prev);
                              if (next.has(group.id)) next.delete(group.id);
                              else next.add(group.id);
                              return next;
                            });
                          }}
                        >
                          {shouldCollapse
                            ? `Show ${group.items.length - COLLAPSE_LIMIT} more`
                            : "Show fewer"}
                        </Button>
                      </div>
                    )}
                  </Card>
                );
              })}

              {report.errors.length > 0 && (
                <MessageBar intent="warning" layout="multiline">
                  <MessageBarBody>
                    Couldn&apos;t check:{" "}
                    {report.errors
                      .map((e) =>
                        e.trim().endsWith(".") ? e.trim() : `${e.trim()}.`
                      )
                      .join(" ")}
                  </MessageBarBody>
                </MessageBar>
              )}
            </>
          )}
        </div>
      </div>

      {/* Sticky footer */}
      <footer className={styles.footer}>
        <div className={styles.footerInner}>
          <div className={styles.footerNotes}>
            {report && !report.admin && (
              <MessageBar intent="info">
                <MessageBarBody>
                  Some items need administrator rights.
                </MessageBarBody>
                <MessageBarActions>
                  <Button
                    size="small"
                    appearance="subtle"
                    disabled={busy}
                    onClick={() => void handleRelaunchAdmin()}
                  >
                    Restart as administrator
                  </Button>
                </MessageBarActions>
              </MessageBar>
            )}

            {disks.length > 0 && (
              <Text className={styles.wslNote}>
                {disks
                  .map((d) => {
                    const empty = Math.max(0, d.fileBytes - d.usedBytes);
                    return `WSL disk ${d.distro} takes ${formatBytes(d.fileBytes)} on ${letter}, ${formatBytes(empty)} of it empty.`;
                  })
                  .join(" ")}
              </Text>
            )}

            {compactReason && (
              <MessageBar intent="warning">
                <MessageBarBody>{compactReason}</MessageBarBody>
              </MessageBar>
            )}

            {compactConfirm && (
              <MessageBar intent="warning">
                <MessageBarBody>
                  This closes every WSL window. The freed space then returns to{" "}
                  {letter}.
                </MessageBarBody>
              </MessageBar>
            )}

            {statusMessage && (
              <MessageBar
                intent={
                  statusMessage.kind === "ok"
                    ? "success"
                    : statusMessage.kind === "err"
                      ? "error"
                      : "info"
                }
              >
                <MessageBarBody>{statusMessage.text}</MessageBarBody>
              </MessageBar>
            )}
          </div>

          <div className={styles.footerActions}>
            <div className={styles.footerLeft}>
              <Button
                appearance="secondary"
                disabled={busy || !compactAllowed}
                onClick={() => void handleCompact()}
              >
                {phase === "compacting"
                  ? "Compacting WSL disk"
                  : compactConfirm
                    ? "Shut down WSL and compact"
                    : "Compact WSL disk"}
              </Button>
              {compactConfirm && (
                <Link
                  disabled={busy}
                  onClick={() => setCompactConfirm(false)}
                >
                  Cancel
                </Link>
              )}
            </div>

            <Button
              appearance="primary"
              disabled={busy || !report || selectedBytes <= 0}
              onClick={() => void handleClean()}
            >
              {phase === "cleaning"
                ? "Cleaning"
                : !report || selectedBytes <= 0
                  ? "Nothing selected"
                  : `Clean ${formatBytes(selectedBytes)}`}
            </Button>
          </div>
        </div>
      </footer>
    </div>
  );
}
