use crate::cleaner::app_data_dir;
use crate::state::BusyGuard;
use cleania::analyze::{
    self, ExtStat, FileView, NodeId, NodeView, ScanProgress, Tree, TreemapNode,
};
use cleania::history::{self, Comparison, SnapshotInfo};
use cleania::{util, wsl};
use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::ipc::Channel;
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

/// Shared state for the in-memory disk analyzer.
#[derive(Default)]
pub struct AnalyzerState {
    tree: Arc<RwLock<Option<Tree>>>,
    /// `taken_ms` of the snapshot saved for the current full scan, excluded from history.
    last_snapshot_ms: Arc<Mutex<Option<i64>>>,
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

/// Progress update emitted before deleting each item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProgress {
    pub done: u32,
    pub total: u32,
    pub current: String,
}

/// Batch deletion results paired with the updated root node summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReport {
    pub results: Vec<DeleteResult>,
    pub root: NodeView,
    pub cancelled: bool,
}

/// Outcome of rescanning one folder inside the active tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RescanReport {
    pub root: NodeView,
    pub removed: bool,
}

/// Outcome of exporting a scanned folder to CSV.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub path: String,
    pub rows: u64,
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

fn build_delete_protection() -> Result<util::ProtectedWin, String> {
    let reg_vhdxs: Vec<String> = wsl::discover_distros()
        .map_err(|e| format!("Nothing was deleted: can't check WSL disks ({e})."))?
        .into_iter()
        .filter(|d| d.has_vhdx)
        .map(|d| d.vhdx_path)
        .collect();
    Ok(util::build_protected_win(&reg_vhdxs))
}

pub(crate) fn delete_items_in_tree(
    tree_lock: &RwLock<Option<Tree>>,
    ids: &[NodeId],
    permanent: bool,
    prot: &util::ProtectedWin,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(DeleteProgress),
) -> Result<DeleteReport, String> {
    let total = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    let mut results = Vec::with_capacity(ids.len());
    let mut cancelled = false;

    for (idx, &id) in ids.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }

        let item = {
            let lock = tree_lock
                .read()
                .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
            let tree = lock
                .as_ref()
                .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
            let root_id = tree.root();
            tree.path(id).map(|path| {
                (
                    id == root_id,
                    path,
                    tree.root_path().to_path_buf(),
                    tree.canon_root().to_path_buf(),
                )
            })
        };

        let path_str = item
            .as_ref()
            .map(|(_, path, _, _)| path.to_string_lossy().into_owned())
            .unwrap_or_default();

        on_progress(DeleteProgress {
            done: u32::try_from(idx).unwrap_or(u32::MAX),
            total,
            current: path_str.clone(),
        });

        let Some((is_root, path, root_path, canon_root)) = item else {
            results.push(DeleteResult {
                id,
                path: path_str,
                freed_bytes: 0,
                error: Some("Item no longer exists.".to_string()),
            });
            continue;
        };

        if is_root {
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

        match analyze::delete_path(&root_path, &canon_root, &path, permanent, prot) {
            Ok(()) => {
                let freed_bytes = {
                    let mut lock = tree_lock
                        .write()
                        .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
                    let tree = lock
                        .as_mut()
                        .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
                    tree.remove(id)
                };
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

    let root = {
        let lock = tree_lock
            .read()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = lock
            .as_ref()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        tree.view(tree.root())
            .ok_or_else(|| "Scanned tree has no root node.".to_string())?
    };
    Ok(DeleteReport {
        results,
        root,
        cancelled,
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn history_dir() -> PathBuf {
    app_data_dir().join("history")
}

pub(crate) fn list_history_in(
    dir: &Path,
    tree: &Tree,
    exclude_ms: Option<i64>,
) -> Vec<SnapshotInfo> {
    let root = tree.canon_root().to_string_lossy();
    let mode = history::mode_for(tree);
    history::list(dir, &root, mode)
        .into_iter()
        .filter(|s| Some(s.taken_ms) != exclude_ms)
        // Saving the current scan prunes the oldest one, possibly after this list was read.
        .take(history::MAX_SNAPSHOTS_PER_ROOT - 1)
        .collect()
}

pub(crate) fn compare_in(dir: &Path, tree: &Tree, snapshot_id: &str) -> Result<Comparison, String> {
    let root = tree.canon_root().to_string_lossy();
    let mode = history::mode_for(tree);
    let snap = history::load(dir, snapshot_id, &root, mode)?;
    Ok(history::compare(&snap, tree))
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
    let last_snapshot_ms = Arc::clone(&state.last_snapshot_ms);
    let cancel = Arc::clone(&state.cancel);

    let (root_view, taken_ms) = tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let scanned = analyze::scan(Path::new(&path), &cancel, |p| {
            let _ = on_progress.send(p.clone());
        })?;
        let root_view = scanned
            .view(scanned.root())
            .ok_or_else(|| "Scanned tree has no root node.".to_string())?;
        let taken_ms = now_ms();
        let mut lock = tree_lock
            .write()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        *lock = Some(scanned);
        drop(lock);
        if let Ok(mut ms) = last_snapshot_ms.lock() {
            *ms = Some(taken_ms);
        }
        Ok::<_, String>((root_view, taken_ms))
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))??;

    // Save the folder snapshot in the background so scan completion is never delayed.
    let bg_tree = Arc::clone(&state.tree);
    let dir = history_dir();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = {
            let Ok(guard) = bg_tree.read() else {
                return;
            };
            let Some(tree) = guard.as_ref() else {
                return;
            };
            history::build(tree, taken_ms)
        };
        let _ = history::save(&dir, &snapshot);
    });

    Ok(root_view)
}

/// List earlier snapshots matching the current scan's root and mode, newest first.
#[tauri::command]
pub async fn analyze_history(state: State<'_, AnalyzerState>) -> Result<Vec<SnapshotInfo>, String> {
    let exclude_ms = state.last_snapshot_ms.lock().ok().and_then(|g| *g);
    with_tree(&state, move |t| {
        Ok(list_history_in(&history_dir(), t, exclude_ms))
    })
    .await
}

/// Compare the current active tree against a saved snapshot.
#[tauri::command]
pub async fn analyze_compare(
    snapshot_id: String,
    state: State<'_, AnalyzerState>,
) -> Result<Comparison, String> {
    with_tree(&state, move |t| compare_in(&history_dir(), t, &snapshot_id)).await
}

/// Signal the active analyzer scan or delete to stop.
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

/// Search nodes under `id` with the advanced query syntax; a bad query returns a user-readable error.
#[tauri::command]
pub async fn analyze_search(
    id: NodeId,
    query: String,
    limit: usize,
    tz_offset_min: i32,
    state: State<'_, AnalyzerState>,
) -> Result<Vec<FileView>, String> {
    with_tree(&state, move |t| t.search(id, &query, limit, tz_offset_min)).await
}

/// Delete selected nodes from disk (Recycle Bin or permanent) and update the active tree.
#[tauri::command]
pub async fn analyze_delete(
    ids: Vec<NodeId>,
    permanent: bool,
    on_progress: Channel<DeleteProgress>,
    state: State<'_, AnalyzerState>,
) -> Result<DeleteReport, String> {
    let guard = BusyGuard::try_acquire(&state.busy)?;
    state.cancel.store(false, Ordering::Relaxed);
    let tree_lock = Arc::clone(&state.tree);
    let cancel = Arc::clone(&state.cancel);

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
        let prot = build_delete_protection()?;
        delete_items_in_tree(&tree_lock, &ids, permanent, &prot, &cancel, |p| {
            let _ = on_progress.send(p);
        })
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

pub(crate) fn apply_rescan(
    tree: &mut Tree,
    id: NodeId,
    path: &Path,
    scan_res: Result<Tree, String>,
) -> Result<RescanReport, String> {
    if id == 0 {
        return Err("Scan the whole folder again instead.".to_string());
    }
    if tree.view(id).is_none() {
        return Err("Item no longer exists.".to_string());
    }
    match scan_res {
        Ok(sub) => {
            if !tree.graft(id, sub) {
                return Err("Could not update the scan tree.".to_string());
            }
            let root = tree
                .view(tree.root())
                .ok_or_else(|| "Scanned tree has no root node.".to_string())?;
            Ok(RescanReport {
                root,
                removed: false,
            })
        }
        Err(err) => {
            if err == "scan cancelled" {
                return Err(err);
            }
            let is_gone = std::fs::symlink_metadata(path)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            if is_gone && path.parent().is_some_and(Path::exists) {
                tree.remove(id);
                let root = tree
                    .view(tree.root())
                    .ok_or_else(|| "Scanned tree has no root node.".to_string())?;
                return Ok(RescanReport {
                    root,
                    removed: true,
                });
            }
            Err(err)
        }
    }
}

/// The walk reports a folder it can't open as empty; a rescan must not replace known contents with that.
fn check_readable(path: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
        std::fs::read_dir(path).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Rescan a single folder inside the active tree without holding the lock during the disk scan.
#[tauri::command]
pub async fn analyze_rescan(
    id: NodeId,
    on_progress: Channel<ScanProgress>,
    state: State<'_, AnalyzerState>,
) -> Result<RescanReport, String> {
    if id == 0 {
        return Err("Scan the whole folder again instead.".to_string());
    }
    let guard = BusyGuard::try_acquire(&state.busy)?;
    state.cancel.store(false, Ordering::Relaxed);
    let tree_lock = Arc::clone(&state.tree);
    let cancel = Arc::clone(&state.cancel);

    tauri::async_runtime::spawn_blocking(move || {
        let _guard = guard;
        let path = {
            let lock = tree_lock
                .read()
                .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
            let tree = lock
                .as_ref()
                .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
            tree.path(id)
                .ok_or_else(|| "Item no longer exists.".to_string())?
        };
        let scan_res = check_readable(&path).and_then(|()| {
            analyze::scan(&path, &cancel, |p| {
                let _ = on_progress.send(p.clone());
            })
        });
        let mut lock = tree_lock
            .write()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = lock
            .as_mut()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        apply_rescan(tree, id, &path, scan_res)
    })
    .await
    .map_err(|e| format!("Task failed: {e}"))?
}

fn default_csv_name(node_name: &str) -> String {
    let cleaned: String = node_name
        .chars()
        .filter(|&c| {
            !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        "scan.csv".to_string()
    } else {
        format!("{cleaned}.csv")
    }
}

pub(crate) fn save_csv_atomic(
    tree: &Tree,
    id: NodeId,
    target: &Path,
    tz_offset_min: i32,
) -> Result<ExportReport, String> {
    let mut part_os = target.as_os_str().to_os_string();
    part_os.push(format!(".cleania-{}.part", std::process::id()));
    let part = PathBuf::from(part_os);

    let result: std::io::Result<u64> = (|| {
        let file = std::fs::File::create(&part)?;
        let mut writer = std::io::BufWriter::new(file);
        let rows = tree.write_csv(id, &mut writer, tz_offset_min)?;
        writer.flush()?;
        drop(writer);
        std::fs::rename(&part, target)?;
        Ok(rows)
    })();

    match result {
        Ok(rows) => Ok(ExportReport {
            path: target.to_string_lossy().into_owned(),
            rows,
        }),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(format!("Could not save {}: {e}", target.display()))
        }
    }
}

/// Prompt for a CSV path and export `id` and its subtree atomically via a sibling temporary file.
#[tauri::command]
pub async fn analyze_export(
    id: NodeId,
    tz_offset_min: i32,
    window: WebviewWindow,
    state: State<'_, AnalyzerState>,
) -> Result<Option<ExportReport>, String> {
    let tree_lock = Arc::clone(&state.tree);
    tauri::async_runtime::spawn_blocking(move || {
        let (default_name, folder) = {
            let lock = tree_lock
                .read()
                .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
            let tree = lock
                .as_ref()
                .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
            let view = tree
                .view(id)
                .ok_or_else(|| "Item no longer exists.".to_string())?;
            (default_csv_name(&view.name), tree.path(id))
        };

        let Some(fp) = window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter("CSV", &["csv"])
            .set_file_name(&default_name)
            .blocking_save_file()
        else {
            return Ok(None);
        };
        let target = fp.into_path().map_err(|e| format!("Invalid path: {e}"))?;

        let lock = tree_lock
            .read()
            .map_err(|_| "Analyzer state lock poisoned.".to_string())?;
        let tree = lock
            .as_ref()
            .ok_or_else(|| "No scan results available. Scan first.".to_string())?;
        // A new scan reuses ids from 0: never save another folder under this name.
        if tree.path(id) != folder {
            return Err(
                "The scan changed while you were choosing a file. Export again.".to_string(),
            );
        }
        save_csv_atomic(tree, id, &target, tz_offset_min).map(Some)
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
                "cleania_app_analyzer_{tag}_{}_{nanos}",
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
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let root_id = tree.root();
        let children = tree.children(root_id);
        let file_id = children[0].id;
        let expected_freed = children[0].allocated;
        let bogus_id = 9999;

        let tree_lock = RwLock::new(Some(tree));
        let mut progress = Vec::new();
        let report = delete_items_in_tree(
            &tree_lock,
            &[root_id, bogus_id, file_id],
            true,
            &empty_prot(),
            &cancel,
            |p| progress.push(p),
        )
        .unwrap();

        assert!(!report.cancelled);
        assert_eq!(progress.len(), 3);
        assert_eq!(progress[0].done, 0);
        assert_eq!(progress[0].total, 3);
        assert_eq!(progress[2].done, 2);
        assert_eq!(progress[2].total, 3);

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
        assert_eq!(report.results[2].freed_bytes, expected_freed);
        assert!(expected_freed >= 64);
        assert!(!file_a.exists());
        assert_eq!(report.root.size, 0);
        assert_eq!(report.root.allocated, 0);
    }

    #[test]
    fn test_delete_failure_keeps_node_in_tree() {
        let dir = TempDirGuard::new("fail");
        let protected_dir = dir.0.join("protected");
        fs::create_dir_all(&protected_dir).unwrap();
        let file_in_prot = protected_dir.join("keep.txt");
        fs::write(&file_in_prot, vec![1u8; 32]).unwrap();

        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let prot_node_id = tree.children(tree.root())[0].id;
        let tree_lock = RwLock::new(Some(tree));

        // Deleting a non-existent path on disk after removing it out-of-band fails delete_path
        // and must leave the node intact in the Tree.
        fs::remove_dir_all(&protected_dir).unwrap();
        let report = delete_items_in_tree(
            &tree_lock,
            &[prot_node_id],
            true,
            &empty_prot(),
            &cancel,
            |_| {},
        )
        .unwrap();

        assert!(!report.cancelled);
        assert_eq!(report.results.len(), 1);
        assert!(report.results[0].error.is_some());
        assert!(
            tree_lock
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .view(prot_node_id)
                .is_some()
        );
    }

    #[test]
    fn test_delete_cancel_after_first_item() {
        let dir = TempDirGuard::new("del_cancel");
        let file_a = dir.0.join("a.bin");
        let file_b = dir.0.join("b.bin");
        fs::write(&file_a, vec![1u8; 64]).unwrap();
        fs::write(&file_b, vec![2u8; 128]).unwrap();

        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let children = tree.children(tree.root());
        let id_a = children.iter().find(|c| c.name == "a.bin").unwrap().id;
        let id_b = children.iter().find(|c| c.name == "b.bin").unwrap().id;
        let tree_lock = RwLock::new(Some(tree));

        let report = delete_items_in_tree(
            &tree_lock,
            &[id_a, id_b],
            true,
            &empty_prot(),
            &cancel,
            |p| {
                if p.done == 0 {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        )
        .unwrap();

        assert!(report.cancelled);
        assert_eq!(report.results.len(), 1);
        assert_eq!(report.results[0].id, id_a);
        assert_eq!(report.results[0].error, None);
        assert!(!file_a.exists());
        assert!(file_b.exists());
        {
            let guard = tree_lock.read().unwrap();
            let tree = guard.as_ref().unwrap();
            assert!(tree.view(id_a).is_none());
            assert!(tree.view(id_b).is_some());
        }

        // Setting cancel during the last (only) item leaves nothing undone -> cancelled == false.
        cancel.store(false, Ordering::Relaxed);
        let last_report =
            delete_items_in_tree(&tree_lock, &[id_b], true, &empty_prot(), &cancel, |_| {
                cancel.store(true, Ordering::Relaxed)
            })
            .unwrap();
        assert!(!last_report.cancelled);
        assert_eq!(last_report.results.len(), 1);
        assert!(!file_b.exists());
    }

    #[test]
    fn test_delete_tree_readable_during_progress_callback() {
        let dir = TempDirGuard::new("del_lock");
        let file_a = dir.0.join("a.bin");
        let file_b = dir.0.join("b.bin");
        fs::write(&file_a, vec![3u8; 64]).unwrap();
        fs::write(&file_b, vec![4u8; 64]).unwrap();

        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let ids: Vec<NodeId> = tree
            .children(tree.root())
            .into_iter()
            .map(|c| c.id)
            .collect();
        let tree_lock = RwLock::new(Some(tree));

        let mut reads_ok = 0usize;
        let report = delete_items_in_tree(&tree_lock, &ids, true, &empty_prot(), &cancel, |_| {
            let guard = tree_lock
                .try_read()
                .expect("tree lock must not be write-locked during delete");
            assert!(guard.as_ref().is_some());
            reads_ok += 1;
        })
        .unwrap();

        assert_eq!(reads_ok, 2);
        assert!(!report.cancelled);
        assert_eq!(report.results.len(), 2);
        assert!(!file_a.exists());
        assert!(!file_b.exists());
    }

    #[test]
    fn test_delete_parent_and_child_selected_together() {
        let dir = TempDirGuard::new("del_parent_child");
        let folder = dir.0.join("folder");
        fs::create_dir_all(&folder).unwrap();
        let child_file = folder.join("child.bin");
        fs::write(&child_file, vec![5u8; 64]).unwrap();

        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let parent_id = tree.children(tree.root())[0].id;
        let child_id = tree.children(parent_id)[0].id;
        let tree_lock = RwLock::new(Some(tree));

        let report = delete_items_in_tree(
            &tree_lock,
            &[parent_id, child_id],
            true,
            &empty_prot(),
            &cancel,
            |_| {},
        )
        .unwrap();

        assert!(!report.cancelled);
        assert_eq!(report.results.len(), 2);
        assert_eq!(report.results[0].id, parent_id);
        assert_eq!(report.results[0].error, None);
        assert!(report.results[0].freed_bytes >= 64);
        assert_eq!(report.results[1].id, child_id);
        assert_eq!(
            report.results[1].error.as_deref(),
            Some("Item no longer exists.")
        );
        assert_eq!(report.results[1].freed_bytes, 0);
        assert!(!folder.exists());
        assert_eq!(report.root.size, 0);
        assert_eq!(report.root.allocated, 0);
    }

    #[test]
    fn test_rescan_vanished_folder_parent_present_and_missing() {
        let dir = TempDirGuard::new("rescan_gone");
        let sub = dir.0.join("parent/child");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.txt"), b"hello").unwrap();

        let cancel = AtomicBool::new(false);
        let mut tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();
        let parent_id = tree.children(tree.root())[0].id;
        let child_id = tree.children(parent_id)[0].id;

        // Remove only the child folder; parent still exists -> removed = true.
        fs::remove_dir_all(&sub).unwrap();
        let scan_err = analyze::scan(&sub, &cancel, |_| {});
        let report = apply_rescan(&mut tree, child_id, &sub, scan_err).unwrap();
        assert!(report.removed);
        assert!(tree.view(child_id).is_none());

        // Build a fresh tree to test parent missing (drive unplugged).
        let dir2 = TempDirGuard::new("rescan_unplugged");
        let sub2 = dir2.0.join("parent/child");
        fs::create_dir_all(&sub2).unwrap();
        fs::write(sub2.join("b.txt"), b"world").unwrap();
        let mut tree2 = analyze::scan(&dir2.0, &cancel, |_| {}).unwrap();
        let parent2_id = tree2.children(tree2.root())[0].id;
        let child2_id = tree2.children(parent2_id)[0].id;

        fs::remove_dir_all(dir2.0.join("parent")).unwrap();
        let scan_err2 = analyze::scan(&sub2, &cancel, |_| {});
        assert!(apply_rescan(&mut tree2, child2_id, &sub2, scan_err2).is_err());
        assert!(tree2.view(child2_id).is_some());
    }

    #[test]
    fn test_default_csv_name_sanitizes() {
        assert_eq!(default_csv_name(r"C:\"), "C.csv");
        assert_eq!(default_csv_name("<>:\"/\\|?*\x00"), "scan.csv");
        assert_eq!(default_csv_name("my:folder*1"), "myfolder1.csv");
    }

    #[test]
    fn test_save_csv_atomic_failure_keeps_existing_file() {
        let dir = TempDirGuard::new("export_fail");
        let target_dir = dir.0.join("already_a_dir");
        fs::create_dir_all(&target_dir).unwrap();
        let marker = target_dir.join("keep.txt");
        fs::write(&marker, b"safe").unwrap();

        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&dir.0, &cancel, |_| {}).unwrap();

        // Renaming a file over an existing directory fails on both Windows and Linux.
        let err = save_csv_atomic(&tree, tree.root(), &target_dir, 0).unwrap_err();
        assert!(err.starts_with(&format!("Could not save {}", target_dir.display())));
        assert!(marker.exists());
        assert_eq!(fs::read(&marker).unwrap(), b"safe");

        // The temporary file is gone too.
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    }

    #[test]
    fn test_history_excludes_current_scan_snapshot() {
        let dir = TempDirGuard::new("hist_exclude");
        let scan_dir = dir.0.join("scan");
        fs::create_dir_all(&scan_dir).unwrap();
        let cancel = AtomicBool::new(false);
        let tree = analyze::scan(&scan_dir, &cancel, |_| {}).unwrap();

        let hist_dir = dir.0.join("history");
        let old_snap = history::build(&tree, 1_000);
        let cur_snap = history::build(&tree, 2_000);
        history::save(&hist_dir, &old_snap).unwrap();
        history::save(&hist_dir, &cur_snap).unwrap();

        let listed = list_history_in(&hist_dir, &tree, Some(2_000));
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].taken_ms, 1_000);

        let cmp = compare_in(&hist_dir, &tree, &listed[0].id).unwrap();
        assert_eq!(cmp.taken_ms, 1_000);
        assert!(cmp.rows.is_empty());
    }
}
