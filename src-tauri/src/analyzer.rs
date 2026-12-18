use crate::state::BusyGuard;
use cleanup::analyze::{
    self, DupGroup, DupProgress, ExtStat, FileView, NodeId, NodeView, ScanProgress, Tree,
    TreemapNode,
};
use cleanup::{util, wsl};
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tauri::State;
use tauri::ipc::Channel;

/// Shared state for the in-memory disk analyzer.
#[derive(Default)]
pub struct AnalyzerState {
    tree: Arc<RwLock<Option<Tree>>>,
    cancel: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
}

/// Outcome of deleting a single node from the scanned tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    pub id: NodeId,
    pub path: String,
    pub freed_bytes: u64,
    pub error: Option<String>,
}

/// Batch deletion results paired with the updated root node summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReport {
    pub results: Vec<DeleteResult>,
    pub root: NodeView,
}

async fn with_tree<T: Send + 'static>(
    state: &AnalyzerState,
    f: impl FnOnce(&Tree) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let tree_lock = Arc::clone(&state.tree);
    tauri::async_runtime::spawn_blocking(move || {
        let guard = tree_lock
            .read()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = guard
            .as_ref()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        f(tree)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

fn build_delete_protection() -> util::ProtectedWin {
    let reg_vhdxs: Vec<String> = wsl::discover_distros()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path)
        .collect();
    util::build_protected_win(&reg_vhdxs)
}

pub(crate) fn delete_items_in_tree(
    tree: &mut Tree,
    ids: &[NodeId],
    permanent: bool,
    prot: &util::ProtectedWin,
) -> Result<DeleteReport, String> {
    let root_id = tree.root();
    let mut results = Vec::with_capacity(ids.len());

    for &id in ids {
        let Some(path) = tree.path(id) else {
            results.push(DeleteResult {
                id,
                path: String::new(),
                freed_bytes: 0,
                error: Some("Item no longer exists.".to_string()),
            });
            continue;
        };
        let path_str = path.to_string_lossy().into_owned();
        if id == root_id {
            results.push(DeleteResult {
                id,
                path: path_str,
                freed_bytes: 0,
                error: Some(
                    "Can't delete the scanned folder itself. Scan its parent instead.".to_string(),
                ),
            });
            continue;
        }
        match analyze::delete_path(&path, permanent, prot) {
            Ok(freed_bytes) => {
                tree.remove(id);
                results.push(DeleteResult {
                    id,
                    path: path_str,
                    freed_bytes,
                    error: None,
                });
            }
            Err(err) => {
                results.push(DeleteResult {
                    id,
                    path: path_str,
                    freed_bytes: 0,
                    error: Some(err),
                });
            }
        }
    }

    let root = tree
        .view(root_id)
        .ok_or_else(|| "Scanned tree has no root node.".to_string())?;
    Ok(DeleteReport { results, root })
}

/// Scan a directory tree and store it as the active analyzer tree.
#[tauri::command]
pub async fn analyze_scan(
    path: String,
    on_progress: Channel<ScanProgress>,
    state: State<'_, AnalyzerState>,
) -> Result<NodeView, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    state.cancel.store(false, Ordering::Relaxed);
    let tree_lock = Arc::clone(&state.tree);
    let cancel = Arc::clone(&state.cancel);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let scanned = analyze::scan(Path::new(&path), &cancel, |p| {
            let _ = on_progress.send(p.clone());
        })?;
        let root_view = scanned
            .view(scanned.root())
            .ok_or_else(|| "Scanned tree has no root node.".to_string())?;
        let mut lock = tree_lock
            .write()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        *lock = Some(scanned);
        Ok(root_view)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Signal the active analyzer scan or duplicate search to stop.
#[tauri::command]
pub fn analyze_cancel(state: State<'_, AnalyzerState>) -> Result<(), String> {
    state.cancel.store(true, Ordering::Relaxed);
    Ok(())
}

/// Return direct children of `id` in the active analyzer tree.
#[tauri::command]
pub async fn analyze_children(
    id: NodeId,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<NodeView>, String> {
    with_tree(&state, move |t| Ok(t.children(id))).await
}

/// Return the ancestor chain from root to `id` in the active analyzer tree.
#[tauri::command]
pub async fn analyze_ancestors(
    id: NodeId,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<NodeView>, String> {
    with_tree(&state, move |t| Ok(t.ancestors(id))).await
}

/// Build a bounded treemap subtree rooted at `id`.
#[tauri::command]
pub async fn analyze_treemap(
    id: NodeId,
    depth: u32,
    min_bytes: u64,
    state: State<'_, AnalyzerState>,
) -> Result<TreemapNode, String> {
    let max_depth = depth.min(u32::from(u8::MAX)) as u8;
    with_tree(&state, move |t| {
        t.treemap(id, max_depth, min_bytes)
            .ok_or_else(|| "Node not found.".to_string())
    })
    .await
}

/// Return the largest files under `id`, optionally filtered by extension.
#[tauri::command]
pub async fn analyze_largest(
    id: NodeId,
    limit: usize,
    ext: Option<String>,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<FileView>, String> {
    with_tree(&state, move |t| {
        Ok(t.largest_files(id, limit, ext.as_deref()))
    })
    .await
}

/// Aggregate file counts and byte totals by extension under `id`.
#[tauri::command]
pub async fn analyze_extensions(
    id: NodeId,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<ExtStat>, String> {
    with_tree(&state, move |t| Ok(t.extensions(id))).await
}

/// Search nodes under `id` by case-insensitive name substring.
#[tauri::command]
pub async fn analyze_search(
    id: NodeId,
    query: String,
    limit: usize,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<FileView>, String> {
    with_tree(&state, move |t| Ok(t.search(id, &query, limit))).await
}

/// Find duplicate files under `id` at or above `min_size` bytes.
#[tauri::command]
pub async fn analyze_duplicates(
    id: NodeId,
    min_size: u64,
    on_progress: Channel<DupProgress>,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<DupGroup>, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    state.cancel.store(false, Ordering::Relaxed);
    let tree_lock = Arc::clone(&state.tree);
    let cancel = Arc::clone(&state.cancel);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let lock = tree_lock
            .read()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = lock
            .as_ref()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        analyze::duplicates(tree, id, min_size, &cancel, |p| {
            let _ = on_progress.send(p.clone());
        })
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

/// Delete selected nodes from disk (Recycle Bin or permanent) and update the active tree.
#[tauri::command]
pub async fn analyze_delete(
    ids: Vec<NodeId>,
    permanent: bool,
    state: State<'_, AnalyzerState>,
) -> Result<DeleteReport, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    let tree_lock = Arc::clone(&state.tree);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        {
            let lock = tree_lock
                .read()
                .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
            if lock.is_none() {
                return Err("No scan results available. Scan first.".to_string());
            }
        }
        let prot = build_delete_protection();
        let mut lock = tree_lock
            .write()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = lock
            .as_mut()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        delete_items_in_tree(tree, &ids, permanent, &prot)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "cleanup_app_analyzer_{tag}_{}_{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn empty_prot() -> util::ProtectedWin {
        util::ProtectedWin {
            ancestors_forbidden: Vec::new(),
            inside_forbidden: Vec::new(),
            reg_vhdxs: Vec::new(),
        }
    }

    #[test]
    fn test_delete_refuses_root_and_unknown_ids() {
        let dir = TempDirGuard::new("del");
        let file_a = dir.0.join("a.bin");
        fs::write(&file_a, vec![7u8; 64]).unwrap();

        let cancel = AtomicBool::new(false);
        let mut tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let root_id = tree.root();
        let children = tree.children(root_id);
        let file_id = children[0].id;
        let bogus_id = 9999;

        let report = delete_items_in_tree(
            &mut tree,
            &[root_id, bogus_id, file_id],
            true,
            &empty_prot(),
        )
        .unwrap();

        assert_eq!(report.results.len(), 3);
        assert_eq!(
            report.results[0].error.as_deref(),
            Some("Can't delete the scanned folder itself. Scan its parent instead.")
        );
        assert!(dir.0.exists());

        assert_eq!(
            report.results[1].error.as_deref(),
            Some("Item no longer exists.")
        );

        assert_eq!(report.results[2].error, None);
        assert_eq!(report.results[2].freed_bytes, 64);
        assert!(!file_a.exists());
        assert_eq!(report.root.size, 0);
    }

    #[test]
    fn test_delete_failure_keeps_node_in_tree() {
        let dir = TempDirGuard::new("fail");
        let protected_dir = dir.0.join("protected");
        fs::create_dir_all(&protected_dir).unwrap();
        let file_in_prot = protected_dir.join("keep.txt");
        fs::write(&file_in_prot, vec![1u8; 32]).unwrap();

        let cancel = AtomicBool::new(false);
        let mut tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let prot_node_id = tree.children(tree.root())[0].id;

        // Deleting a non-existent path on disk after removing it out-of-band fails delete_path
        // and must leave the node intact in the Tree.
        fs::remove_dir_all(&protected_dir).unwrap();
        let report = delete_items_in_tree(&mut tree, &[prot_node_id], true, &empty_prot()).unwrap();

        assert_eq!(report.results.len(), 1);
        assert!(report.results[0].error.is_some());
        assert!(tree.view(prot_node_id).is_some());
    }
}
