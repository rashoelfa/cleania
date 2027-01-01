import { describe, expect, it } from "vitest";
import {
  formatBytes,
  formatChangeKind,
  formatChangeSummary,
  formatDeleteProgressText,
  formatDeleteToast,
  formatPercent,
  formatSignedBytes,
  shortPathLabel,
  truncateMiddle,
} from "./format";

describe("formatBytes", () => {
  it("formats zero and invalid values as 0 B", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(-50)).toBe("0 B");
    expect(formatBytes(Number.NaN)).toBe("0 B");
    expect(formatBytes(Number.POSITIVE_INFINITY)).toBe("0 B");
  });

  it("formats byte values under 1024 as integers", () => {
    expect(formatBytes(1)).toBe("1 B");
    expect(formatBytes(512)).toBe("512 B");
    expect(formatBytes(1023)).toBe("1023 B");
  });

  it("formats binary units (1024 base) with one decimal", () => {
    expect(formatBytes(1024)).toBe("1.0 KB");
    expect(formatBytes(1536)).toBe("1.5 KB");
    expect(formatBytes(1024 * 1024)).toBe("1.0 MB");
    expect(formatBytes(52.1 * 1024 * 1024 * 1024)).toBe("52.1 GB");
    expect(formatBytes(1.25 * 1024 * 1024 * 1024 * 1024)).toBe("1.3 TB");
  });
});

describe("formatPercent", () => {
  it("formats percentages cleanly", () => {
    expect(formatPercent(0, 100)).toBe("0%");
    expect(formatPercent(50, 0)).toBe("0%");
    expect(formatPercent(1, 10000)).toBe("<0.1%");
    expect(formatPercent(4.2, 100)).toBe("4.2%");
    expect(formatPercent(41.4, 100)).toBe("41%");
  });
});

describe("truncateMiddle & shortPathLabel", () => {
  it("truncates long paths in the middle", () => {
    const long = "C:\\Users\\me\\Projects\\web-dashboard\\node_modules\\react\\index.js";
    const truncated = truncateMiddle(long, 30);
    expect(truncated.length).toBe(30);
    expect(truncated).toContain("…");
    expect(truncated.startsWith("C:\\Users")).toBe(true);
    expect(truncated.endsWith("index.js")).toBe(true);
  });

  it("extracts last two segments for shortPathLabel", () => {
    expect(shortPathLabel("wsl:Ubuntu-24.04:/home/user/DATA/Projects")).toBe(
      "DATA/Projects"
    );
    expect(shortPathLabel("C:\\Users\\me\\Projects")).toBe("me\\Projects");
  });
});

describe("formatDeleteProgressText", () => {
  it("uses indeterminate copy for a single item", () => {
    expect(formatDeleteProgressText(0, 1, true)).toBe("Deleting…");
    expect(formatDeleteProgressText(0, 1, false)).toBe(
      "Moving to the Recycle Bin…"
    );
  });

  it("shows 1-based item progress for multiple items", () => {
    expect(formatDeleteProgressText(0, 12, true)).toBe("Deleting 1 of 12");
    expect(formatDeleteProgressText(2, 12, true)).toBe("Deleting 3 of 12");
    expect(formatDeleteProgressText(2, 12, false)).toBe(
      "Moving 3 of 12 to the Recycle Bin"
    );
    expect(formatDeleteProgressText(11, 12, true)).toBe("Deleting 12 of 12");
  });
});

describe("formatDeleteToast", () => {
  const GB = 1024 * 1024 * 1024;

  it("formats stopped toasts with info intent", () => {
    expect(
      formatDeleteToast({
        succeeded: 3,
        total: 12,
        freedBytes: Math.round(1.2 * GB),
        permanent: true,
        cancelled: true,
      })
    ).toEqual({
      intent: "info",
      title: "Stopped. Deleted 3 of 12 items. Freed 1.2 GB.",
    });

    expect(
      formatDeleteToast({
        succeeded: 3,
        total: 12,
        freedBytes: Math.round(1.2 * GB),
        permanent: false,
        cancelled: true,
      })
    ).toEqual({
      intent: "info",
      title:
        "Stopped. Moved 3 of 12 items (1.2 GB) to the Recycle Bin. Empty it to free the space.",
    });

    expect(
      formatDeleteToast({
        succeeded: 0,
        total: 12,
        freedBytes: 0,
        permanent: true,
        cancelled: true,
      })
    ).toEqual({
      intent: "info",
      title: "Stopped. Nothing was deleted.",
    });
  });

  it("formats completed toasts with success intent and omits empty non-cancelled", () => {
    expect(
      formatDeleteToast({
        succeeded: 1,
        total: 1,
        freedBytes: Math.round(1.2 * GB),
        permanent: true,
        cancelled: false,
      })
    ).toEqual({
      intent: "success",
      title: "Deleted 1 item. Freed 1.2 GB.",
    });

    expect(
      formatDeleteToast({
        succeeded: 2,
        total: 2,
        freedBytes: Math.round(1.2 * GB),
        permanent: false,
        cancelled: false,
      })
    ).toEqual({
      intent: "success",
      title:
        "Moved 2 items (1.2 GB) to the Recycle Bin. Empty it to free the space.",
    });

    expect(
      formatDeleteToast({
        succeeded: 0,
        total: 2,
        freedBytes: 0,
        permanent: true,
        cancelled: false,
      })
    ).toBeNull();
  });
});

describe("change formatting helpers", () => {
  const MB = 1024 * 1024;
  const GB = 1024 * MB;

  it("formats signed bytes with a real minus sign", () => {
    expect(formatSignedBytes(0)).toBe("0 B");
    expect(formatSignedBytes(3.2 * GB)).toBe("+3.2 GB");
    expect(formatSignedBytes(-1.1 * GB)).toBe("−1.1 GB");
  });

  it("formats change summary lines", () => {
    const ms = new Date(2026, 11, 28, 12, 0).getTime();
    const date = new Date(ms).toLocaleDateString(undefined, {
      year: "numeric",
      month: "short",
      day: "numeric",
    });
    expect(formatChangeSummary(100 * GB, 100 * GB + 5 * MB, ms)).toBe(
      `About the same as on ${date}`
    );
    expect(formatChangeSummary(100 * GB, 112.4 * GB, ms)).toBe(
      `12.4 GB more used than on ${date}`
    );
    expect(formatChangeSummary(112.4 * GB, 100 * GB, ms)).toBe(
      `12.4 GB less used than on ${date}`
    );
  });

  it("maps change kinds to labels", () => {
    expect(formatChangeKind("new")).toBe("New or was under 1 MB");
    expect(formatChangeKind("removed")).toBe("Deleted");
    expect(formatChangeKind("grown")).toBe("Grew");
    expect(formatChangeKind("shrunk")).toBe("Shrank");
  });
});
