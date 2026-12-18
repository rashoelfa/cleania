import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  Checkbox,
  Link,
  ProgressBar,
  Spinner,
  makeStyles,
  mergeClasses,
  tokens,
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
    padding: "16px 20px 24px",
  },
  inner: {
    maxWidth: "820px",
    margin: "0 auto",
    display: "flex",
    flexDirection: "column",
    gap: "14px",
  },
  meterHeader: {
    display: "flex",
    flexDirection: "column",
    gap: "10px",
    padding: "14px 16px",
    borderRadius: tokens.borderRadiusMedium,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
  },
  heroRow: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "space-between",
    gap: "12px",
  },
  heroReading: {
    display: "flex",
    alignItems: "baseline",
    gap: "8px",
  },
  freeValue: {
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    fontSize: tokens.fontSizeHero700,
    fontWeight: tokens.fontWeightSemibold,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
    lineHeight: 1.15,
  },
  freeLabel: {
    fontSize: tokens.fontSizeBase300,
    color: tokens.colorNeutralForeground2,
  },
  meterBar: {
    height: "10px",
    width: "100%",
    borderRadius: "4px",
    backgroundColor: tokens.colorNeutralBackground4,
    overflow: "hidden",
    display: "flex",
  },
  segUsed: {
    height: "100%",
    backgroundColor: tokens.colorNeutralForeground3,
    transitionProperty: "width",
    transitionDuration: "300ms",
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
  },
  segSelected: {
    height: "100%",
    backgroundColor: tokens.colorBrandBackground,
    transitionProperty: "width",
    transitionDuration: "200ms",
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
  },
  legend: {
    display: "flex",
    alignItems: "center",
    gap: "16px",
    flexWrap: "wrap",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
    fontVariantNumeric: "tabular-nums",
  },
  legendItem: {
    display: "inline-flex",
    alignItems: "center",
    gap: "6px",
  },
  swatch: {
    width: "10px",
    height: "10px",
    borderRadius: "2px",
  },
  optionsBlock: {
    display: "flex",
    flexDirection: "column",
    gap: "8px",
    paddingTop: "6px",
    borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
  },
  optionsRow: {
    display: "flex",
    alignItems: "center",
    flexWrap: "wrap",
    gap: "10px",
    fontSize: tokens.fontSizeBase200,
  },
  optionsLabel: {
    color: tokens.colorNeutralForeground2,
    fontWeight: tokens.fontWeightSemibold,
  },
  chip: {
    display: "inline-flex",
    alignItems: "center",
    gap: "4px",
    padding: "2px 6px 2px 8px",
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: tokens.colorNeutralBackground3,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground1,
  },
  inlineError: {
    color: tokens.colorPaletteRedForeground1,
    fontSize: tokens.fontSizeBase200,
    margin: 0,
  },
  scanStatus: {
    padding: "24px 12px",
    textAlign: "center",
    color: tokens.colorNeutralForeground2,
    fontSize: tokens.fontSizeBase300,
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
    gap: "10px",
    padding: "8px 12px",
    backgroundColor: tokens.colorNeutralBackground2,
    borderBottom: `1px solid ${tokens.colorNeutralStroke2}`,
  },
  groupHeaderLeft: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
    flexWrap: "wrap",
  },
  groupTitle: {
    fontSize: tokens.fontSizeBase300,
    fontWeight: tokens.fontWeightSemibold,
    color: tokens.colorNeutralForeground1,
    margin: 0,
  },
  groupHeaderRight: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
  },
  groupSize: {
    fontSize: tokens.fontSizeBase200,
    fontWeight: tokens.fontWeightSemibold,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
  },
  itemRow: {
    display: "flex",
    alignItems: "flex-start",
    justifyContent: "space-between",
    gap: "12px",
    padding: "6px 12px",
    borderBottom: `1px solid ${tokens.colorNeutralStroke3}`,
    ":last-child": {
      borderBottom: "none",
    },
  },
  itemDisabled: {
    opacity: 0.65,
  },
  itemMain: {
    display: "flex",
    alignItems: "flex-start",
    gap: "8px",
    minWidth: 0,
    flex: 1,
  },
  itemText: {
    display: "flex",
    flexDirection: "column",
    minWidth: 0,
    gap: "1px",
  },
  itemTitle: {
    fontSize: tokens.fontSizeBase200,
    fontWeight: tokens.fontWeightMedium,
    color: tokens.colorNeutralForeground1,
  },
  itemLocation: {
    fontSize: tokens.fontSizeBase100,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  itemNote: {
    fontSize: tokens.fontSizeBase100,
    color: tokens.colorNeutralForeground2,
  },
  itemSide: {
    display: "flex",
    alignItems: "center",
    gap: "6px",
    flexShrink: 0,
  },
  itemSizeCol: {
    display: "flex",
    flexDirection: "column",
    alignItems: "flex-end",
    gap: "2px",
  },
  itemSize: {
    fontSize: tokens.fontSizeBase200,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground1,
    display: "inline-flex",
    alignItems: "center",
    gap: "6px",
    whiteSpace: "nowrap",
  },
  statusOk: {
    color: tokens.colorPaletteGreenForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  statusErr: {
    color: tokens.colorPaletteRedForeground1,
    maxWidth: "240px",
    whiteSpace: "normal",
    textAlign: "right",
  },
  itemSkipped: {
    fontSize: tokens.fontSizeBase100,
    color: tokens.colorNeutralForeground3,
  },
  showMoreRow: {
    padding: "4px 12px 6px",
    borderTop: `1px solid ${tokens.colorNeutralStroke3}`,
  },
  errorsBlock: {
    padding: "10px 12px",
    borderRadius: tokens.borderRadiusMedium,
    border: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground2,
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
  },
  footer: {
    borderTop: `1px solid ${tokens.colorNeutralStroke2}`,
    backgroundColor: tokens.colorNeutralBackground1,
    padding: "10px 20px",
    flexShrink: 0,
  },
  footerInner: {
    maxWidth: "820px",
    margin: "0 auto",
    display: "flex",
    flexDirection: "column",
    gap: "8px",
  },
  footerNotes: {
    display: "flex",
    flexDirection: "column",
    gap: "4px",
    fontSize: tokens.fontSizeBase200,
    color: tokens.colorNeutralForeground2,
  },
  footerLine: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
    flexWrap: "wrap",
  },
  footerActions: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "12px",
  },
  footerLeft: {
    display: "flex",
    alignItems: "center",
    gap: "8px",
  },
  statusOkText: {
    color: tokens.colorPaletteGreenForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
  statusErrText: {
    color: tokens.colorPaletteRedForeground1,
    fontWeight: tokens.fontWeightSemibold,
  },
});

function buildScanSentence(settings: Settings, report: ScanReport | null): string {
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
}

export function CleanerPage({ onAdminChanged }: CleanerPageProps) {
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

  const showPickError = useCallback((reason: string) => {
    setPickError(reason);
    if (pickTimerRef.current !== null) window.clearTimeout(pickTimerRef.current);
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
      await runScan(next);
    },
    [runScan]
  );

  // Load settings and auto-scan on first open
  useEffect(() => {
    if (initializedRef.current) return;
    initializedRef.current = true;
    (async () => {
      try {
        const s = await ipc.cleanerSettings();
        setSettings(s);
        await runScan(s);
      } catch (err) {
        setStatusMessage({
          text: String(err),
          kind: "err",
        });
      }
    })();
  }, [runScan]);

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
    const raw = kind === "folder" ? await ipc.pickFolder() : await ipc.pickFile();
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
  const freeBytes = Math.min(totalBytes, Math.max(0, report?.drive.freeBytes ?? 0));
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
          {/* Drive meter & options */}
          <header className={styles.meterHeader}>
            <div className={styles.heroRow}>
              <div className={styles.heroReading} aria-live="polite">
                {phase === "scanning" || !report ? (
                  <span className={styles.freeValue}>Measuring {letter}</span>
                ) : (
                  <>
                    <span className={styles.freeValue}>
                      {formatBytes(displayedFree ?? freeBytes)}
                    </span>
                    <span className={styles.freeLabel}>free on {letter}</span>
                  </>
                )}
              </div>
              <Button
                size="small"
                appearance="secondary"
                icon={<ArrowClockwise16Regular />}
                disabled={busy}
                onClick={() => void runScan(settings)}
              >
                Scan again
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
                  style={{ width: `${((usedRemaining / totalBytes) * 100).toFixed(3)}%` }}
                />
                <div
                  className={styles.segSelected}
                  style={{ width: `${((selectedClamped / totalBytes) * 100).toFixed(3)}%` }}
                />
              </div>
            )}

            {report && phase !== "scanning" && (
              <div className={styles.legend}>
                <span className={styles.legendItem}>
                  <span
                    className={styles.swatch}
                    style={{ backgroundColor: tokens.colorNeutralForeground3 }}
                  />
                  Used <strong>{formatBytes(usedRemaining)}</strong>
                </span>
                <span className={styles.legendItem}>
                  <span
                    className={styles.swatch}
                    style={{ backgroundColor: tokens.colorBrandBackground }}
                  />
                  Selected <strong>{formatBytes(selectedClamped)}</strong>
                </span>
                <span className={styles.legendItem}>
                  <span
                    className={styles.swatch}
                    style={{ backgroundColor: tokens.colorNeutralBackground4 }}
                  />
                  Free <strong>{formatBytes(freeBytes)}</strong>
                </span>
              </div>
            )}

            <div className={styles.optionsBlock}>
              <div className={styles.optionsRow}>
                <span className={styles.optionsLabel}>Also scan:</span>
                <Checkbox
                  label="Package caches"
                  checked={settings.devCaches}
                  disabled={busy}
                  onChange={(_ev, data) =>
                    void saveAndScan({
                      ...settings,
                      devCaches: Boolean(data.checked),
                    })
                  }
                />
                <Checkbox
                  label="Docker"
                  checked={settings.docker}
                  disabled={busy}
                  onChange={(_ev, data) =>
                    void saveAndScan({
                      ...settings,
                      docker: Boolean(data.checked),
                    })
                  }
                />
              </div>

              <div className={styles.optionsRow}>
                <span className={styles.optionsLabel}>Project folders:</span>
                {settings.devRoots.map((root) => (
                  <span key={root} className={styles.chip} title={root}>
                    <span>{shortPathLabel(root)}</span>
                    <Button
                      size="small"
                      appearance="transparent"
                      icon={<Dismiss12Regular />}
                      disabled={busy}
                      aria-label={`Remove ${root}`}
                      style={{ minWidth: "16px", padding: 0, height: "16px" }}
                      onClick={() =>
                        void saveAndScan({
                          ...settings,
                          devRoots: settings.devRoots.filter((r) => r !== root),
                        })
                      }
                    />
                  </span>
                ))}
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

              {pickError && (
                <p className={styles.inlineError} role="alert">
                  {pickError}
                </p>
              )}
            </div>
          </header>

          {/* Groups sheet */}
          {phase === "scanning" || !report ? (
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
                  <section key={group.id} className={styles.groupCard}>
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
                          <span className={styles.groupSize}>
                            {formatBytes(groupTotal)}
                          </span>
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
                  </section>
                );
              })}

              {report.errors.length > 0 && (
                <div className={styles.errorsBlock}>
                  Couldn&apos;t check:{" "}
                  {report.errors
                    .map((e) => (e.trim().endsWith(".") ? e.trim() : `${e.trim()}.`))
                    .join(" ")}
                </div>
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
              <div className={styles.footerLine}>
                <span>Some items need administrator rights.</span>
                <Link
                  disabled={busy}
                  onClick={() => void handleRelaunchAdmin()}
                >
                  Restart as administrator
                </Link>
              </div>
            )}

            {disks.length > 0 && (
              <div className={styles.footerLine}>
                {disks
                  .map((d) => {
                    const empty = Math.max(0, d.fileBytes - d.usedBytes);
                    return `WSL disk ${d.distro} takes ${formatBytes(d.fileBytes)} on ${letter}, ${formatBytes(empty)} of it empty.`;
                  })
                  .join(" ")}
              </div>
            )}

            {compactReason && (
              <div className={styles.footerLine}>{compactReason}</div>
            )}

            {compactConfirm && (
              <div className={styles.footerLine}>
                This closes every WSL window. The freed space then returns to{" "}
                {letter}.
              </div>
            )}

            {statusMessage && (
              <div
                className={mergeClasses(
                  styles.footerLine,
                  statusMessage.kind === "ok" && styles.statusOkText,
                  statusMessage.kind === "err" && styles.statusErrText
                )}
                role="status"
                aria-live="polite"
              >
                {statusMessage.text}
              </div>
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
