import { describe, expect, it } from "vitest";
import {
  formatBytes,
  formatPercent,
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
