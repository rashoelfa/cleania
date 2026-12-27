import sampleReportRaw from "../../docs/sample-report.json";
import type {
  AppInfo,
  CleanResponse,
  CleanResult,
  CompactEvent,
  CompactResponse,
  DeleteReport,
  DeleteResult,
  DriveInfo,
  DriveView,
  DupGroup,
  DupProgress,
  ExtStat,
  FileView,
  Group,
  ItemEvent,
  NodeId,
  NodeView,
  ScanOptions,
  ScanProgress,
  ScanReport,
  Settings,
  TreemapNode,
} from "./types";

interface InternalNode {
  id: NodeId;
  parentId: NodeId | null;
  name: string;
  path: string;
  isDir: boolean;
  size: number;
  files: number;
  dirs: number;
  modified: number;
  ext: string;
  hash: string | null; // non-null for seeded duplicate groups
  children: NodeId[];
}

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function getExt(name: string): string {
  const idx = name.lastIndexOf(".");
  if (idx <= 0 || idx === name.length - 1) return "";
  return name.slice(idx + 1).toLowerCase();
}

function joinPath(parent: string, name: string): string {
  if (parent.endsWith("\\")) return `${parent}${name}`;
  return `${parent}\\${name}`;
}

function toNodeView(n: InternalNode): NodeView {
  return {
    id: n.id,
    name: n.name,
    isDir: n.isDir,
    size: n.size,
    files: n.files,
    dirs: n.dirs,
    modified: n.modified,
    hasChildren: n.isDir && n.children.length > 0,
    ext: n.ext,
  };
}

function toFileView(n: InternalNode): FileView {
  return {
    ...toNodeView(n),
    path: n.path,
  };
}

const MB = 1024 * 1024;
const GB = 1024 * MB;

const params =
  typeof window !== "undefined"
    ? new URLSearchParams(window.location.search)
    : new URLSearchParams();

let mockAdmin = params.get("admin") === "1";
const mockLaunchedFromWsl = params.get("wsl") === "1";

const mockDrives: DriveView[] = [
  {
    path: "C:\\",
    label: "Windows",
    totalBytes: 511_101_108_224, // 476.0 GB
    freeBytes: 88_046_829_568, // 82.0 GB
  },
  {
    path: "D:\\",
    label: "Data",
    totalBytes: 1_000_204_886_016, // 931.5 GB
    freeBytes: 442_381_631_488, // 412.0 GB
  },
];

let nodes = new Map<NodeId, InternalNode>();
let rootId: NodeId = 1;
let cancelToken = 0;

function buildMockTree(rootPath: string): InternalNode {
  const rng = mulberry32(rootPath.toUpperCase().startsWith("D:") ? 9001 : 42069);
  const now = Date.now();
  const DAY = 86_400_000;
  const randDate = (maxDays: number) =>
    Math.floor(now - rng() * maxDays * DAY);

  nodes = new Map<NodeId, InternalNode>();
  let nextId = 1;

  function addDir(parentId: NodeId | null, name: string, fullPath?: string): InternalNode {
    const id = nextId++;
    const parent = parentId !== null ? nodes.get(parentId) : undefined;
    const path = fullPath ?? (parent ? joinPath(parent.path, name) : name);
    const node: InternalNode = {
      id,
      parentId,
      name,
      path,
      isDir: true,
      size: 0,
      files: 0,
      dirs: 0,
      modified: randDate(90),
      ext: "",
      hash: null,
      children: [],
    };
    nodes.set(id, node);
    if (parent) parent.children.push(id);
    return node;
  }

  function addFile(
    parentId: NodeId,
    name: string,
    size: number,
    modified?: number,
    hash: string | null = null
  ): InternalNode {
    const id = nextId++;
    const parent = nodes.get(parentId)!;
    const node: InternalNode = {
      id,
      parentId,
      name,
      path: joinPath(parent.path, name),
      isDir: false,
      size: Math.max(0, Math.round(size)),
      files: 1,
      dirs: 0,
      modified: modified ?? randDate(365),
      ext: getExt(name),
      hash,
      children: [],
    };
    nodes.set(id, node);
    parent.children.push(id);
    return node;
  }

  const normalizedRoot = rootPath.endsWith("\\") ? rootPath : rootPath;
  const root = addDir(null, normalizedRoot, normalizedRoot);
  rootId = root.id;

  // Users\me
  const users = addDir(root.id, "Users");
  const me = addDir(users.id, "me");

  // Videos (~52 GB)
  const videos = addDir(me.id, "Videos");
  const captures = addDir(videos.id, "Captures");
  const movies = addDir(videos.id, "Movies");
  const editing = addDir(videos.id, "Editing");

  const dupVideo1Size = Math.round(2.4 * GB);
  const dupVideo2Size = Math.round(1.65 * GB);
  const dupIsoSize = Math.round(4.7 * GB);
  const dupArchiveSize = Math.round(890 * MB);
  const dupDatasetSize = Math.round(420 * MB);
  const dupInstallerSize = Math.round(245 * MB);

  addFile(movies.id, "Documentary_4K_Master.mkv", Math.round(14.8 * GB), now - 12 * DAY);
  addFile(movies.id, "Concert_Live_2025.mkv", Math.round(11.2 * GB), now - 35 * DAY);
  addFile(movies.id, "ShortFilm_ColorGraded.mp4", Math.round(6.4 * GB), now - 18 * DAY);
  addFile(movies.id, "Trip_Kyoto_2025.mp4", dupVideo1Size, now - 5 * DAY, "h_kyoto_2025");
  addFile(captures.id, "Gameplay_Session_01.mp4", Math.round(4.9 * GB), now - 3 * DAY);
  addFile(captures.id, "Gameplay_Session_02.mp4", Math.round(3.8 * GB), now - 7 * DAY);
  addFile(captures.id, "ScreenRec_Demo_Final.mp4", dupVideo2Size, now - 2 * DAY, "h_demo_final");
  addFile(editing.id, "Broll_Raw_01.mov", Math.round(5.1 * GB), now - 21 * DAY);
  addFile(editing.id, "Broll_Raw_02.mov", Math.round(3.2 * GB), now - 22 * DAY);
  for (let i = 1; i <= 36; i += 1) {
    const ext = i % 3 === 0 ? "mkv" : i % 2 === 0 ? "mp4" : "mov";
    addFile(
      i % 2 === 0 ? captures.id : editing.id,
      `clip_${String(i).padStart(3, "0")}.${ext}`,
      Math.round((40 + rng() * 180) * MB)
    );
  }

  // AppData (~128 GB including WSL vhdx + caches)
  const appData = addDir(me.id, "AppData");
  const local = addDir(appData.id, "Local");
  const wslDir = addDir(local.id, "wsl");
  const wslInst = addDir(wslDir.id, "{4292bf05-1d6e-4398-93fb-f80b7dac89a3}");
  addFile(wslInst.id, "ext4.vhdx", Math.round(103.5 * GB), now - 1 * DAY);

  const tempDir = addDir(local.id, "Temp");
  for (let i = 1; i <= 260; i += 1) {
    const ext = i % 5 === 0 ? "dmp" : i % 3 === 0 ? "log" : "tmp";
    addFile(tempDir.id, `tmp_${String(i).padStart(4, "0")}.${ext}`, Math.round((1 + rng() * 28) * MB));
  }

  const crashDumps = addDir(local.id, "CrashDumps");
  for (let i = 1; i <= 14; i += 1) {
    addFile(crashDumps.id, `app_${i}.exe.dmp`, Math.round((45 + rng() * 110) * MB));
  }

  const npmCache = addDir(local.id, "npm-cache");
  const cacache = addDir(npmCache.id, "_cacache");
  for (let i = 1; i <= 180; i += 1) {
    addFile(cacache.id, `blob_${i.toString(16).padStart(6, "0")}.cache`, Math.round((0.5 + rng() * 12) * MB));
  }

  const chromeCache = addDir(addDir(addDir(local.id, "Google").id, "Chrome").id, "Cache");
  for (let i = 1; i <= 220; i += 1) {
    addFile(chromeCache.id, `f_${String(i).padStart(6, "0")}.cache`, Math.round((0.3 + rng() * 8) * MB));
  }

  // Projects (node_modules forests + Rust target dirs)
  const projects = addDir(me.id, "Projects");
  const projectNames = ["cleania", "web-dashboard", "design-system", "media-worker", "api-gateway"];
  const pkgNames = [
    "react", "typescript", "vite", "esbuild", "rollup", "fluentui", "tanstack-virtual",
    "vitest", "eslint", "prettier", "postcss", "lodash", "zod", "date-fns", "rxjs",
    "webpack", "babel-core", "swc-core", "playwright", "lightningcss",
  ];
  const codeExts = ["js", "ts", "tsx", "json", "map", "md", "css"];

  for (const projName of projectNames) {
    const pDir = addDir(projects.id, projName);
    const src = addDir(pDir.id, "src");
    for (let i = 1; i <= 28; i += 1) {
      const ext = codeExts[i % codeExts.length];
      addFile(src.id, `module_${i}.${ext}`, Math.round((4 + rng() * 65) * 1024));
    }

    const nm = addDir(pDir.id, "node_modules");
    for (const pkg of pkgNames) {
      const pkgDir = addDir(nm.id, pkg);
      const dist = addDir(pkgDir.id, "dist");
      for (let f = 1; f <= 20; f += 1) {
        const ext = f % 4 === 0 ? "map" : f % 3 === 0 ? "json" : "js";
        addFile(dist.id, `${pkg}_${f}.${ext}`, Math.round((8 + rng() * 420) * 1024));
      }
    }

    if (projName === "cleania" || projName === "media-worker") {
      const target = addDir(pDir.id, "target");
      const debug = addDir(target.id, "debug");
      const deps = addDir(debug.id, "deps");
      addFile(debug.id, `${projName}.exe`, Math.round(92 * MB), now - 1 * DAY);
      addFile(debug.id, `${projName}.pdb`, Math.round(310 * MB), now - 1 * DAY);
      for (let i = 1; i <= 65; i += 1) {
        addFile(deps.id, `libcrate_${i}.rlib`, Math.round((4 + rng() * 32) * MB));
      }
    }
  }

  // Downloads (~22 GB + duplicates)
  const downloads = addDir(me.id, "Downloads");
  addFile(downloads.id, "ubuntu-24.04.2-desktop-amd64.iso", dupIsoSize, now - 40 * DAY, "h_ubuntu_iso");
  addFile(downloads.id, "Win11_24H2_English_x64.iso", Math.round(5.4 * GB), now - 85 * DAY);
  addFile(downloads.id, "Trip_Kyoto_2025 (1).mp4", dupVideo1Size, now - 14 * DAY, "h_kyoto_2025");
  addFile(downloads.id, "ScreenRec_Demo_Final_copy.mp4", dupVideo2Size, now - 10 * DAY, "h_demo_final");
  addFile(downloads.id, "assets_bundle_v3.zip", dupArchiveSize, now - 19 * DAY, "h_assets_v3");
  addFile(downloads.id, "training_dataset_2025.tar.gz", dupDatasetSize, now - 25 * DAY, "h_dataset");
  addFile(downloads.id, "Setup_Studio_2025.exe", dupInstallerSize, now - 30 * DAY, "h_setup_studio");
  for (let i = 1; i <= 80; i += 1) {
    const ext = ["zip", "pdf", "exe", "msi", "7z", "png"][i % 6];
    addFile(downloads.id, `download_${i}.${ext}`, Math.round((2 + rng() * 85) * MB));
  }

  // Backups (seeded duplicates so Duplicates page has multi-copy groups)
  const backups = addDir(me.id, "Backups");
  addFile(backups.id, "ubuntu-24.04.2-desktop-amd64.iso", dupIsoSize, now - 90 * DAY, "h_ubuntu_iso");
  addFile(backups.id, "Trip_Kyoto_2025_backup.mp4", dupVideo1Size, now - 28 * DAY, "h_kyoto_2025");
  addFile(backups.id, "Trip_Kyoto_2025_archive.mp4", dupVideo1Size, now - 45 * DAY, "h_kyoto_2025");
  addFile(backups.id, "ScreenRec_Demo_Final.mp4", dupVideo2Size, now - 16 * DAY, "h_demo_final");
  addFile(backups.id, "assets_bundle_v3.zip", dupArchiveSize, now - 52 * DAY, "h_assets_v3");
  addFile(backups.id, "training_dataset_2025.tar.gz", dupDatasetSize, now - 60 * DAY, "h_dataset");
  addFile(backups.id, "Setup_Studio_2025.exe", dupInstallerSize, now - 75 * DAY, "h_setup_studio");
  for (let i = 1; i <= 25; i += 1) {
    addFile(backups.id, `snapshot_${i}.7z`, Math.round((60 + rng() * 180) * MB));
  }

  // Documents, Pictures, Music
  const documents = addDir(me.id, "Documents");
  addFile(documents.id, "assets_bundle_v3.zip", dupArchiveSize, now - 4 * DAY, "h_assets_v3");
  for (let i = 1; i <= 140; i += 1) {
    const ext = ["pdf", "docx", "xlsx", "pptx", "md", "txt"][i % 6];
    addFile(documents.id, `doc_${String(i).padStart(3, "0")}.${ext}`, Math.round((0.1 + rng() * 14) * MB));
  }

  const pictures = addDir(me.id, "Pictures");
  const rawPhotos = addDir(pictures.id, "Camera Roll");
  for (let i = 1; i <= 260; i += 1) {
    const ext = i % 5 === 0 ? "raw" : i % 4 === 0 ? "psd" : i % 2 === 0 ? "jpg" : "png";
    const mult = ext === "raw" || ext === "psd" ? 42 : 6;
    addFile(rawPhotos.id, `IMG_${String(1000 + i)}.${ext}`, Math.round((1 + rng() * mult) * MB));
  }

  const music = addDir(me.id, "Music");
  for (let i = 1; i <= 120; i += 1) {
    const ext = i % 3 === 0 ? "flac" : i % 2 === 0 ? "mp3" : "wav";
    const mult = ext === "mp3" ? 9 : 48;
    addFile(music.id, `track_${String(i).padStart(3, "0")}.${ext}`, Math.round((3 + rng() * mult) * MB));
  }

  // Windows (protected)
  const windows = addDir(root.id, "Windows");
  const system32 = addDir(windows.id, "System32");
  for (let i = 1; i <= 320; i += 1) {
    const ext = i % 4 === 0 ? "exe" : i % 7 === 0 ? "sys" : "dll";
    addFile(system32.id, `sysmod_${String(i).padStart(3, "0")}.${ext}`, Math.round((1 + rng() * 24) * MB));
  }
  const winSxS = addDir(windows.id, "WinSxS");
  for (let i = 1; i <= 200; i += 1) {
    addFile(winSxS.id, `amd64_component_${i}.dll`, Math.round((8 + rng() * 55) * MB));
  }
  const softDist = addDir(addDir(windows.id, "SoftwareDistribution").id, "Download");
  for (let i = 1; i <= 30; i += 1) {
    addFile(softDist.id, `update_pkg_${i}.cab`, Math.round((15 + rng() * 90) * MB));
  }

  // Program Files (protected)
  const progFiles = addDir(root.id, "Program Files");
  const apps = [
    ["Microsoft Visual Studio", 120, 48],
    ["Adobe Creative Cloud", 90, 62],
    ["Docker", 50, 35],
    ["Steam", 80, 140],
  ] as const;
  for (const [appName, count, avgMb] of apps) {
    const appDir = addDir(progFiles.id, appName);
    for (let i = 1; i <= count; i += 1) {
      const ext = i % 5 === 0 ? "exe" : i % 3 === 0 ? "dll" : "pak";
      addFile(appDir.id, `${appName.split(" ")[0].toLowerCase()}_${i}.${ext}`, Math.round((avgMb * 0.3 + rng() * avgMb) * MB));
    }
  }

  // ProgramData
  const progData = addDir(root.id, "ProgramData");
  const dockerData = addDir(progData.id, "DockerDesktop");
  addFile(dockerData.id, "docker_data.vhdx", Math.round(18.4 * GB), now - 2 * DAY);
  const pkgCache = addDir(progData.id, "Package Cache");
  for (let i = 1; i <= 45; i += 1) {
    addFile(pkgCache.id, `installer_${i}.msi`, Math.round((10 + rng() * 70) * MB));
  }

  recomputeSubtree(root.id);
  return root;
}

function recomputeSubtree(id: NodeId): { size: number; files: number; dirs: number } {
  const node = nodes.get(id);
  if (!node) return { size: 0, files: 0, dirs: 0 };
  if (!node.isDir) {
    return { size: node.size, files: 1, dirs: 0 };
  }
  let size = 0;
  let files = 0;
  let dirs = 0;
  for (const childId of node.children) {
    const child = nodes.get(childId);
    if (!child) continue;
    const sub = recomputeSubtree(childId);
    size += sub.size;
    files += sub.files;
    dirs += sub.dirs + (child.isDir ? 1 : 0);
  }
  node.size = size;
  node.files = files;
  node.dirs = dirs;
  // Sort children by size desc
  node.children.sort((a, b) => {
    const na = nodes.get(a);
    const nb = nodes.get(b);
    return (nb?.size ?? 0) - (na?.size ?? 0);
  });
  return { size, files, dirs };
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export async function app_info(): Promise<AppInfo> {
  return {
    version: "0.2.0",
    admin: mockAdmin,
    mica: false,
    launchedFromWsl: mockLaunchedFromWsl,
  };
}

export async function list_drives(): Promise<DriveView[]> {
  return mockDrives.map((d) => ({ ...d }));
}

let pickFolderCounter = 0;
export async function pick_folder(): Promise<string | null> {
  const candidates = [
    "C:\\Users\\me\\Projects",
    "C:\\Users\\me\\Videos",
    "C:\\Users\\me\\Downloads",
  ];
  const picked = candidates[pickFolderCounter % candidates.length];
  pickFolderCounter += 1;
  return picked;
}

export async function pick_file(): Promise<string | null> {
  return "C:\\Users\\me\\Downloads\\Win11_24H2_English_x64.iso";
}

export async function reveal(path: string): Promise<void> {
  console.info("[mock] reveal in Explorer:", path);
}

export async function open_path(path: string): Promise<void> {
  console.info("[mock] open path:", path);
}

export async function relaunch_admin(): Promise<void> {
  mockAdmin = true;
}

export async function analyze_scan(args: {
  path: string;
  onProgress: (p: ScanProgress) => void;
}): Promise<NodeView> {
  const token = ++cancelToken;
  const root = buildMockTree(args.path);
  const totalFiles = root.files;
  const totalDirs = root.dirs;
  const totalBytes = root.size;

  const samplePaths = [
    `${args.path}Windows\\System32`,
    `${args.path}Program Files\\Microsoft Visual Studio`,
    `${args.path}Users\\me\\AppData\\Local\\wsl`,
    `${args.path}Users\\me\\Projects\\web-dashboard\\node_modules`,
    `${args.path}Users\\me\\Videos\\Movies`,
    `${args.path}Users\\me\\Downloads`,
    `${args.path}Users\\me\\Pictures\\Camera Roll`,
    `${args.path}ProgramData\\DockerDesktop`,
  ];

  const steps = 16;
  for (let i = 1; i <= steps; i += 1) {
    if (token !== cancelToken) {
      throw "scan cancelled";
    }
    const frac = i / steps;
    args.onProgress({
      files: Math.round(totalFiles * frac),
      dirs: Math.round(totalDirs * frac),
      bytes: Math.round(totalBytes * frac),
      current: samplePaths[(i - 1) % samplePaths.length],
    });
    await sleep(85);
  }

  if (token !== cancelToken) {
    throw "scan cancelled";
  }

  return toNodeView(root);
}

export async function analyze_cancel(): Promise<void> {
  cancelToken += 1;
}

export async function analyze_children(args: { id: NodeId }): Promise<NodeView[]> {
  const node = nodes.get(args.id);
  if (!node || !node.isDir) return [];
  const children: NodeView[] = [];
  for (const cid of node.children) {
    const child = nodes.get(cid);
    if (child) children.push(toNodeView(child));
  }
  children.sort((a, b) => b.size - a.size);
  return children;
}

export async function analyze_ancestors(args: { id: NodeId }): Promise<NodeView[]> {
  const chain: NodeView[] = [];
  let cur: InternalNode | undefined = nodes.get(args.id);
  let guard = 0;
  while (cur && guard < 128) {
    chain.push(toNodeView(cur));
    cur = cur.parentId !== null ? nodes.get(cur.parentId) : undefined;
    guard += 1;
  }
  chain.reverse();
  return chain;
}

export async function analyze_treemap(args: {
  id: NodeId;
  depth: number;
  minBytes: number;
}): Promise<TreemapNode> {
  const build = (nodeId: NodeId, remainingDepth: number): TreemapNode => {
    const n = nodes.get(nodeId)!;
    const children: TreemapNode[] = [];
    if (n.isDir && remainingDepth > 0) {
      for (const cid of n.children) {
        const c = nodes.get(cid);
        if (!c || c.size < args.minBytes || c.size <= 0) continue;
        children.push(build(cid, remainingDepth - 1));
      }
    }
    return {
      id: n.id,
      name: n.name,
      size: n.size,
      isDir: n.isDir,
      ext: n.ext,
      children,
    };
  };

  if (!nodes.has(args.id)) {
    return { id: args.id, name: "", size: 0, isDir: true, ext: "", children: [] };
  }
  return build(args.id, args.depth);
}

function collectFiles(startId: NodeId, out: InternalNode[]): void {
  const stack: NodeId[] = [startId];
  while (stack.length > 0) {
    const curId = stack.pop()!;
    const n = nodes.get(curId);
    if (!n) continue;
    if (!n.isDir) {
      out.push(n);
    } else {
      for (const cid of n.children) {
        stack.push(cid);
      }
    }
  }
}

export async function analyze_largest(args: {
  id: NodeId;
  limit: number;
  ext: string | null;
}): Promise<FileView[]> {
  const all: InternalNode[] = [];
  collectFiles(args.id, all);
  const filterExt = args.ext !== null ? args.ext.toLowerCase() : null;
  const filtered =
    filterExt !== null ? all.filter((f) => f.ext === filterExt) : all;
  filtered.sort((a, b) => b.size - a.size);
  return filtered.slice(0, args.limit).map(toFileView);
}

export async function analyze_extensions(args: { id: NodeId }): Promise<ExtStat[]> {
  const all: InternalNode[] = [];
  collectFiles(args.id, all);
  const map = new Map<string, { bytes: number; files: number }>();
  for (const f of all) {
    const entry = map.get(f.ext) ?? { bytes: 0, files: 0 };
    entry.bytes += f.size;
    entry.files += 1;
    map.set(f.ext, entry);
  }
  const result: ExtStat[] = [];
  for (const [ext, stat] of map.entries()) {
    result.push({ ext, bytes: stat.bytes, files: stat.files });
  }
  result.sort((a, b) => b.bytes - a.bytes);
  return result;
}

export async function analyze_search(args: {
  id: NodeId;
  query: string;
  limit: number;
}): Promise<FileView[]> {
  const q = args.query.trim().toLowerCase();
  if (!q) return [];
  const matches: InternalNode[] = [];
  const stack: NodeId[] = [args.id];
  while (stack.length > 0) {
    const curId = stack.pop()!;
    const n = nodes.get(curId);
    if (!n) continue;
    if (curId !== args.id && (n.name.toLowerCase().includes(q) || n.path.toLowerCase().includes(q))) {
      matches.push(n);
    }
    if (n.isDir) {
      for (const cid of n.children) {
        stack.push(cid);
      }
    }
  }
  matches.sort((a, b) => b.size - a.size);
  return matches.slice(0, args.limit).map(toFileView);
}

export async function analyze_duplicates(args: {
  id: NodeId;
  minSize: number;
  onProgress: (p: DupProgress) => void;
}): Promise<DupGroup[]> {
  const token = ++cancelToken;
  const all: InternalNode[] = [];
  collectFiles(args.id, all);
  const eligible = all.filter((f) => f.size >= args.minSize);
  const totalBytes = eligible.reduce((s, f) => s + f.size, 0);

  const byHash = new Map<string, InternalNode[]>();
  for (const f of eligible) {
    if (!f.hash) continue;
    const list = byHash.get(f.hash) ?? [];
    list.push(f);
    byHash.set(f.hash, list);
  }

  const groups: DupGroup[] = [];
  for (const [hash, files] of byHash.entries()) {
    if (files.length >= 2) {
      files.sort((a, b) => b.modified - a.modified);
      groups.push({
        size: files[0].size,
        hash,
        files: files.map(toFileView),
      });
    }
  }
  groups.sort((a, b) => b.size * (b.files.length - 1) - a.size * (a.files.length - 1));

  const steps = 10;
  for (let i = 1; i <= steps; i += 1) {
    if (token !== cancelToken) {
      throw "scan cancelled";
    }
    args.onProgress({
      doneBytes: Math.round((totalBytes * i) / steps),
      totalBytes,
      groups: Math.min(groups.length, Math.round((groups.length * i) / steps)),
    });
    await sleep(60);
  }

  return groups;
}

function isProtectedPath(path: string): boolean {
  const lower = path.toLowerCase();
  return (
    lower === "c:\\windows" ||
    lower.startsWith("c:\\windows\\") ||
    lower === "c:\\program files" ||
    lower.startsWith("c:\\program files\\") ||
    lower === "c:\\program files (x86)" ||
    lower.startsWith("c:\\program files (x86)\\")
  );
}

function removeSubtree(id: NodeId): void {
  const n = nodes.get(id);
  if (!n) return;
  if (n.parentId !== null) {
    const parent = nodes.get(n.parentId);
    if (parent) {
      parent.children = parent.children.filter((cid) => cid !== id);
    }
  }
  const stack: NodeId[] = [id];
  while (stack.length > 0) {
    const curId = stack.pop()!;
    const cur = nodes.get(curId);
    if (!cur) continue;
    for (const cid of cur.children) {
      stack.push(cid);
    }
    nodes.delete(curId);
  }
}

export async function analyze_delete(args: {
  ids: NodeId[];
  permanent: boolean;
}): Promise<DeleteReport> {
  await sleep(180);
  const results: DeleteResult[] = [];
  for (const id of args.ids) {
    const node = nodes.get(id);
    if (!node) {
      results.push({ id, path: "", freedBytes: 0, error: "Item no longer exists." });
      continue;
    }
    if (isProtectedPath(node.path)) {
      results.push({
        id,
        path: node.path,
        freedBytes: 0,
        error: `refusing system/program directory: ${node.path}`,
      });
      continue;
    }
    const freed = node.size;
    const path = node.path;
    removeSubtree(id);
    results.push({ id, path, freedBytes: freed, error: null });
  }

  recomputeSubtree(rootId);
  const root = nodes.get(rootId)!;
  return { results, root: toNodeView(root) };
}

// ============================================================================
// Cleaner mock (backed by docs/sample-report.json)
// ============================================================================

const baseSample = sampleReportRaw as ScanReport;

let mockSettings: Settings = {
  devRoots: ["wsl:Ubuntu-24.04:/home/rashoelfa/DATA/Projects"],
  paths: [],
  devCaches: true,
  docker: false,
};

let cleanerDrive: DriveInfo = {
  letter: baseSample.drive.letter,
  totalBytes: baseSample.drive.totalBytes,
  freeBytes: baseSample.drive.freeBytes,
};

let mockWslDiskFileBytes = baseSample.wslDisks[0]?.fileBytes ?? 111_128_084_480;
const mockWslDiskUsedBytes = baseSample.wslDisks[0]?.usedBytes ?? 69_984_002_048;

let lastCleanerReport: ScanReport | null = null;

export async function cleaner_settings(): Promise<Settings> {
  return {
    devRoots: [...mockSettings.devRoots],
    paths: [...mockSettings.paths],
    devCaches: mockSettings.devCaches,
    docker: mockSettings.docker,
  };
}

export async function cleaner_save_settings(args: { settings: Settings }): Promise<void> {
  mockSettings = {
    devRoots: [...args.settings.devRoots],
    paths: [...args.settings.paths],
    devCaches: Boolean(args.settings.devCaches),
    docker: Boolean(args.settings.docker),
  };
}

export async function cleaner_scan(args: { options: ScanOptions }): Promise<ScanReport> {
  await sleep(450);
  const opts = args.options;
  const groups: Group[] = [];

  for (const g of baseSample.groups) {
    if (g.id === "dev" && opts.devRoots.length === 0) continue;
    if (g.id === "caches" && !opts.devCaches) continue;
    if (g.id === "custom") continue;
    groups.push({
      id: g.id,
      title: g.title,
      items: g.items.map((it) => ({ ...it })),
    });
  }

  if (opts.paths.length > 0) {
    const customGroup: Group = {
      id: "custom",
      title: "Your selections",
      items: opts.paths.map((p, idx) => {
        const parts = p.split(/[\\/]+/).filter(Boolean);
        const name = parts.length > 0 ? parts[parts.length - 1] : p;
        return {
          id: `custom.${idx}`,
          title: name,
          location: p,
          bytes: 188_743_680,
          selected: true,
          needsAdmin: false,
          note: null,
        };
      }),
    };
    const vmIdx = groups.findIndex((g) => g.id === "vmdisks");
    if (vmIdx >= 0) {
      groups.splice(vmIdx, 0, customGroup);
    } else {
      groups.push(customGroup);
    }
  }

  const report: ScanReport = {
    drive: { ...cleanerDrive },
    admin: mockAdmin,
    launchedFromWsl: mockLaunchedFromWsl,
    groups,
    wslDisks: baseSample.wslDisks.map((d) => ({
      ...d,
      fileBytes: mockWslDiskFileBytes,
      usedBytes: mockWslDiskUsedBytes,
    })),
    errors: opts.docker ? [...baseSample.errors] : [],
  };
  lastCleanerReport = report;
  return report;
}

export async function cleaner_clean(args: {
  ids: string[];
  onEvent: (event: ItemEvent) => void;
}): Promise<CleanResponse> {
  const queue = [...args.ids];
  const skippedId = queue.includes("win.temp") ? "win.temp" : queue[0];
  const errorId = queue.includes("win.crashDumps")
    ? "win.crashDumps"
    : queue.length > 1
      ? queue[1]
      : null;

  let totalFreed = 0;

  const findBytes = (id: string): number => {
    if (!lastCleanerReport) return 0;
    for (const g of lastCleanerReport.groups) {
      for (const it of g.items) {
        if (it.id === id) return it.bytes;
      }
    }
    return 0;
  };

  for (const id of queue) {
    args.onEvent({ type: "itemStarted", id });
    await sleep(180);
    const bytes = findBytes(id);
    let result: CleanResult;
    if (id === errorId) {
      result = {
        id,
        freedBytes: 0,
        skipped: 0,
        error: "In use by another program. Close it and try again.",
      };
    } else if (id === skippedId) {
      const freed = Math.max(0, Math.round(bytes * 0.885));
      totalFreed += freed;
      result = { id, freedBytes: freed, skipped: 41, error: null };
    } else {
      totalFreed += bytes;
      result = { id, freedBytes: bytes, skipped: 0, error: null };
    }
    args.onEvent({ type: "itemDone", result });
  }

  cleanerDrive = {
    ...cleanerDrive,
    freeBytes: Math.min(cleanerDrive.totalBytes, cleanerDrive.freeBytes + totalFreed),
  };

  return {
    freedBytes: totalFreed,
    drive: { ...cleanerDrive },
  };
}

export async function cleaner_compact(args: {
  onEvent: (event: CompactEvent) => void;
}): Promise<CompactResponse> {
  if (mockLaunchedFromWsl) {
    throw "Open this app from Windows, not from a WSL terminal, to compact.";
  }
  if (!mockAdmin) {
    throw "Restart as administrator to compact the WSL disk.";
  }
  const distro = baseSample.wslDisks[0]?.distro ?? "Ubuntu-24.04";
  const beforeBytes = mockWslDiskFileBytes;
  const afterBytes = Math.min(beforeBytes, mockWslDiskUsedBytes + 1_200_000_000);
  const saved = Math.max(0, beforeBytes - afterBytes);

  args.onEvent({ type: "shuttingDownWsl", round: 1 });
  await sleep(700);
  args.onEvent({ type: "shuttingDownWsl", round: 2 });
  await sleep(700);
  args.onEvent({ type: "diskLocked", distro });
  await sleep(350);
  args.onEvent({ type: "diskStarted", distro });
  await sleep(250);

  for (const percent of [12, 25, 38, 50, 65, 75, 88, 100]) {
    args.onEvent({ type: "diskProgress", distro, percent });
    await sleep(250);
  }

  mockWslDiskFileBytes = afterBytes;
  cleanerDrive = {
    ...cleanerDrive,
    freeBytes: Math.min(cleanerDrive.totalBytes, cleanerDrive.freeBytes + saved),
  };
  const result = {
    distro,
    beforeBytes,
    afterBytes,
    error: null,
  };
  args.onEvent({ type: "diskDone", result });
  return {
    results: [result],
    drive: { ...cleanerDrive },
  };
}

export async function validate_target(args: {
  raw: string;
  forDev: boolean;
}): Promise<string> {
  const trimmed = args.raw.trim();
  if (!trimmed) {
    throw "Path cannot be empty.";
  }
  if (/^[a-zA-Z]:\\?$/.test(trimmed)) {
    throw `refusing drive root: ${trimmed}`;
  }
  if (isProtectedPath(trimmed)) {
    throw `refusing system/program directory: ${trimmed}`;
  }
  return trimmed;
}
