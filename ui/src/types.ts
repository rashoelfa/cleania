export type NodeId = number;

export interface NodeView {
  id: NodeId;
  name: string;
  isDir: boolean;
  size: number;
  allocated: number;
  cloud: boolean;
  files: number;
  dirs: number;
  modified: number; // unix ms
  hasChildren: boolean;
  ext: string; // lowercase, no dot, "" for dirs/no ext
}

export interface FileView extends NodeView {
  path: string;
}

export interface TreemapNode {
  id: NodeId;
  name: string;
  size: number;
  isDir: boolean;
  ext: string;
  children: TreemapNode[];
}

export interface ExtStat {
  ext: string;
  bytes: number;
  files: number;
}

export interface ScanProgress {
  files: number;
  dirs: number;
  bytes: number;
  current: string;
  percent: number;
}

export interface DeleteProgress {
  done: number;
  total: number;
  current: string;
}

export interface DeleteResult {
  id: NodeId;
  path: string;
  freedBytes: number;
  error: string | null;
}

export interface DeleteReport {
  results: DeleteResult[];
  root: NodeView;
  cancelled: boolean;
}

export interface RescanReport {
  root: NodeView;
  removed: boolean;
}

export interface ExportReport {
  path: string;
  rows: number;
}

export interface SnapshotInfo {
  id: string;
  takenMs: number;
}

export type ChangeKind = "new" | "removed" | "grown" | "shrunk";

export interface ChangeRow {
  id: NodeId | null;
  path: string;
  kind: ChangeKind;
  delta: number;
  before: number;
  after: number;
}

export interface Comparison {
  takenMs: number;
  beforeBytes: number;
  afterBytes: number;
  rows: ChangeRow[];
}

export interface DriveView {
  path: string; // e.g. "C:\\"
  label: string;
  totalBytes: number;
  freeBytes: number;
}

export interface AppInfo {
  version: string;
  admin: boolean;
  mica: boolean;
  launchedFromWsl: boolean;
}

// Cleaner types (mirror src/engine.rs camelCase)
export interface Settings {
  devRoots: string[];
  paths: string[];
  devCaches: boolean;
  docker: boolean;
  devMinAgeDays: number;
}

export interface ScanOptions {
  devRoots: string[];
  paths: string[];
  devCaches: boolean;
  docker: boolean;
  devMinAgeDays?: number;
  skipWindows?: boolean;
  skipWsl?: boolean;
}

export interface DriveInfo {
  letter: string;
  totalBytes: number;
  freeBytes: number;
}

export interface Item {
  id: string;
  title: string;
  location: string;
  bytes: number;
  sizeUnknown?: boolean;
  selected: boolean;
  needsAdmin: boolean;
  note: string | null;
}

export interface Group {
  id: string;
  title: string;
  items: Item[];
}

export interface WslDisk {
  distro: string;
  path: string;
  fileBytes: number;
  usedBytes: number;
}

export interface ScanReport {
  drive: DriveInfo;
  admin: boolean;
  launchedFromWsl: boolean;
  groups: Group[];
  wslDisks: WslDisk[];
  errors: string[];
}

export interface CleanResult {
  id: string;
  freedBytes: number;
  skipped: number;
  error: string | null;
}

export interface CompactResult {
  distro: string;
  beforeBytes: number;
  afterBytes: number;
  error: string | null;
}

export type ItemEvent =
  | { type: "itemStarted"; id: string }
  | { type: "itemDone"; result: CleanResult };

export type CompactEvent =
  | { type: "shuttingDownWsl"; round: number }   // start of each attempt, 1-based; round > 1 = another program restarted WSL
  | { type: "diskLocked"; distro: string }       // Cleania holds the disk, WSL can't take it back
  | { type: "diskStarted"; distro: string }
  | { type: "diskProgress"; distro: string; percent: number } // 0-100
  | { type: "diskDone"; result: CompactResult }; // once per disk, also on failure

export interface CleanResponse {
  freedBytes: number;
  drive: DriveInfo;
}

export interface CompactResponse {
  results: CompactResult[];
  drive: DriveInfo;
}
