const numberFormatter = new Intl.NumberFormat(undefined);

const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"] as const;

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) {
    return "0 B";
  }
  if (bytes < 1024) {
    return `${Math.round(bytes)} B`;
  }
  let value = bytes;
  let unitIndex = 0;
  while (value >= 1024 && unitIndex < UNITS.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }
  return `${value.toFixed(1)} ${UNITS[unitIndex]}`;
}

export function formatCount(n: number): string {
  if (!Number.isFinite(n)) return "0";
  return numberFormatter.format(Math.round(n));
}

export function formatPercent(part: number, total: number): string {
  if (!Number.isFinite(part) || !Number.isFinite(total) || total <= 0 || part <= 0) {
    return "0%";
  }
  const pct = (part / total) * 100;
  if (pct < 0.1) return "<0.1%";
  if (pct >= 10) return `${Math.round(pct)}%`;
  return `${pct.toFixed(1)}%`;
}

export function formatRelativeTime(ms: number, now: number = Date.now()): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  const diffSec = Math.max(0, Math.floor((now - ms) / 1000));
  if (diffSec < 60) return "Just now";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin}m ago`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}h ago`;
  const diffDay = Math.floor(diffHr / 24);
  if (diffDay < 30) return `${diffDay}d ago`;
  const diffMonth = Math.floor(diffDay / 30);
  if (diffMonth < 12) return `${diffMonth}mo ago`;
  const diffYear = Math.floor(diffDay / 365);
  return `${diffYear}y ago`;
}

const fullDateFormatter = new Intl.DateTimeFormat(undefined, {
  year: "numeric",
  month: "short",
  day: "numeric",
  hour: "2-digit",
  minute: "2-digit",
});

export function formatFullDate(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  return fullDateFormatter.format(new Date(ms));
}

export function truncateMiddle(text: string, maxLen: number): string {
  if (text.length <= maxLen || maxLen < 5) return text;
  const keep = maxLen - 1;
  const front = Math.ceil(keep * 0.45);
  const back = keep - front;
  return `${text.slice(0, front)}…${text.slice(text.length - back)}`;
}

export function shortPathLabel(target: string): string {
  let clean = String(target || "");
  const wslMatch = /^wsl:([^:]+):(.*)$/.exec(clean);
  if (wslMatch) {
    clean = wslMatch[2];
  }
  const sep = clean.includes("\\") ? "\\" : "/";
  const parts = clean.split(/[\\/]+/).filter(Boolean);
  if (parts.length >= 2) {
    return parts.slice(-2).join(sep);
  }
  return clean || target;
}

export function joinWinPath(parent: string, child: string): string {
  if (!parent) return child;
  if (parent.endsWith("\\") || parent.endsWith("/")) {
    return `${parent}${child}`;
  }
  return `${parent}\\${child}`;
}

export function formatDeleteProgressText(
  done: number,
  total: number,
  permanent: boolean
): string {
  if (total <= 1) {
    return permanent ? "Deleting…" : "Moving to the Recycle Bin…";
  }
  const current = Math.min(Math.max(0, done) + 1, total);
  return permanent
    ? `Deleting ${current} of ${total}`
    : `Moving ${current} of ${total} to the Recycle Bin`;
}

export function formatDeleteToast(opts: {
  succeeded: number;
  total: number;
  freedBytes: number;
  permanent: boolean;
  cancelled: boolean;
}): { intent: "success" | "info"; title: string } | null {
  const { succeeded, total, freedBytes, permanent, cancelled } = opts;
  if (cancelled) {
    if (succeeded === 0) {
      return { intent: "info", title: "Stopped. Nothing was deleted." };
    }
    const noun = total === 1 ? "item" : "items";
    return {
      intent: "info",
      title: permanent
        ? `Stopped. Deleted ${succeeded} of ${total} ${noun}. Freed ${formatBytes(freedBytes)}.`
        : `Stopped. Moved ${succeeded} of ${total} ${noun} (${formatBytes(freedBytes)}) to the Recycle Bin. Empty it to free the space.`,
    };
  }
  if (succeeded === 0) return null;
  const noun = succeeded === 1 ? "item" : "items";
  // Recycled files still occupy the disk until the Recycle Bin is emptied.
  return {
    intent: "success",
    title: permanent
      ? `Deleted ${succeeded} ${noun}. Freed ${formatBytes(freedBytes)}.`
      : `Moved ${succeeded} ${noun} (${formatBytes(freedBytes)}) to the Recycle Bin. Empty it to free the space.`,
  };
}

export const MIN_CHANGE_BYTES = 10 * 1024 * 1024;

export function formatSignedBytes(delta: number): string {
  if (!Number.isFinite(delta) || delta === 0) return "0 B";
  const sign = delta > 0 ? "+" : "−";
  return `${sign}${formatBytes(Math.abs(delta))}`;
}

export function formatChangeSummary(
  beforeBytes: number,
  afterBytes: number,
  takenMs: number
): string {
  const delta = afterBytes - beforeBytes;
  const date = new Date(takenMs).toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
  if (Math.abs(delta) < MIN_CHANGE_BYTES) {
    return `About the same as on ${date}`;
  }
  if (delta > 0) {
    return `${formatBytes(delta)} more used than on ${date}`;
  }
  return `${formatBytes(-delta)} less used than on ${date}`;
}

export function formatChangeKind(
  kind: "new" | "removed" | "grown" | "shrunk"
): string {
  switch (kind) {
    // Saved scans leave out folders under 1 MB, so "new" can also mean "was tiny".
    case "new":
      return "New or was under 1 MB";
    case "removed":
      return "Deleted";
    case "grown":
      return "Grew";
    case "shrunk":
      return "Shrank";
  }
}
