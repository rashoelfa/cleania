import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  Card,
  MessageBar,
  MessageBarActions,
  MessageBarBody,
  ProgressBar,
  Text,
  Tooltip,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import { ArrowClockwise16Regular } from "@fluentui/react-icons";
import { CompactDialog, type CompactDialogProps } from "../../components/CompactDialog";
import * as ipc from "../../ipc";
import { formatBytes } from "../../lib/format";
import type {
  CompactEvent,
  CompactResponse,
  Group,
  Item,
  ScanReport,
  Settings,
} from "../../types";
import {
  CategoryList,
  type ItemProgress,
  shouldHideZeroBytes,
} from "./CategoryList";

type Phase = "idle" | "scanning" | "cleaning" | "compacting";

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
    paddingBottom: tokens.spacingVerticalL,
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
    rowGap: tokens.spacingVerticalS,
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
    minWidth: 0,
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
  meterCaption: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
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
  listCard: {
    flexShrink: 0,
    ...shorthands.padding(0),
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    overflow: "hidden",
    rowGap: 0,
  },
  errorsBlock: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
  },
  errorDetailsList: {
    ...shorthands.margin(0),
    paddingLeft: tokens.spacingHorizontalXXL,
    paddingRight: tokens.spacingHorizontalM,
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
  },
  wslCard: {
    flexShrink: 0,
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalL,
    paddingRight: tokens.spacingHorizontalL,
    borderRadius: tokens.borderRadiusLarge,
    boxShadow: tokens.shadow2,
    display: "flex",
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
  },
  wslText: {
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXXS,
    minWidth: 0,
  },
  wslTitle: {
    ...typographyStyles.body1Strong,
    color: tokens.colorNeutralForeground1,
  },
  wslCaption: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
    width: "fit-content",
  },
  footer: {
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground2,
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalXL,
    paddingRight: tokens.spacingHorizontalXL,
    flexShrink: 0,
  },
  footerInner: {
    maxWidth: "820px",
    marginLeft: "auto",
    marginRight: "auto",
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    minHeight: "32px",
  },
  footerLeft: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    minWidth: 0,
    flexWrap: "wrap",
  },
  footerActions: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    flexShrink: 0,
  },
  footerStatus: {
    ...typographyStyles.body1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  footerAdminText: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  statusOk: {
    color: tokens.colorStatusSuccessForeground1,
  },
  statusErr: {
    color: tokens.colorStatusDangerForeground1,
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
    devMinAgeDays: 0,
  });
  const [report, setReport] = useState<ScanReport | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(() => new Set());
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(
    () => new Set()
  );
  const [showAllGroups, setShowAllGroups] = useState<Set<string>>(
    () => new Set()
  );
  const [showErrorDetails, setShowErrorDetails] = useState(false);
  const [phase, setPhase] = useState<Phase>("idle");
  const [scanPercent, setScanPercent] = useState(0);
  const [itemState, setItemState] = useState<Map<string, ItemProgress>>(
    () => new Map()
  );
  const [compactOpen, setCompactOpen] = useState(false);
  const [cleanFirst, setCleanFirst] =
    useState<CompactDialogProps["cleanFirst"]>(undefined);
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
  const phaseRef = useRef<Phase>("idle");
  phaseRef.current = phase;
  const reportRef = useRef<ScanReport | null>(null);
  reportRef.current = report;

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

  const runScan = useCallback(async () => {
    setPhase("scanning");
    phaseRef.current = "scanning";
    setScanPercent(0);
    setStatusMessage(null);
    setItemState(new Map());
    setShowErrorDetails(false);
    try {
      const s = await ipc.cleanerSettings();
      setSettings(s);
      const rep = await ipc.cleanerScan(
        {
          devRoots: [...s.devRoots],
          paths: [...s.paths],
          devCaches: s.devCaches,
          docker: s.docker,
          devMinAgeDays: s.devMinAgeDays,
        },
        setScanPercent
      );
      // Sorted once per scan, so rows keep their place while cleaning shrinks them.
      for (const g of rep.groups) g.items.sort((a, b) => b.bytes - a.bytes);
      setReport(rep);
      setDisplayedFree(rep.drive.freeBytes);
      const nextSelected = new Set<string>();
      for (const g of rep.groups) {
        const hideZero = shouldHideZeroBytes(g.id);
        for (const it of g.items) {
          if (hideZero && it.bytes === 0 && !it.sizeUnknown) continue;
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
      phaseRef.current = "idle";
    }
  }, []);

  const updateCustomPaths = useCallback(
    async (updater: (paths: string[]) => string[] | null): Promise<boolean> => {
      let changed = false;
      try {
        const fresh = await ipc.cleanerSettings();
        const nextPaths = updater(fresh.paths);
        if (nextPaths === null) return false;
        const next: Settings = { ...fresh, paths: nextPaths };
        await ipc.cleanerSaveSettings(next);
        setSettings(next);
        changed = true;
      } catch (err) {
        showPickError(String(err));
        return false;
      }
      // Option changes refresh existing results; before the first manual scan they only save.
      if (reportRef.current) await runScan();
      return changed;
    },
    [runScan, showPickError]
  );

  // Opening the tab never scans; only the Scan button or an Analyze scan
  // (scanToken > 0 when Analyze mounted this page) does.
  useEffect(() => {
    if (initializedRef.current) return;
    initializedRef.current = true;
    if (lastScanTokenRef.current > 0) void runScan();
  }, [runScan]);

  useEffect(() => {
    if (scanToken === lastScanTokenRef.current) return;
    lastScanTokenRef.current = scanToken;
    // Never interrupt a clean or compact; a scan already running covers this request.
    if (phaseRef.current !== "idle") return;
    void runScan();
  }, [scanToken, runScan]);

  const isSelectable = useCallback(
    (item: Item): boolean => {
      if (!report) return false;
      return !item.needsAdmin || report.admin;
    },
    [report]
  );

  // Filter hidden zero-byte items, drop empty non-custom groups, and keep "Your selections" last.
  const displayGroups = useMemo<Group[]>(() => {
    if (!report) return [];
    const out: Group[] = [];
    let customGroup: Group | null = null;
    for (const g of report.groups) {
      const hideZero = shouldHideZeroBytes(g.id);
      const items = hideZero
        ? g.items.filter(
            (it) => it.bytes > 0 || it.sizeUnknown || itemState.has(it.id)
          )
        : g.items;
      if (g.id === "custom") {
        customGroup = { ...g, items };
      } else if (items.length > 0) {
        out.push({ ...g, items });
      }
    }
    out.push(customGroup ?? { id: "custom", title: "Your selections", items: [] });
    return out;
  }, [report, itemState]);

  const { selectedBytes, hasSelectedUnknown } = useMemo(() => {
    if (!report) return { selectedBytes: 0, hasSelectedUnknown: false };
    let total = 0;
    let unknown = false;
    for (const g of displayGroups) {
      for (const it of g.items) {
        if (isSelectable(it) && selectedIds.has(it.id)) {
          total += it.bytes;
          if (it.sizeUnknown) unknown = true;
        }
      }
    }
    return { selectedBytes: total, hasSelectedUnknown: unknown };
  }, [report, displayGroups, selectedIds, isSelectable]);

  const canClean = selectedBytes > 0 || hasSelectedUnknown;

  const { adminOnlyCount, adminOnlyBytes } = useMemo(() => {
    if (!report || report.admin) {
      return { adminOnlyCount: 0, adminOnlyBytes: 0 };
    }
    let count = 0;
    let bytes = 0;
    for (const g of displayGroups) {
      for (const it of g.items) {
        if (it.needsAdmin) {
          count += 1;
          bytes += it.bytes;
        }
      }
    }
    return { adminOnlyCount: count, adminOnlyBytes: bytes };
  }, [report, displayGroups]);

  const handleToggleGroup = useCallback((groupId: string) => {
    setExpandedGroups((prev) => {
      const next = new Set(prev);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });
  }, []);

  const handleToggleShowAll = useCallback((groupId: string) => {
    setShowAllGroups((prev) => {
      const next = new Set(prev);
      if (next.has(groupId)) next.delete(groupId);
      else next.add(groupId);
      return next;
    });
  }, []);

  const handleToggleItem = useCallback((itemId: string, checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) next.add(itemId);
      else next.delete(itemId);
      return next;
    });
  }, []);

  const handleToggleGroupSelection = useCallback((selectableIds: string[]) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      // A partly ticked group clears first: one click must not tick items left off on purpose,
      // such as AI models.
      const anyChecked = selectableIds.some((id) => next.has(id));
      for (const id of selectableIds) {
        if (anyChecked) next.delete(id);
        else next.add(id);
      }
      return next;
    });
  }, []);

  const handleAddCustom = useCallback(
    async (kind: "folder" | "file") => {
      if (phase !== "idle") return;
      const raw =
        kind === "folder" ? await ipc.pickFolder() : await ipc.pickFile();
      if (!raw) return;
      try {
        const normalized = await ipc.validateTarget(raw, false);
        const added = await updateCustomPaths((paths) =>
          paths.includes(normalized) ? null : [...paths, normalized]
        );
        if (added) {
          setExpandedGroups((prev) => {
            if (prev.has("custom")) return prev;
            const next = new Set(prev);
            next.add("custom");
            return next;
          });
        }
      } catch (err) {
        showPickError(String(err));
      }
    },
    [phase, updateCustomPaths, showPickError]
  );

  const handleRemoveCustom = useCallback(
    (location: string) => {
      void updateCustomPaths((paths) => paths.filter((p) => p !== location));
    },
    [updateCustomPaths]
  );

  const getSelectedIds = (): string[] => {
    const ids: string[] = [];
    for (const g of displayGroups) {
      for (const it of g.items) {
        if (isSelectable(it) && selectedIds.has(it.id)) {
          ids.push(it.id);
        }
      }
    }
    return ids;
  };

  const runClean = async (
    ids: string[],
    onProgress?: (done: number, total: number) => void
  ) => {
    const activeReport = reportRef.current;
    const prevFree = activeReport?.drive.freeBytes ?? null;
    setPhase("cleaning");
    phaseRef.current = "cleaning";
    setStatusMessage(null);
    const localStates = new Map<string, ItemProgress>();
    setItemState(new Map());
    let doneCount = 0;
    let failedCount = 0;
    onProgress?.(0, ids.length);

    const res = await ipc.cleanerClean(ids, (ev) => {
      if (ev.type === "itemStarted") {
        localStates.set(ev.id, { status: "cleaning" });
      } else if (ev.type === "itemDone") {
        doneCount += 1;
        if (ev.result.error) failedCount += 1;
        onProgress?.(doneCount, ids.length);
        localStates.set(ev.result.id, { status: "done", result: ev.result });
        if (ev.result.error && activeReport) {
          const owner = activeReport.groups.find((g) =>
            g.items.some((it) => it.id === ev.result.id)
          );
          if (owner) {
            setExpandedGroups((prev) => {
              if (prev.has(owner.id)) return prev;
              const next = new Set(prev);
              next.add(owner.id);
              return next;
            });
          }
        }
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

    let skipped = 0;
    for (const st of localStates.values()) skipped += st.result?.skipped ?? 0;
    const skippedText =
      skipped === 0
        ? ""
        : skipped === 1
          ? " 1 file in use was skipped."
          : ` ${skipped} files in use were skipped.`;
    setStatusMessage({
      text: `Freed ${formatBytes(res.freedBytes)}.${skippedText}`,
      kind: "ok",
    });
    scrollRef.current?.scrollTo({ top: 0, behavior: "smooth" });
    animateFreeNumber(prevFree, res.drive.freeBytes);
    return { ...res, failed: failedCount };
  };

  const handleClean = async () => {
    if (phase !== "idle" || !report) return;
    const ids = getSelectedIds();
    if (ids.length === 0) return;

    try {
      await runClean(ids);
    } catch (err) {
      setStatusMessage({ text: String(err), kind: "err" });
    } finally {
      setPhase("idle");
      phaseRef.current = "idle";
    }
  };

  const handleOpenCleanAndCompact = () => {
    if (phase !== "idle" || !report || !compactAllowed) return;
    const ids = getSelectedIds();
    if (ids.length === 0 || !canClean) return;
    setCleanFirst({
      bytes: selectedBytes,
      run: async (onProgress) => {
        try {
          // Leave phase as "cleaning" on resolve so scanToken cannot start a rescan before handleCompact takes over.
          return await runClean(ids, onProgress);
        } catch (err) {
          setStatusMessage({ text: String(err), kind: "err" });
          setPhase("idle");
          phaseRef.current = "idle";
          throw err;
        }
      },
    });
    setCompactOpen(true);
  };

  const handleCompact = useCallback(
    async (
      onEvent: (event: CompactEvent) => void
    ): Promise<CompactResponse> => {
      const prevFree = reportRef.current?.drive.freeBytes ?? null;
      setPhase("compacting");
      phaseRef.current = "compacting";
      try {
        const res = await ipc.cleanerCompact(onEvent);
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
        animateFreeNumber(prevFree, res.drive.freeBytes);
        return res;
      } finally {
        setPhase("idle");
        phaseRef.current = "idle";
      }
    },
    [animateFreeNumber]
  );

  const handleRelaunchAdmin = async () => {
    if (phase !== "idle") return;
    try {
      await ipc.relaunchAdmin();
      onAdminChanged();
      await runScan();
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
  const wslReclaimable = disks.reduce(
    (sum, d) => sum + Math.max(0, d.fileBytes - d.usedBytes),
    0
  );
  const wslDetails = disks
    .map((d) => {
      const empty = Math.max(0, d.fileBytes - d.usedBytes);
      return `WSL disk ${d.distro} takes ${formatBytes(d.fileBytes)} on ${letter}, ${formatBytes(empty)} of it empty.`;
    })
    .join(" ");

  return (
    <div className={styles.root}>
      <div ref={scrollRef} className={styles.scrollArea}>
        <div className={styles.inner}>
          {/* Drive header card */}
          <Card appearance="outline" className={styles.meterCard}>
            <div className={styles.heroRow}>
              <div className={styles.heroReading}>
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
                {phase === "scanning" && (
                  <Text className={styles.freeLabel}>{scanPercent}%</Text>
                )}
              </div>
              <Button
                size="small"
                appearance={report ? "secondary" : "primary"}
                icon={<ArrowClockwise16Regular />}
                disabled={busy}
                onClick={() => void runScan()}
              >
                {report ? "Scan again" : "Scan"}
              </Button>
            </div>

            {phase === "scanning" ? (
              <ProgressBar
                value={scanPercent / 100}
                aria-label="Scan progress"
              />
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

            {report && phase !== "scanning" && selectedClamped > 0 && (
              <Text className={styles.meterCaption}>
                {formatBytes(freeBytes + selectedClamped)} after cleaning
              </Text>
            )}
          </Card>

          {/* Categories list */}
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
              <Card appearance="outline" className={styles.listCard}>
                <CategoryList
                  groups={displayGroups}
                  admin={report.admin}
                  busy={busy}
                  selectedIds={selectedIds}
                  expandedGroups={expandedGroups}
                  showAllGroups={showAllGroups}
                  itemState={itemState}
                  pickError={pickError}
                  onToggleGroup={handleToggleGroup}
                  onToggleShowAll={handleToggleShowAll}
                  onToggleItem={handleToggleItem}
                  onToggleGroupSelection={handleToggleGroupSelection}
                  onAddCustom={(kind) => void handleAddCustom(kind)}
                  onRemoveCustom={handleRemoveCustom}
                />
              </Card>

              {report.errors.length > 0 && (
                <div className={styles.errorsBlock}>
                  <MessageBar intent="warning">
                    <MessageBarBody>
                      Couldn&apos;t check {report.errors.length}{" "}
                      {report.errors.length === 1 ? "place" : "places"}.
                    </MessageBarBody>
                    <MessageBarActions>
                      <Button
                        size="small"
                        appearance="transparent"
                        onClick={() => setShowErrorDetails((v) => !v)}
                      >
                        {showErrorDetails ? "Hide details" : "Show details"}
                      </Button>
                    </MessageBarActions>
                  </MessageBar>
                  {showErrorDetails && (
                    <ul className={styles.errorDetailsList}>
                      {report.errors.map((e, i) => {
                        const msg = e.trim();
                        return (
                          <li key={i}>
                            {msg.endsWith(".") ? msg : `${msg}.`}
                          </li>
                        );
                      })}
                    </ul>
                  )}
                </div>
              )}

              {disks.length > 0 && (
                <Card appearance="outline" className={styles.wslCard}>
                  <div className={styles.wslText}>
                    <Text className={styles.wslTitle}>WSL disk space</Text>
                    {compactAllowed ? (
                      <Tooltip
                        content={wslDetails}
                        relationship="description"
                        positioning="above-start"
                      >
                        <Text className={styles.wslCaption}>
                          {formatBytes(wslReclaimable)} can be returned to{" "}
                          {letter}
                        </Text>
                      </Tooltip>
                    ) : (
                      <Text className={styles.wslCaption}>{compactReason}</Text>
                    )}
                  </div>
                  <Button
                    size="small"
                    appearance="secondary"
                    disabled={busy || !compactAllowed}
                    onClick={() => {
                      setCleanFirst(undefined);
                      setCompactOpen(true);
                    }}
                  >
                    {phase === "compacting" ? "Compacting" : "Compact"}
                  </Button>
                </Card>
              )}
            </>
          )}
        </div>
      </div>

      {/* Single-row sticky footer */}
      <footer className={styles.footer}>
        <div className={styles.footerInner}>
          <div className={styles.footerLeft} aria-live="polite">
            {statusMessage ? (
              <Text
                role={statusMessage.kind === "err" ? "alert" : undefined}
                className={mergeClasses(
                  styles.footerStatus,
                  statusMessage.kind === "ok" && styles.statusOk,
                  statusMessage.kind === "err" && styles.statusErr
                )}
              >
                {statusMessage.text}
              </Text>
            ) : report && !report.admin && adminOnlyCount > 0 ? (
              <>
                <Text className={styles.footerAdminText}>
                  {adminOnlyBytes > 0
                    ? `${formatBytes(adminOnlyBytes)} more with administrator rights`
                    : "Some items need administrator rights"}
                </Text>
                <Button
                  size="small"
                  appearance="subtle"
                  disabled={busy}
                  onClick={() => void handleRelaunchAdmin()}
                >
                  Restart as administrator
                </Button>
              </>
            ) : null}
          </div>

          <div className={styles.footerActions}>
            {disks.length > 0 && (
              <Button
                appearance="secondary"
                disabled={busy || !compactAllowed || !canClean}
                onClick={handleOpenCleanAndCompact}
              >
                Clean and compact
              </Button>
            )}
            <Button
              appearance="primary"
              disabled={busy || !report || !canClean}
              onClick={() => void handleClean()}
            >
              {phase === "cleaning"
                ? "Cleaning"
                : !report || !canClean
                  ? "Nothing selected"
                  : selectedBytes > 0
                    ? `Clean ${formatBytes(selectedBytes)}`
                    : "Clean"}
            </Button>
          </div>
        </div>
      </footer>

      <CompactDialog
        open={compactOpen}
        disks={disks}
        letter={letter}
        cleanFirst={cleanFirst}
        onCompact={handleCompact}
        onClose={() => setCompactOpen(false)}
      />
    </div>
  );
}
