import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type {
  AppInfo,
  CleanResponse,
  CompactEvent,
  CompactResponse,
  Comparison,
  DeleteProgress,
  DeleteReport,
  DriveView,
  ExportReport,
  ExtStat,
  FileView,
  ItemEvent,
  NodeId,
  NodeView,
  RescanReport,
  ScanOptions,
  ScanProgress,
  ScanReport,
  Settings,
  SnapshotInfo,
  TreemapNode,
} from "./types";

type MockModule = typeof import("./mock");

let mockPromise: Promise<MockModule> | null = null;

export function isTauriHost(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function getMock(): Promise<MockModule> {
  if (!mockPromise) {
    mockPromise = import("./mock");
  }
  return mockPromise;
}

export async function appInfo(): Promise<AppInfo> {
  if (!isTauriHost()) return (await getMock()).app_info();
  return invoke<AppInfo>("app_info");
}

export async function listDrives(): Promise<DriveView[]> {
  if (!isTauriHost()) return (await getMock()).list_drives();
  return invoke<DriveView[]>("list_drives");
}

export async function pickFolder(): Promise<string | null> {
  if (!isTauriHost()) return (await getMock()).pick_folder();
  return invoke<string | null>("pick_folder");
}

export async function pickFile(): Promise<string | null> {
  if (!isTauriHost()) return (await getMock()).pick_file();
  return invoke<string | null>("pick_file");
}

export async function reveal(path: string): Promise<void> {
  if (!isTauriHost()) return (await getMock()).reveal(path);
  return invoke<void>("reveal", { path });
}

export async function openPath(path: string): Promise<void> {
  if (!isTauriHost()) return (await getMock()).open_path(path);
  return invoke<void>("open_path", { path });
}

/** Set the native window theme (title bar, Mica); null follows Windows. */
export async function setWindowTheme(theme: "light" | "dark" | null): Promise<void> {
  if (!isTauriHost()) return;
  await getCurrentWindow().setTheme(theme);
}

export async function relaunchAdmin(): Promise<void> {
  if (!isTauriHost()) return (await getMock()).relaunch_admin();
  return invoke<void>("relaunch_admin");
}

export async function analyzeScan(
  path: string,
  onProgress: (p: ScanProgress) => void
): Promise<NodeView> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_scan({ path, onProgress });
  }
  const channel = new Channel<ScanProgress>();
  channel.onmessage = onProgress;
  return invoke<NodeView>("analyze_scan", { path, onProgress: channel });
}

export async function analyzeCancel(): Promise<void> {
  if (!isTauriHost()) return (await getMock()).analyze_cancel();
  return invoke<void>("analyze_cancel");
}

export async function analyzeChildren(id: NodeId): Promise<NodeView[]> {
  if (!isTauriHost()) return (await getMock()).analyze_children({ id });
  return invoke<NodeView[]>("analyze_children", { id });
}

export async function analyzeAncestors(id: NodeId): Promise<NodeView[]> {
  if (!isTauriHost()) return (await getMock()).analyze_ancestors({ id });
  return invoke<NodeView[]>("analyze_ancestors", { id });
}

export async function analyzeTreemap(
  id: NodeId,
  depth: number,
  minBytes: number
): Promise<TreemapNode> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_treemap({ id, depth, minBytes });
  }
  // Rust takes integers (u32/u64): a fractional JSON number fails to deserialize.
  return invoke<TreemapNode>("analyze_treemap", {
    id,
    depth: Math.round(depth),
    minBytes: Math.ceil(minBytes),
  });
}

export async function analyzeLargest(
  id: NodeId,
  limit: number,
  ext: string | null
): Promise<FileView[]> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_largest({ id, limit, ext });
  }
  return invoke<FileView[]>("analyze_largest", { id, limit, ext });
}

export async function analyzeExtensions(id: NodeId): Promise<ExtStat[]> {
  if (!isTauriHost()) return (await getMock()).analyze_extensions({ id });
  return invoke<ExtStat[]>("analyze_extensions", { id });
}

export async function analyzeSearch(
  id: NodeId,
  query: string,
  limit: number
): Promise<FileView[]> {
  const tzOffsetMin = new Date().getTimezoneOffset();
  if (!isTauriHost()) {
    return (await getMock()).analyze_search({ id, query, limit, tzOffsetMin });
  }
  return invoke<FileView[]>("analyze_search", { id, query, limit, tzOffsetMin });
}

export async function analyzeDelete(
  ids: NodeId[],
  permanent: boolean,
  onProgress: (p: DeleteProgress) => void
): Promise<DeleteReport> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_delete({ ids, permanent, onProgress });
  }
  const channel = new Channel<DeleteProgress>();
  channel.onmessage = onProgress;
  return invoke<DeleteReport>("analyze_delete", {
    ids,
    permanent,
    onProgress: channel,
  });
}

export async function analyzeRescan(
  id: NodeId,
  onProgress: (p: ScanProgress) => void
): Promise<RescanReport> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_rescan({ id, onProgress });
  }
  const channel = new Channel<ScanProgress>();
  channel.onmessage = onProgress;
  return invoke<RescanReport>("analyze_rescan", { id, onProgress: channel });
}

export async function analyzeExport(id: NodeId): Promise<ExportReport | null> {
  const tzOffsetMin = new Date().getTimezoneOffset();
  if (!isTauriHost()) {
    return (await getMock()).analyze_export({ id, tzOffsetMin });
  }
  return invoke<ExportReport | null>("analyze_export", { id, tzOffsetMin });
}

export async function analyzeHistory(): Promise<SnapshotInfo[]> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_history();
  }
  return invoke<SnapshotInfo[]>("analyze_history");
}

export async function analyzeCompare(snapshotId: string): Promise<Comparison> {
  if (!isTauriHost()) {
    return (await getMock()).analyze_compare({ snapshotId });
  }
  return invoke<Comparison>("analyze_compare", { snapshotId });
}

export async function cleanerSettings(): Promise<Settings> {
  if (!isTauriHost()) return (await getMock()).cleaner_settings();
  return invoke<Settings>("cleaner_settings");
}

export async function cleanerSaveSettings(settings: Settings): Promise<void> {
  if (!isTauriHost()) return (await getMock()).cleaner_save_settings({ settings });
  return invoke<void>("cleaner_save_settings", { settings });
}

export async function cleanerScan(
  options: ScanOptions,
  onProgress: (percent: number) => void
): Promise<ScanReport> {
  if (!isTauriHost()) {
    return (await getMock()).cleaner_scan({ options, onProgress });
  }
  const channel = new Channel<number>();
  channel.onmessage = onProgress;
  return invoke<ScanReport>("cleaner_scan", { options, onProgress: channel });
}

export async function cleanerClean(
  ids: string[],
  onEvent: (event: ItemEvent) => void
): Promise<CleanResponse> {
  if (!isTauriHost()) {
    return (await getMock()).cleaner_clean({ ids, onEvent });
  }
  const channel = new Channel<ItemEvent>();
  channel.onmessage = onEvent;
  return invoke<CleanResponse>("cleaner_clean", { ids, onEvent: channel });
}

export async function cleanerCompact(
  onEvent: (event: CompactEvent) => void
): Promise<CompactResponse> {
  if (!isTauriHost()) {
    return (await getMock()).cleaner_compact({ onEvent });
  }
  const channel = new Channel<CompactEvent>();
  channel.onmessage = onEvent;
  return invoke<CompactResponse>("cleaner_compact", { onEvent: channel });
}

export async function validateTarget(
  raw: string,
  forDev: boolean
): Promise<string> {
  if (!isTauriHost()) return (await getMock()).validate_target({ raw, forDev });
  return invoke<string>("validate_target", { raw, forDev });
}
