import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import * as ipc from "../ipc";
import { formatBytes, joinWinPath } from "../lib/format";
import {
  computeSelectionSummary,
  hasCheckedAncestor,
  type SelectionSummary,
} from "../lib/selection";
import type {
  DeleteReport,
  DriveView,
  FileView,
  NodeId,
  NodeView,
  ScanProgress,
} from "../types";

export interface ToastNotice {
  intent: "success" | "error" | "info";
  title: string;
  body?: string;
}

export interface PendingDeleteItem {
  id: NodeId;
  name: string;
  path: string;
  size: number;
}

export interface PendingDelete {
  items: PendingDeleteItem[];
  totalBytes: number;
  permanent: boolean;
}

export interface AnalyzerContextValue {
  drives: DriveView[];
  selectedDrivePath: string;
  setSelectedDrivePath: (path: string) => void;
  scanRoot: NodeView | null;
  zoomId: NodeId | null;
  zoomNode: NodeView | null;
  zoomPath: string;
  ancestors: NodeView[];
  scanning: boolean;
  /** Increments on every Analyze scan start; the Cleaner page rescans when it changes. */
  scanCount: number;
  scanProgress: ScanProgress | null;
  scanError: string | null;
  revision: number;
  scanRevision: number;
  deletedNodes: Map<NodeId, { node: NodeView; parentId: NodeId | null }>;
  childrenCache: Map<NodeId, NodeView[]>;
  nodesById: Map<NodeId, NodeView>;
  parentById: Map<NodeId, NodeId>;
  pathById: Map<NodeId, string>;
  selection: Map<NodeId, NodeView>;
  selectionSummary: SelectionSummary;
  isNodeChecked: (id: NodeId) => { checked: boolean; inherited: boolean };
  pendingDelete: PendingDelete | null;
  deleting: boolean;
  startScan: (path: string) => Promise<void>;
  cancelScan: () => Promise<void>;
  zoomTo: (id: NodeId) => Promise<void>;
  loadChildren: (id: NodeId, force?: boolean) => Promise<NodeView[]>;
  registerFileViews: (files: FileView[]) => void;
  toggleSelect: (node: NodeView, path?: string) => void;
  selectNodes: (nodes: { node: NodeView; path?: string }[]) => void;
  clearSelection: () => void;
  resolvePath: (id: NodeId) => Promise<string>;
  requestDelete: (ids: NodeId[], permanent: boolean) => Promise<void>;
  confirmDelete: () => Promise<DeleteReport | null>;
  cancelDelete: () => void;
  lastDeleteReport: DeleteReport | null;
}

const AnalyzerContext = createContext<AnalyzerContextValue | null>(null);

export interface AnalyzerProviderProps {
  children: ReactNode;
  onToast: (toast: ToastNotice) => void;
}

export function buildPathFromAncestors(chain: NodeView[]): string {
  if (chain.length === 0) return "";
  let p = chain[0].name;
  for (let i = 1; i < chain.length; i += 1) {
    p = joinWinPath(p, chain[i].name);
  }
  return p;
}

export function AnalyzerProvider({ children, onToast }: AnalyzerProviderProps) {
  const [drives, setDrives] = useState<DriveView[]>([]);
  const [selectedDrivePath, setSelectedDrivePath] = useState<string>("");
  const [scanRoot, setScanRoot] = useState<NodeView | null>(null);
  const [zoomId, setZoomId] = useState<NodeId | null>(null);
  const [ancestors, setAncestors] = useState<NodeView[]>([]);
  const [scanning, setScanning] = useState(false);
  const [scanCount, setScanCount] = useState(0);
  const [scanProgress, setScanProgress] = useState<ScanProgress | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [revision, setRevision] = useState(0);
  const [scanRevision, setScanRevision] = useState(0);
  const [deletedNodes, setDeletedNodes] = useState<
    Map<NodeId, { node: NodeView; parentId: NodeId | null }>
  >(() => new Map());

  const [childrenCache, setChildrenCache] = useState<Map<NodeId, NodeView[]>>(
    () => new Map()
  );
  const [nodesById, setNodesById] = useState<Map<NodeId, NodeView>>(
    () => new Map()
  );
  const [parentById, setParentById] = useState<Map<NodeId, NodeId>>(
    () => new Map()
  );
  const [pathById, setPathById] = useState<Map<NodeId, string>>(
    () => new Map()
  );
  const [selection, setSelection] = useState<Map<NodeId, NodeView>>(
    () => new Map()
  );
  const [pendingDelete, setPendingDelete] = useState<PendingDelete | null>(
    null
  );
  const [deleting, setDeleting] = useState(false);
  const [lastDeleteReport, setLastDeleteReport] =
    useState<DeleteReport | null>(null);

  const childrenCacheRef = useRef(childrenCache);
  childrenCacheRef.current = childrenCache;
  const nodesByIdRef = useRef(nodesById);
  nodesByIdRef.current = nodesById;
  const parentByIdRef = useRef(parentById);
  parentByIdRef.current = parentById;
  const pathByIdRef = useRef(pathById);
  pathByIdRef.current = pathById;

  // Free space changes outside the app (and after our own deletes), so re-read it
  // on startup, on window focus, and after every scan or delete.
  const refreshDrives = useCallback(() => {
    ipc
      .listDrives()
      .then((list) => {
        setDrives(list);
        if (list.length > 0) {
          setSelectedDrivePath((prev) => prev || list[0].path);
        }
      })
      .catch(() => {
        // keep the previous list
      });
  }, []);

  useEffect(() => {
    refreshDrives();
    window.addEventListener("focus", refreshDrives);
    return () => window.removeEventListener("focus", refreshDrives);
  }, [refreshDrives]);

  const loadChildren = useCallback(
    async (id: NodeId, force = false): Promise<NodeView[]> => {
      if (!force) {
        const cached = childrenCacheRef.current.get(id);
        if (cached) return cached;
      }
      const list = await ipc.analyzeChildren(id);
      const parentPath = pathByIdRef.current.get(id) ?? "";

      setChildrenCache((prev) => {
        const next = new Map(prev);
        next.set(id, list);
        return next;
      });
      setNodesById((prev) => {
        const next = new Map(prev);
        for (const child of list) next.set(child.id, child);
        return next;
      });
      setParentById((prev) => {
        const next = new Map(prev);
        for (const child of list) next.set(child.id, id);
        return next;
      });
      if (parentPath) {
        setPathById((prev) => {
          const next = new Map(prev);
          for (const child of list) {
            next.set(child.id, joinWinPath(parentPath, child.name));
          }
          return next;
        });
      }
      return list;
    },
    []
  );

  const registerFileViews = useCallback((files: FileView[]) => {
    if (files.length === 0) return;
    setNodesById((prev) => {
      const next = new Map(prev);
      for (const f of files) next.set(f.id, f);
      return next;
    });
    setPathById((prev) => {
      const next = new Map(prev);
      for (const f of files) next.set(f.id, f.path);
      return next;
    });
  }, []);

  const startScan = useCallback(
    async (path: string) => {
      if (!path) return;
      setSelectedDrivePath(path);
      setScanning(true);
      setScanCount((n) => n + 1);
      setScanError(null);
      setScanProgress({ files: 0, dirs: 0, bytes: 0, current: path });

      try {
        const root = await ipc.analyzeScan(path, (p) => {
          setScanProgress(p);
        });
        const rootChildren = await ipc.analyzeChildren(root.id);
        const nextNodes = new Map<NodeId, NodeView>();
        const nextParents = new Map<NodeId, NodeId>();
        const nextPaths = new Map<NodeId, string>();
        const nextChildren = new Map<NodeId, NodeView[]>();

        nextNodes.set(root.id, root);
        nextPaths.set(root.id, root.name);
        nextChildren.set(root.id, rootChildren);
        for (const c of rootChildren) {
          nextNodes.set(c.id, c);
          nextParents.set(c.id, root.id);
          nextPaths.set(c.id, joinWinPath(root.name, c.name));
        }

        setNodesById(nextNodes);
        setParentById(nextParents);
        setPathById(nextPaths);
        setChildrenCache(nextChildren);
        setSelection(new Map());
        setDeletedNodes(new Map());
        setScanRoot(root);
        setZoomId(root.id);
        setAncestors([root]);
        setRevision((r) => r + 1);
        setScanRevision((r) => r + 1);
      } catch (err) {
        const msg = typeof err === "string" ? err : String(err);
        if (msg.toLowerCase().includes("cancel")) {
          // Cancel returns cleanly to previous result or empty state
        } else {
          setScanError(msg);
          onToast({ intent: "error", title: "Scan failed", body: msg });
        }
      } finally {
        setScanning(false);
        setScanProgress(null);
        refreshDrives();
      }
    },
    [onToast, refreshDrives]
  );

  const cancelScan = useCallback(async () => {
    try {
      await ipc.analyzeCancel();
    } catch {
      // ignore
    }
  }, []);

  const zoomTo = useCallback(
    async (id: NodeId) => {
      try {
        const chain = await ipc.analyzeAncestors(id);
        if (chain.length === 0) return;

        setNodesById((prev) => {
          const next = new Map(prev);
          for (const n of chain) next.set(n.id, n);
          return next;
        });
        setParentById((prev) => {
          const next = new Map(prev);
          for (let i = 1; i < chain.length; i += 1) {
            next.set(chain[i].id, chain[i - 1].id);
          }
          return next;
        });
        setPathById((prev) => {
          const next = new Map(prev);
          let cur = "";
          for (let i = 0; i < chain.length; i += 1) {
            cur = i === 0 ? chain[i].name : joinWinPath(cur, chain[i].name);
            next.set(chain[i].id, cur);
          }
          return next;
        });

        setAncestors(chain);
        setZoomId(id);
        await loadChildren(id);
      } catch (err) {
        onToast({
          intent: "error",
          title: "Could not open folder",
          body: String(err),
        });
      }
    },
    [loadChildren, onToast]
  );

  const resolvePath = useCallback(async (id: NodeId): Promise<string> => {
    const existing = pathByIdRef.current.get(id);
    if (existing) return existing;
    try {
      const chain = await ipc.analyzeAncestors(id);
      const p = buildPathFromAncestors(chain);
      if (p) {
        setPathById((prev) => {
          const next = new Map(prev);
          next.set(id, p);
          return next;
        });
      }
      return p;
    } catch {
      return nodesByIdRef.current.get(id)?.name ?? "";
    }
  }, []);

  const getParentId = useCallback(
    (id: NodeId) => parentByIdRef.current.get(id) ?? null,
    []
  );

  const checkedIdSet = useMemo(() => new Set(selection.keys()), [selection]);

  const isNodeChecked = useCallback(
    (id: NodeId) => {
      const inherited = hasCheckedAncestor(id, checkedIdSet, getParentId);
      return {
        checked: inherited || checkedIdSet.has(id),
        inherited,
      };
    },
    [checkedIdSet, getParentId]
  );

  const selectionSummary = useMemo(
    () => computeSelectionSummary(selection, getParentId),
    [selection, getParentId]
  );

  const toggleSelect = useCallback((node: NodeView, path?: string) => {
    if (path) {
      setPathById((prev) => {
        if (prev.get(node.id) === path) return prev;
        const next = new Map(prev);
        next.set(node.id, path);
        return next;
      });
    }
    setNodesById((prev) => {
      if (prev.has(node.id)) return prev;
      const next = new Map(prev);
      next.set(node.id, node);
      return next;
    });
    setSelection((prev) => {
      const next = new Map(prev);
      if (next.has(node.id)) {
        next.delete(node.id);
      } else {
        next.set(node.id, node);
      }
      return next;
    });
  }, []);

  const selectNodes = useCallback(
    (entries: { node: NodeView; path?: string }[]) => {
      setNodesById((prev) => {
        const next = new Map(prev);
        for (const e of entries) next.set(e.node.id, e.node);
        return next;
      });
      setPathById((prev) => {
        const next = new Map(prev);
        for (const e of entries) {
          if (e.path) next.set(e.node.id, e.path);
        }
        return next;
      });
      setSelection((prev) => {
        const next = new Map(prev);
        for (const e of entries) next.set(e.node.id, e.node);
        return next;
      });
    },
    []
  );

  const clearSelection = useCallback(() => {
    setSelection(new Map());
  }, []);

  const requestDelete = useCallback(
    async (ids: NodeId[], permanent: boolean) => {
      if (ids.length === 0) return;
      const items: PendingDeleteItem[] = [];
      for (const id of ids) {
        const node = nodesByIdRef.current.get(id);
        const path = await resolvePath(id);
        if (!parentByIdRef.current.has(id)) {
          // Deleted rows are drawn under their parent, which the tree may not have loaded.
          const chain = await ipc.analyzeAncestors(id).catch(() => []);
          const parentId = chain.at(-2)?.id;
          if (parentId !== undefined) {
            setParentById((prev) => new Map(prev).set(id, parentId));
          }
        }
        items.push({
          id,
          name: node?.name ?? path,
          path: path || node?.name || String(id),
          size: node?.size ?? 0,
        });
      }
      const totalBytes = items.reduce((s, it) => s + it.size, 0);
      setPendingDelete({ items, totalBytes, permanent });
    },
    [resolvePath]
  );

  const cancelDelete = useCallback(() => {
    if (!deleting) setPendingDelete(null);
  }, [deleting]);

  const confirmDelete = useCallback(async (): Promise<DeleteReport | null> => {
    if (!pendingDelete || deleting) return null;
    setDeleting(true);
    try {
      const ids = pendingDelete.items.map((it) => it.id);
      const report = await ipc.analyzeDelete(ids, pendingDelete.permanent);
      setLastDeleteReport(report);

      const deletedIds = new Set<NodeId>();
      let succeeded = 0;
      let totalFreed = 0;
      const failures = report.results.filter((r) => r.error !== null);

      for (const res of report.results) {
        if (!res.error) {
          deletedIds.add(res.id);
          succeeded += 1;
          totalFreed += res.freedBytes;
        }
      }

      const newlyDeleted: Array<
        [NodeId, { node: NodeView; parentId: NodeId | null }]
      > = [];
      for (const id of deletedIds) {
        const node = nodesByIdRef.current.get(id);
        if (!node) continue;
        newlyDeleted.push([
          id,
          { node, parentId: parentByIdRef.current.get(id) ?? null },
        ]);
      }
      if (newlyDeleted.length > 0) {
        setDeletedNodes((prev) => {
          const next = new Map(prev);
          for (const [id, entry] of newlyDeleted) next.set(id, entry);
          return next;
        });
      }

      // Drop deleted items from selection
      setSelection((prev) => {
        const next = new Map(prev);
        for (const id of deletedIds) next.delete(id);
        return next;
      });

      // Update root
      setScanRoot(report.root);

      // Re-fetch all currently cached parent folders and ancestors so sizes update up the chain
      const cachedParentIds = Array.from(childrenCacheRef.current.keys()).filter(
        (pid) => !deletedIds.has(pid)
      );

      const nextChildren = new Map<NodeId, NodeView[]>();
      const nextNodes = new Map<NodeId, NodeView>(nodesByIdRef.current);
      nextNodes.set(report.root.id, report.root);
      for (const did of deletedIds) nextNodes.delete(did);

      await Promise.all(
        cachedParentIds.map(async (pid) => {
          try {
            const list = await ipc.analyzeChildren(pid);
            nextChildren.set(pid, list);
            for (const c of list) nextNodes.set(c.id, c);
          } catch {
            // Folder itself may have been deleted
          }
        })
      );

      // Refresh ancestors for current zoomId (fall back to root if zoomed folder was deleted)
      const targetZoom =
        zoomId !== null && !deletedIds.has(zoomId) ? zoomId : report.root.id;
      try {
        const chain = await ipc.analyzeAncestors(targetZoom);
        if (chain.length > 0) {
          for (const a of chain) nextNodes.set(a.id, a);
          setAncestors(chain);
          setZoomId(chain[chain.length - 1].id);
        } else {
          setAncestors([report.root]);
          setZoomId(report.root.id);
        }
      } catch {
        setAncestors([report.root]);
        setZoomId(report.root.id);
      }

      setChildrenCache(nextChildren);
      setNodesById(nextNodes);
      setRevision((r) => r + 1);

      if (succeeded > 0) {
        const noun = succeeded === 1 ? "item" : "items";
        // Recycled files still occupy the disk until the Recycle Bin is emptied.
        onToast({
          intent: "success",
          title: pendingDelete.permanent
            ? `Deleted ${succeeded} ${noun}. Freed ${formatBytes(totalFreed)}.`
            : `Moved ${succeeded} ${noun} (${formatBytes(totalFreed)}) to the Recycle Bin. Empty it to free the space.`,
        });
      }

      for (const fail of failures) {
        onToast({
          intent: "error",
          title: `Could not delete ${fail.path || "item"}`,
          body: fail.error ?? "Unknown error",
        });
      }

      setPendingDelete(null);
      return report;
    } catch (err) {
      onToast({
        intent: "error",
        title: "Delete failed",
        body: String(err),
      });
      return null;
    } finally {
      setDeleting(false);
      refreshDrives();
    }
  }, [pendingDelete, deleting, zoomId, onToast, refreshDrives]);

  const zoomNode = useMemo(() => {
    if (zoomId === null) return null;
    return (
      nodesById.get(zoomId) ??
      ancestors[ancestors.length - 1] ??
      scanRoot
    );
  }, [zoomId, nodesById, ancestors, scanRoot]);

  const zoomPath = useMemo(
    () => buildPathFromAncestors(ancestors),
    [ancestors]
  );

  const value = useMemo<AnalyzerContextValue>(
    () => ({
      drives,
      selectedDrivePath,
      setSelectedDrivePath,
      scanRoot,
      zoomId,
      zoomNode,
      zoomPath,
      ancestors,
      scanning,
      scanCount,
      scanProgress,
      scanError,
      revision,
      scanRevision,
      deletedNodes,
      childrenCache,
      nodesById,
      parentById,
      pathById,
      selection,
      selectionSummary,
      isNodeChecked,
      pendingDelete,
      deleting,
      startScan,
      cancelScan,
      zoomTo,
      loadChildren,
      registerFileViews,
      toggleSelect,
      selectNodes,
      clearSelection,
      resolvePath,
      requestDelete,
      confirmDelete,
      cancelDelete,
      lastDeleteReport,
    }),
    [
      drives,
      selectedDrivePath,
      scanRoot,
      zoomId,
      zoomNode,
      zoomPath,
      ancestors,
      scanning,
      scanCount,
      scanProgress,
      scanError,
      revision,
      scanRevision,
      deletedNodes,
      childrenCache,
      nodesById,
      parentById,
      pathById,
      selection,
      selectionSummary,
      isNodeChecked,
      pendingDelete,
      deleting,
      startScan,
      cancelScan,
      zoomTo,
      loadChildren,
      registerFileViews,
      toggleSelect,
      selectNodes,
      clearSelection,
      resolvePath,
      requestDelete,
      confirmDelete,
      cancelDelete,
      lastDeleteReport,
    ]
  );

  return (
    <AnalyzerContext.Provider value={value}>
      {children}
    </AnalyzerContext.Provider>
  );
}

export function useAnalyzer(): AnalyzerContextValue {
  const ctx = useContext(AnalyzerContext);
  if (!ctx) {
    throw new Error("useAnalyzer must be used inside AnalyzerProvider");
  }
  return ctx;
}
