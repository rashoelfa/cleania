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
import {
  formatCount,
  formatDeleteToast,
  joinWinPath,
} from "../lib/format";
import {
  computeSelectionSummary,
  hasCheckedAncestor,
  type SelectionSummary,
} from "../lib/selection";
import type {
  DeleteProgress,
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
  allocated: number;
  cloud: boolean;
}

export interface PendingDelete {
  items: PendingDeleteItem[];
  totalBytes: number;
  permanent: boolean;
  cloud: boolean;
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
  exporting: boolean;
  startScan: (path: string) => Promise<void>;
  cancelScan: () => Promise<void>;
  rescanFolder: (id: NodeId) => Promise<void>;
  exportCsv: (id: NodeId) => Promise<void>;
  zoomTo: (id: NodeId) => Promise<void>;
  loadChildren: (id: NodeId, force?: boolean) => Promise<NodeView[]>;
  registerFileViews: (files: FileView[]) => void;
  toggleSelect: (node: NodeView, path?: string) => void;
  clearSelection: () => void;
  resolvePath: (id: NodeId) => Promise<string>;
  requestDelete: (ids: NodeId[], permanent: boolean) => Promise<void>;
  confirmDelete: () => Promise<DeleteReport | null>;
  cancelDelete: () => void;
  stopDelete: () => Promise<void>;
}

export interface DeleteProgressState {
  progress: DeleteProgress | null;
  stopping: boolean;
}

const AnalyzerContext = createContext<AnalyzerContextValue | null>(null);
const DeleteProgressContext = createContext<DeleteProgressState | null>(null);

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
  const [deleteProgress, setDeleteProgress] = useState<DeleteProgress | null>(
    null
  );
  const [deleteStopping, setDeleteStopping] = useState(false);
  const [exporting, setExporting] = useState(false);

  const childrenCacheRef = useRef(childrenCache);
  childrenCacheRef.current = childrenCache;
  const nodesByIdRef = useRef(nodesById);
  nodesByIdRef.current = nodesById;
  const parentByIdRef = useRef(parentById);
  parentByIdRef.current = parentById;
  const pathByIdRef = useRef(pathById);
  pathByIdRef.current = pathById;
  const selectionRef = useRef(selection);
  selectionRef.current = selection;
  const deletedNodesRef = useRef(deletedNodes);
  deletedNodesRef.current = deletedNodes;
  const exportingRef = useRef(false);
  const ancestorsRef = useRef(ancestors);
  ancestorsRef.current = ancestors;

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
      setScanProgress({ files: 0, dirs: 0, bytes: 0, current: path, percent: 0 });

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

  const clearSelection = useCallback(() => {
    setSelection(new Map());
  }, []);

  const requestDelete = useCallback(
    async (ids: NodeId[], permanent: boolean) => {
      if (ids.length === 0) return;
      const items: PendingDeleteItem[] = [];
      for (const id of ids) {
        let node = nodesByIdRef.current.get(id);
        const path = await resolvePath(id);
        if (!node || !parentByIdRef.current.has(id)) {
          // Deleted rows are drawn under their parent, which the tree may not have loaded.
          const chain = await ipc.analyzeAncestors(id).catch(() => []);
          const parentId = chain.at(-2)?.id;
          if (parentId !== undefined && !parentByIdRef.current.has(id)) {
            setParentById((prev) => new Map(prev).set(id, parentId));
          }
          if (!node) {
            node = chain.at(-1);
          }
        }
        items.push({
          id,
          name: node?.name ?? path,
          path: path || node?.name || String(id),
          allocated: node?.allocated ?? 0,
          cloud: node?.cloud ?? true,
        });
      }
      const totalBytes = items.reduce((s, it) => s + it.allocated, 0);
      const cloud = items.some((it) => it.cloud);
      setPendingDelete({ items, totalBytes, permanent, cloud });
    },
    [resolvePath]
  );

  const cancelDelete = useCallback(() => {
    if (!deleting) setPendingDelete(null);
  }, [deleting]);

  const stopDelete = useCallback(async () => {
    setDeleteStopping(true);
    try {
      await ipc.analyzeCancel();
    } catch {
      // ignore
    }
  }, []);

  const refreshTree = useCallback(
    async (
      root: NodeView,
      skipIds: ReadonlySet<NodeId> = new Set(),
      options?: { pruneDead?: boolean; protectedIds?: ReadonlySet<NodeId> }
    ) => {
      setScanRoot(root);

      // Re-fetch all currently cached parent folders and ancestors so sizes update up the chain
      const cachedParentIds = Array.from(childrenCacheRef.current.keys()).filter(
        (pid) => !skipIds.has(pid)
      );

      const nextChildren = new Map<NodeId, NodeView[]>();
      const nextNodes = new Map<NodeId, NodeView>(nodesByIdRef.current);
      nextNodes.set(root.id, root);
      for (const did of skipIds) nextNodes.delete(did);

      const deadIds = new Set<NodeId>(skipIds);

      await Promise.all(
        cachedParentIds.map(async (pid) => {
          try {
            if (options?.pruneDead && !options.protectedIds?.has(pid)) {
              const chain = await ipc.analyzeAncestors(pid);
              if (chain.length === 0) {
                deadIds.add(pid);
                nextNodes.delete(pid);
                return;
              }
              for (const a of chain) nextNodes.set(a.id, a);
            }
            const list = await ipc.analyzeChildren(pid);
            nextChildren.set(pid, list);
            for (const c of list) nextNodes.set(c.id, c);
          } catch {
            // Folder itself may have been deleted
          }
        })
      );

      // Keep the zoomed folder, or its nearest parent that still exists. Read through a ref:
      // the user can zoom elsewhere while a rescan runs.
      let zoomChain: NodeView[] = [root];
      for (const { id } of ancestorsRef.current.slice().reverse()) {
        if (deadIds.has(id)) continue;
        const chain = await ipc.analyzeAncestors(id).catch(() => []);
        if (chain.length > 0) {
          zoomChain = chain;
          break;
        }
      }
      for (const a of zoomChain) nextNodes.set(a.id, a);
      setAncestors(zoomChain);
      setZoomId(zoomChain[zoomChain.length - 1].id);

      setChildrenCache(nextChildren);
      setNodesById(nextNodes);
      // A rescan brings new ids; ticking a folder must cover the new items inside it.
      setParentById((prev) => {
        const next = new Map(prev);
        for (const [pid, list] of nextChildren) {
          for (const c of list) next.set(c.id, pid);
        }
        return next;
      });
      setRevision((r) => r + 1);
      return { deadIds };
    },
    []
  );

  const confirmDelete = useCallback(async (): Promise<DeleteReport | null> => {
    if (!pendingDelete || deleting) return null;
    const ids = pendingDelete.items.map((it) => it.id);
    setDeleting(true);
    setDeleteStopping(false);
    setDeleteProgress({
      done: 0,
      total: ids.length,
      current: pendingDelete.items[0]?.path ?? "",
    });
    try {
      const report = await ipc.analyzeDelete(
        ids,
        pendingDelete.permanent,
        (p) => {
          setDeleteProgress(p);
        }
      );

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

      // Drop deleted items from selection; items not deleted stay ticked.
      setSelection((prev) => {
        const next = new Map(prev);
        for (const id of deletedIds) next.delete(id);
        return next;
      });

      await refreshTree(report.root, deletedIds);

      const summaryToast = formatDeleteToast({
        succeeded,
        total: ids.length,
        freedBytes: totalFreed,
        permanent: pendingDelete.permanent,
        cancelled: report.cancelled,
      });
      if (summaryToast) {
        onToast(summaryToast);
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
      setDeleteStopping(false);
      setDeleteProgress(null);
      refreshDrives();
    }
  }, [pendingDelete, deleting, refreshTree, onToast, refreshDrives]);

  const rescanFolder = useCallback(
    async (id: NodeId) => {
      if (scanning) return;
      if (scanRoot && id === scanRoot.id) {
        await startScan(pathByIdRef.current.get(id) ?? scanRoot.name);
        return;
      }

      const targetName =
        nodesByIdRef.current.get(id)?.name ??
        pathByIdRef.current.get(id) ??
        String(id);
      setScanning(true);
      setScanProgress({
        files: 0,
        dirs: 0,
        bytes: 0,
        current: pathByIdRef.current.get(id) ?? targetName,
        percent: 0,
      });

      try {
        const report = await ipc.analyzeRescan(id, (p) => {
          setScanProgress(p);
        });

        const protectedIds = new Set<NodeId>();
        if (!report.removed) {
          protectedIds.add(id);
          const chain = await ipc.analyzeAncestors(id).catch(() => []);
          for (const a of chain) protectedIds.add(a.id);
        }

        const skipIds = report.removed ? new Set<NodeId>([id]) : new Set<NodeId>();
        const { deadIds } = await refreshTree(report.root, skipIds, {
          pruneDead: true,
          protectedIds,
        });

        const selectedEntries = Array.from(selectionRef.current.keys());
        if (selectedEntries.length > 0) {
          const checked = await Promise.all(
            selectedEntries.map(async (selId) => {
              const chain = await ipc.analyzeAncestors(selId).catch(() => []);
              return [selId, chain.at(-1) ?? null] as const;
            })
          );
          setSelection((prev) => {
            const next = new Map(prev);
            for (const [selId, fresh] of checked) {
              if (!fresh) next.delete(selId);
              else next.set(selId, fresh);
            }
            return next;
          });
        }

        const deletedEntries = Array.from(deletedNodesRef.current.entries());
        if (deletedEntries.length > 0) {
          const parentIdsToCheck = new Set<NodeId>();
          for (const [, entry] of deletedEntries) {
            const pid = entry.parentId;
            if (
              pid !== null &&
              pid !== id &&
              !deadIds.has(pid) &&
              !protectedIds.has(pid)
            ) {
              parentIdsToCheck.add(pid);
            }
          }
          await Promise.all(
            Array.from(parentIdsToCheck).map(async (pid) => {
              const chain = await ipc.analyzeAncestors(pid).catch(() => []);
              if (chain.length === 0) deadIds.add(pid);
            })
          );
          setDeletedNodes((prev) => {
            let changed = false;
            const next = new Map(prev);
            for (const [did, entry] of prev.entries()) {
              if (
                did === id ||
                entry.parentId === id ||
                (entry.parentId !== null && deadIds.has(entry.parentId))
              ) {
                next.delete(did);
                changed = true;
              }
            }
            return changed ? next : prev;
          });
        }

        setScanRevision((r) => r + 1);
        onToast({
          intent: "info",
          title: report.removed
            ? `${targetName} no longer exists, so it was removed from the results.`
            : `Rescanned ${targetName}.`,
        });
      } catch (err) {
        const msg = typeof err === "string" ? err : String(err);
        if (!msg.toLowerCase().includes("cancel")) {
          onToast({ intent: "error", title: "Rescan failed", body: msg });
        }
      } finally {
        setScanning(false);
        setScanProgress(null);
        refreshDrives();
      }
    },
    [scanning, scanRoot, startScan, refreshTree, onToast, refreshDrives]
  );

  const exportCsv = useCallback(
    async (id: NodeId) => {
      if (exportingRef.current) return;
      exportingRef.current = true;
      setExporting(true);
      try {
        const res = await ipc.analyzeExport(id);
        if (res) {
          onToast({
            intent: "success",
            title: `Exported ${formatCount(res.rows)} rows`,
            body: res.path,
          });
        }
      } catch (err) {
        const msg = typeof err === "string" ? err : String(err);
        onToast({ intent: "error", title: "Export failed", body: msg });
      } finally {
        exportingRef.current = false;
        setExporting(false);
      }
    },
    [onToast]
  );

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
      exporting,
      startScan,
      cancelScan,
      rescanFolder,
      exportCsv,
      zoomTo,
      loadChildren,
      registerFileViews,
      toggleSelect,
      clearSelection,
      resolvePath,
      requestDelete,
      confirmDelete,
      cancelDelete,
      stopDelete,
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
      exporting,
      startScan,
      cancelScan,
      rescanFolder,
      exportCsv,
      zoomTo,
      loadChildren,
      registerFileViews,
      toggleSelect,
      clearSelection,
      resolvePath,
      requestDelete,
      confirmDelete,
      cancelDelete,
      stopDelete,
    ]
  );

  const deleteProgressValue = useMemo<DeleteProgressState>(
    () => ({ progress: deleteProgress, stopping: deleteStopping }),
    [deleteProgress, deleteStopping]
  );

  return (
    <AnalyzerContext.Provider value={value}>
      <DeleteProgressContext.Provider value={deleteProgressValue}>
        {children}
      </DeleteProgressContext.Provider>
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

export function useDeleteProgress(): DeleteProgressState {
  const ctx = useContext(DeleteProgressContext);
  if (!ctx) {
    throw new Error("useDeleteProgress must be used inside AnalyzerProvider");
  }
  return ctx;
}
